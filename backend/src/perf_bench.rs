//! 性能基线：复制本机真实应用库到临时目录，按应用相同的调用路径计时。
//! 只输出耗时与计数，不输出会话内容；默认忽略，需显式执行：
//! `cargo test --lib perf_bench -- --ignored --nocapture`

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn copy_app_database() -> PathBuf {
    let app_data = std::env::var("APPDATA").expect("缺少 APPDATA，非 Windows 环境无法测量");
    let dir = Path::new(&app_data).join("dev.ningz.jolu");
    let workspace = std::env::temp_dir().join(format!("jolu-perf-{}", std::process::id()));
    std::fs::create_dir_all(&workspace).unwrap();
    for name in ["usage.db", "usage.db-wal", "usage.db-shm"] {
        let source = dir.join(name);
        if source.exists() {
            std::fs::copy(&source, workspace.join(name)).unwrap();
        }
    }
    workspace.join("usage.db")
}

/// 预热一次后取 `rounds` 次的中位数，避免首轮页缓存冷热差异。
fn median(rounds: usize, mut work: impl FnMut()) -> Duration {
    work();
    let mut samples: Vec<Duration> = (0..rounds).map(|_| {
        let started = Instant::now();
        work();
        started.elapsed()
    }).collect();
    samples.sort();
    samples[samples.len() / 2]
}

fn report(label: &str, value: Duration) {
    println!("{label:<44} {:>9.2} ms", value.as_secs_f64() * 1000.0);
}

#[test]
#[ignore = "复制本机真实应用库做性能基线；仅显式执行且不输出会话内容"]
fn perf_baseline() {
    let database = copy_app_database();
    let t_open1 = Instant::now();
    let conn = crate::db::open(&database).unwrap();
    report("db::open 首次打开", t_open1.elapsed());
    drop(conn);
    let t_open2 = Instant::now();
    let mut conn = crate::db::open(&database).unwrap();
    report("db::open 二次打开", t_open2.elapsed());

    let requests: i64 = conn.query_row("SELECT COUNT(*) FROM requests", [], |r| r.get(0)).unwrap();
    let events: i64 = conn.query_row("SELECT COUNT(*) FROM usage_events", [], |r| r.get(0)).unwrap();
    let files: i64 = conn.query_row("SELECT COUNT(*) FROM scan_state", [], |r| r.get(0)).unwrap();
    let max_ev: i64 = conn.query_row("SELECT COALESCE(MAX(id), 0) FROM usage_events", [], |r| r.get(0)).unwrap();
    println!("requests={requests} usage_events={events} scan_state={files} max_ev={max_ev}");

    // 先追平复制时刻之后的新增，再测稳态。
    let catch_up = Instant::now();
    crate::collector::scan(&mut conn);
    report("首轮追平扫描", catch_up.elapsed());
    let _ = crate::native_sources::scan(&mut conn);

    report("心跳全量扫描（无新增）", median(5, || { crate::collector::scan(&mut conn); }));
    report("本机来源扫描（无新增）", median(5, || { crate::native_sources::scan(&mut conn); }));

    let home = crate::creds::home().unwrap();
    let app_dir = crate::native_sources::app_data();
    for root in crate::antigravity_usage::discover_roots(&home) {
        report(&format!("native/antigravity {}", root.source_id), median(3, || {
            let _ = crate::antigravity_usage::scan_root(&mut conn, &root);
        }));
    }
    if let Some(zcode_source) = crate::native_sources::sources_at(&home, &app_dir)
        .into_iter()
        .find(|s| s.id == "native:zcode:main" && s.available)
    {
        report("native/zcode（无新增）", median(5, || {
            let _ = crate::native_sources::zcode(&mut conn, &zcode_source);
        }));
    }
    report("native/backfill_zcode_cwd", median(5, || {
        let _ = crate::native_sources::backfill_zcode_cwd(&mut conn, &home);
    }));

    let mut claude_files = Vec::new();
    for entry in walk(&home.join(".claude").join("projects")) {
        if entry.extension().is_some_and(|ext| ext == "jsonl") { claude_files.push(entry); }
    }
    if let Some(path) = claude_files.first().cloned() {
        report("单文件写事件扫描（无新增）", median(5, || {
            crate::collector::scan_paths(&mut conn, vec![path.clone()]);
        }));
    }

    for platform in ["claude", "codex"] {
        report(&format!("live_usage {platform}"), median(9, || {
            crate::session_presence::live_usage(&conn, platform, None).unwrap();
        }));
    }
    report("live_usage 八个平台合计（稳态 cursor）", median(5, || {
        for platform in ["claude", "codex", "gemini", "grok", "zcode", "trae", "qoder", "workbuddy"] {
            crate::session_presence::live_usage(&conn, platform, Some(max_ev)).unwrap();
        }
    }));
    report("live_usage 八个平台合计（冷全量 since=0）", median(5, || {
        for platform in ["claude", "codex", "gemini", "grok", "zcode", "trae", "qoder", "workbuddy"] {
            crate::session_presence::live_usage(&conn, platform, Some(0)).unwrap();
        }
    }));

    let now = chrono::Local::now().timestamp_millis();
    let f_30d = crate::usage_stats::StatsFilter {
        start: now - 30 * 86_400_000,
        end: now + 1,
        ..Default::default()
    };
    let f_total = crate::usage_stats::StatsFilter {
        start: 0,
        end: now + 1,
        ..Default::default()
    };
    report("usage_stats::overview（最近30天）", median(5, || {
        crate::usage_stats::overview(&conn, &f_30d).unwrap();
    }));
    report("usage_stats::overview（全部）", median(5, || {
        crate::usage_stats::overview(&conn, &f_total).unwrap();
    }));
    report("usage_stats::calls 第1页（最近30天）", median(5, || {
        crate::usage_stats::calls(&conn, &f_30d, 1).unwrap();
    }));
    report("usage_stats::calls 第1页（全部）", median(5, || {
        crate::usage_stats::calls(&conn, &f_total, 1).unwrap();
    }));
    report("sessions::list（全部）", median(5, || {
        crate::session_threads::list(&conn, &crate::session_threads::types::SessionFilter::default()).unwrap();
    }));

    let now = chrono::Local::now().timestamp_millis();
    for platform in ["claude", "codex"] {
        for period in ["today", "total"] {
            report(&format!("总览一次刷新 {platform}/{period}"), median(5, || {
                crate::db::token_totals_at(&conn, platform, None, None, now).unwrap();
                crate::db::usage_breakdown_at(&conn, platform, period, None, None, now).unwrap();
                crate::db::trend_at(&conn, platform, period, None, None, now).unwrap();
                crate::db::request_log_at(&conn, platform, period, 1, None, None, now).unwrap();
                crate::db::list_models_at(&conn, platform, period, None, now).unwrap();
                crate::db::cost_estimate_at(&conn, platform, period, None, None, now).unwrap();
                let (start, end) = crate::db::period_range_at(&conn, platform, period, now);
                crate::source_store::metrics(&conn, platform, start, end, None).unwrap();
            }));
        }
        report(&format!("token_totals {platform}"), median(9, || {
            crate::db::token_totals_at(&conn, platform, None, None, now).unwrap();
        }));
        report(&format!("usage_breakdown {platform}/total"), median(9, || {
            crate::db::usage_breakdown_at(&conn, platform, "total", None, None, now).unwrap();
        }));
        report(&format!("usage_trend {platform}/total"), median(9, || {
            crate::db::trend_at(&conn, platform, "total", None, None, now).unwrap();
        }));
        report(&format!("cost_estimate {platform}/total"), median(9, || {
            crate::db::cost_estimate_at(&conn, platform, "total", None, None, now).unwrap();
        }));
        report(&format!("list_models {platform}/total"), median(9, || {
            crate::db::list_models_at(&conn, platform, "total", None, now).unwrap();
        }));
        report(&format!("source_metrics {platform}/total"), median(9, || {
            let (start, end) = crate::db::period_range_at(&conn, platform, "total", now);
            crate::source_store::metrics(&conn, platform, start, end, None).unwrap();
        }));
        report(&format!("request_log {platform}/total 第 50 页"), median(9, || {
            crate::db::request_log_at(&conn, platform, "total", 50, None, None, now).unwrap();
        }));
        report(&format!("today_fresh_tokens {platform}"), median(9, || {
            crate::db::today_fresh_tokens(&conn, platform).unwrap();
        }));
    }

    report("usage_stats::activity（全年）", median(5, || {
        crate::usage_stats::activity(&conn, None, Vec::new(), now).unwrap();
    }));
    report("sessions::list（全文搜索命中）", median(5, || {
        crate::session_threads::list(
            &conn,
            &crate::session_threads::types::SessionFilter {
                search: Some("claude".into()),
                ..Default::default()
            },
        )
        .unwrap();
    }));
    report("sessions::list（全文搜索全扫未命中）", median(3, || {
        crate::session_threads::list(
            &conn,
            &crate::session_threads::types::SessionFilter {
                search: Some("__jolu_perf_miss_9f8e7d__".into()),
                ..Default::default()
            },
        )
        .unwrap();
    }));

    // 合成 10x 规模（复制原库约 5 万条扩展到 ~50 万条请求，测量物化汇总在 10x 规模下的查询延迟）
    let scale_path = database.parent().unwrap().join("usage-10x.db");
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    drop(conn);
    std::fs::copy(&database, &scale_path).unwrap();
    {
        let mut scale_conn = crate::db::open(&scale_path).unwrap();
        let t_seed = Instant::now();
        let max_orig_id: i64 = scale_conn
            .query_row("SELECT COALESCE(MAX(id), 0) FROM requests", [], |r| r.get(0))
            .unwrap();
        {
            let tx = scale_conn.transaction().unwrap();
            for k in 1..=9i64 {
                tx.execute(
                    "INSERT INTO requests(
                        platform, source, dedup_key, session_id, ts, model,
                        input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, total_tokens,
                        input_known, output_known, cache_read_known, cache_write_known, total_known,
                        effort, duration_ms, first_token_ms, status_code, native_outcome, input_semantics,
                        connection_id, attribution_source, provider_key, upstream_model, served_model,
                        cache_write_1h_tokens, caller_key
                    )
                    SELECT
                        platform, source || ':x' || ?1, dedup_key,
                        CASE WHEN session_id IS NOT NULL THEN session_id || ':x' || ?1 ELSE NULL END,
                        ts - ?1 * 86400000 * 30, model,
                        input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, total_tokens,
                        input_known, output_known, cache_read_known, cache_write_known, total_known,
                        effort, duration_ms, first_token_ms, status_code, native_outcome, input_semantics,
                        connection_id, attribution_source, provider_key, upstream_model, served_model,
                        cache_write_1h_tokens, caller_key
                    FROM requests
                    WHERE id <= ?2",
                    rusqlite::params![k, max_orig_id],
                )
                .unwrap();
            }
            tx.commit().unwrap();
        }
        let scale_requests: i64 = scale_conn.query_row("SELECT COUNT(*) FROM requests", [], |r| r.get(0)).unwrap();
        println!("10x_requests={scale_requests} seed_ms={:.2}", t_seed.elapsed().as_secs_f64() * 1000.0);

        let f_10x_30d = crate::usage_stats::StatsFilter {
            start: now - 30 * 86_400_000,
            end: now + 1,
            ..Default::default()
        };
        let f_10x_total = crate::usage_stats::StatsFilter {
            start: 0,
            end: now + 1,
            ..Default::default()
        };
        report("10x usage_stats::overview（最近30天）", median(5, || {
            crate::usage_stats::overview(&scale_conn, &f_10x_30d).unwrap();
        }));
        report("10x usage_stats::overview（全部）", median(5, || {
            crate::usage_stats::overview(&scale_conn, &f_10x_total).unwrap();
        }));
        report("10x usage_stats::calls 第1页（最近30天）", median(5, || {
            crate::usage_stats::calls(&scale_conn, &f_10x_30d, 1).unwrap();
        }));
        report("10x usage_stats::calls 第1页（全部）", median(5, || {
            crate::usage_stats::calls(&scale_conn, &f_10x_total, 1).unwrap();
        }));
        report("10x usage_stats::activity（全年）", median(5, || {
            crate::usage_stats::activity(&scale_conn, None, Vec::new(), now).unwrap();
        }));
        report("10x sessions::list（全部）", median(5, || {
            crate::session_threads::list(&scale_conn, &crate::session_threads::types::SessionFilter::default()).unwrap();
        }));
        report("10x live_usage claude", median(9, || {
            crate::session_presence::live_usage(&scale_conn, "claude", None).unwrap();
        }));
    }

    let _ = std::fs::remove_dir_all(database.parent().unwrap());
}

fn walk(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else { return out };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() { out.extend(walk(&path)); } else { out.push(path); }
    }
    out
}

/// 冷启动回填：全新数据库从头采集本机全部会话日志（首次安装的场景）。
#[test]
#[ignore = "从头读取本机全部会话日志计时；仅显式执行且不输出会话内容"]
fn perf_cold_backfill() {
    let workspace = std::env::temp_dir().join(format!("jolu-cold-{}", std::process::id()));
    std::fs::create_dir_all(&workspace).unwrap();
    let mut conn = crate::db::open(&workspace.join("usage.db")).unwrap();
    let started = Instant::now();
    let result = crate::collector::scan(&mut conn);
    let elapsed = started.elapsed();
    let requests: i64 = conn.query_row("SELECT COUNT(*) FROM requests", [], |r| r.get(0)).unwrap();
    println!("files={} requests={requests} errors={}", result.files_scanned, result.errors.len());
    report("冷启动全量回填", elapsed);
    drop(conn);
    let _ = std::fs::remove_dir_all(workspace);
}
