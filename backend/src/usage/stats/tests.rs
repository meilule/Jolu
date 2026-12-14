    #![allow(unused_imports)]
    use super::*;
    use std::collections::{BTreeMap, HashMap, HashSet};
    use chrono::{Local, NaiveDate, TimeZone};
    use rusqlite::Connection;
    use crate::db::{insert_records, RequestRecord};

    #[test]
    fn unknown_outcomes_are_separate_from_success_and_exported() {
        let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        for (key, outcome, status) in [("pending", Some("unknown"), None), ("old", None, None),
            ("error", Some("unknown"), Some(500)), ("cancel", Some("cancelled"), Some(500))] {
            conn.execute("INSERT INTO requests(platform,source,dedup_key,ts,total_tokens,total_known,native_outcome,status_code) VALUES('zcode','test',?1,10,5,1,?2,?3)",
                rusqlite::params![key, outcome, status]).unwrap();
        }
        let mut f = StatsFilter { start: 0, end: 100, ..Default::default() };
        let overview = overview(&conn, &f).unwrap();
        assert_eq!((overview.requests, overview.failed, overview.cancelled, overview.unknown), (4, 1, 1, 1));
        for (status, key) in [("success", "old"), ("error", "error"), ("cancelled", "cancel"), ("unknown", "pending")] {
            f.status = Some(status.into());
            assert!(f.validate().is_ok());
            let page = calls(&conn, &f, 1).unwrap();
            assert_eq!(page.rows.len(), 1);
            assert_eq!(page.rows[0].call_id, key);
        }
        let (csv, _) = calls_csv(&conn, &f).unwrap();
        assert!(csv.contains("状态未知"));
    }

    #[test]
    fn model_rows_carry_price_source_and_check_date() {
        let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        for (key, model) in [("1", "claude-sonnet-4-5"), ("2", "made-up-model")] {
            conn.execute(
                "INSERT INTO requests(platform,source,dedup_key,ts,model,total_tokens) VALUES('claude','test',?1,10,?2,5)",
                rusqlite::params![key, model],
            )
            .unwrap();
        }
        let filter: StatsFilter = serde_json::from_value(serde_json::json!({"start": 0, "end": 100})).unwrap();
        let rows = overview(&conn, &filter).unwrap().models;
        let known = rows.iter().find(|row| row.model.as_deref() == Some("claude-sonnet-4-5")).unwrap();
        assert!(known.price_source.as_deref().is_some_and(|url| url.starts_with("https://")));
        assert_eq!(known.price_checked.as_deref(), Some("2026-11-03"));
        let unknown = rows.iter().find(|row| row.model.as_deref() == Some("made-up-model")).unwrap();
        assert_eq!((unknown.price_source.as_deref(), unknown.price_checked.as_deref()), (None, None), "未收录不编出处");
    }

    #[test]
    fn source_breakdown_groups_by_connection_and_counts_unattributed_apart() {
        let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        conn.execute("INSERT INTO connections(id,platform,kind,name,status,created_ms) VALUES('c-a','codex','auth','工作号','connected',1)", []).unwrap();
        let insert = |key: &str, platform: &str, ts: i64, total: i64, known: i64, connection: Option<&str>| {
            conn.execute(
                "INSERT INTO requests(platform,source,dedup_key,ts,input_tokens,total_tokens,total_known,connection_id) VALUES(?1,'test',?2,?3,?4,?4,?5,?6)",
                rusqlite::params![platform, key, ts, total, known, connection],
            )
            .unwrap();
        };
        insert("1", "codex", 100, 50, 1, Some("c-a"));
        insert("2", "codex", 110, 30, 1, Some("c-a"));
        insert("3", "codex", 120, 0, 0, Some("c-gone"));
        insert("4", "codex", 130, 70, 1, None);
        insert("5", "claude", 140, 90, 1, Some("c-a"));
        insert("6", "codex", 999, 10, 1, Some("c-a"));
        let b = source_breakdown(&conn, Some("codex"), 0, 500).unwrap();
        assert_eq!(b.total_requests, 4);
        assert_eq!(b.unattributed_requests, 1, "没有归属的不并进任何一行");
        assert_eq!(b.rows.len(), 2);
        assert_eq!(b.rows[0], SourceRow { connection_id: "c-a".into(), name: Some("工作号".into()), requests: 2, tokens: Some(80) });
        assert_eq!(b.rows[1], SourceRow { connection_id: "c-gone".into(), name: None, requests: 1, tokens: None }, "全未知不当 0；已删连接没有名字");
        assert_eq!(source_breakdown(&conn, None, 0, 500).unwrap().total_requests, 5);
    }

    /// P4 审计 D6：「今日按来源」与「本地今日 Token」同为新鲜口径，缓存重读不计。
    #[test]
    fn source_breakdown_uses_the_same_fresh_measure_as_todays_tokens() {
        let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        conn.execute("INSERT INTO connections(id,platform,kind,name,status,created_ms) VALUES('c1','claude','api','主号','connected',1)", []).unwrap();
        let now = chrono::Local::now().timestamp_millis() - 1;
        conn.execute(
            "INSERT INTO requests(platform,source,dedup_key,ts,input_tokens,output_tokens,cache_read_tokens,total_tokens,connection_id)
             VALUES('claude','test','k',?1,10,5,1000,1015,'c1')",
            [now],
        )
        .unwrap();
        let (start, end) = crate::db::period_range(&conn, "claude", "today");
        let row = &source_breakdown(&conn, Some("claude"), start, end).unwrap().rows[0];
        assert_eq!(row.tokens, Some(15), "不能把 1000 缓存重读算进来源行");
        assert_eq!(row.tokens, crate::db::today_fresh_tokens(&conn, "claude").unwrap(), "与底部合计同口径");
    }

    fn rec(platform: &str, key: &str, ts: i64, model: &str, tokens: [Option<i64>; 5], session: Option<&str>) -> RequestRecord {
        RequestRecord {
            platform: platform.into(),
            source: format!("test-{platform}"),
            dedup_key: key.into(),
            session_id: session.map(String::from),
            ts,
            model: Some(model.into()),
            input_tokens: tokens[0],
            output_tokens: tokens[1],
            cache_read_tokens: tokens[2],
            cache_write_tokens: tokens[3],
            total_tokens: tokens[4],
            effort: None,
        }
    }

    fn seeded(records: &[RequestRecord]) -> (Connection, std::path::PathBuf) {
        // 并行测试的记录条数可能相同，按序号区分临时库，避免互相删除或写入
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("jolu-usage-stats-{}-{seq}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut conn = crate::db::open(&path).unwrap();
        insert_records(&mut conn, records).unwrap();
        (conn, path)
    }

    fn filter(start: i64, end: i64) -> StatsFilter {
        StatsFilter { start, end, ..Default::default() }
    }

    #[test]
    fn call_cost_is_priced_at_request_time_like_its_price_snapshot() {
        // DeepSeek 周末全天谷时（半价），工作日 07:00 UTC 是峰时。按请求时间计价，
        // 两条同量请求的费用比应为 0.5，且与单价拆解的「谷时」标记一致——不能随查看时刻变化。
        let saturday = chrono::Utc.with_ymd_and_hms(2026, 11, 7, 12, 0, 0).unwrap().timestamp_millis();
        let monday = chrono::Utc.with_ymd_and_hms(2026, 11, 9, 7, 0, 0).unwrap().timestamp_millis();
        let tokens = [Some(1_000_000), Some(100_000), Some(0), Some(0), Some(1_100_000)];
        let (conn, path) = seeded(&[
            rec("zcode", "off-peak", saturday, "deepseek-v4-flash", tokens, None),
            rec("zcode", "peak", monday, "deepseek-v4-flash", tokens, None),
        ]);
        let page = calls(&conn, &filter(saturday - 1, monday + 1), 1).unwrap();
        let row = |key: &str| page.rows.iter().find(|row| row.call_id == key).unwrap();
        let (off, peak) = (row("off-peak"), row("peak"));
        assert_eq!(off.price.as_ref().map(|p| p.off_peak), Some(true));
        assert_eq!(peak.price.as_ref().map(|p| p.off_peak), Some(false));
        let ratio = off.cost.unwrap() / peak.cost.unwrap();
        assert!((ratio - 0.5).abs() < 1e-9, "谷时应半价，实际比值 {ratio}");
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    /// 模型行在部分请求没有 Token 时仍要给已知小计。
    ///
    /// 现场（2026-11-22 本机）：ZCode 的 `deepseek-v4.1-flash-1017` 有 4987 条记录，
    /// 其中 29 条是取消/失败、没有 Token。`sum_known` 遇到一条未知就整组返回 None，
    /// 于是整行显示破折号，真实的 23 亿 Token 完全看不见。
    #[test]
    fn a_model_row_keeps_its_known_subtotal_when_some_requests_have_none() {
        let base = chrono::Utc.with_ymd_and_hms(2026, 11, 21, 12, 0, 0).unwrap().timestamp_millis();
        let done = [Some(1_000), Some(500), Some(0), Some(0), Some(1_500)];
        let unknown = [Some(0), Some(0), Some(0), Some(0), None];
        let (conn, path) = seeded(&[
            rec("zcode", "m-ok-1", base + 1_000, "deepseek-v4.1-flash-1017", done, None),
            rec("zcode", "m-ok-2", base + 2_000, "deepseek-v4.1-flash-1017", done, None),
            // 取消/失败：Token 全零且标记为未知，正是「没跑完所以没有用量」
            rec("zcode", "m-cancel", base + 3_000, "deepseek-v4.1-flash-1017", unknown, None),
            // 另一个 model id：两个中转商给同一个上游模型起了不同名字（:1017 vs -1017），
            // 它们是真实的两个来源，不该被合并
            rec("zcode", "m-colon", base + 4_000, "deepseek-v4.1-flash:1017", done, None),
        ]);
        let view = overview(&conn, &filter(base, base + 10_000)).unwrap();
        let row = |model: &str| view.models.iter().find(|m| m.model.as_deref() == Some(model)).unwrap();

        let dashed = row("deepseek-v4.1-flash-1017");
        assert_eq!(dashed.requests, 3);
        assert_eq!(dashed.tokens, None, "有一条未知，整组合计不能当成完整值");
        assert_eq!(dashed.known_tokens, 3_000, "已知小计必须是真实值，不能因一条未知就归零");
        assert_eq!(dashed.known_requests, 2, "覆盖 3 条里的 2 条");

        let colon = row("deepseek-v4.1-flash:1017");
        assert_eq!(colon.requests, 1);
        assert_eq!(colon.tokens, Some(1_500), "全覆盖的家保持原有语义");
        assert_eq!((colon.known_tokens, colon.known_requests), (1_500, 1));

        // 排序按已知小计：部分未知的行（3000）不能因为 tokens 是 None 就落到全覆盖行（1500）后面
        let order: Vec<_> = view.models.iter().map(|m| m.model.clone().unwrap()).collect();
        assert_eq!(
            order,
            vec!["deepseek-v4.1-flash-1017", "deepseek-v4.1-flash:1017"],
            "排序用已知小计，不是可能为 None 的合计：{order:?}"
        );
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn unpriced_reasons_separate_absent_usage_from_partial_fields() {
        let base = local_ms(NaiveDate::from_ymd_opt(2026, 10, 21).unwrap());
        let (conn, path) = seeded(&[
            rec("claude", "missing-price", base + 1, "unknown-model", [Some(1); 5], None),
            rec("claude", "absent", base + 2, "claude-sonnet-4-5", [None; 5], None),
            rec("codex", "partial", base + 3, "gpt-5", [Some(100), None, None, None, None], None),
            rec("claude", "total-only", base + 4, "claude-sonnet-4-5", [None, None, None, None, Some(100)], None),
            rec("claude", "zero", base + 5, "claude-sonnet-4-5", [Some(0); 5], None),
        ]);
        let summary = serde_json::to_value(overview(&conn, &filter(base, base + 100)).unwrap().cost).unwrap();
        assert_eq!(summary["unpriced_no_usage"], 1);
        assert_eq!(summary["unpriced_partial"], 2);
        assert_eq!(summary["unpriced_no_price"], serde_json::json!(["claude:unknown-model"]));
        assert_eq!(summary["priced_requests"], 1, "真实零仍应计价");
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn overview_normalizes_input_and_keeps_unknown_fields_unknown() {
        let base = local_ms(NaiveDate::from_ymd_opt(2026, 10, 21).unwrap());
        let (conn, path) = seeded(&[
            rec("codex", "c1", base + 1_000, "gpt-5", [Some(1_000), Some(200), Some(800), Some(0), Some(1_200)], Some("s1")),
            rec("claude", "a1", base + 2_000, "claude-sonnet-4-5", [Some(100), Some(50), Some(300), Some(0), Some(450)], Some("s2")),
            rec("claude", "a0", base - 86_400_000 + 1_000, "claude-sonnet-4-5", [Some(10), Some(5), Some(0), Some(0), Some(15)], None),
        ]);
        let o = overview(&conn, &filter(base, base + 86_400_000)).unwrap();
        assert_eq!(o.requests, 2);
        assert_eq!(o.tokens.fresh_input, Some(200 + 100), "Codex 扣掉缓存读取，Claude 原样");
        assert_eq!(o.tokens.cache_read, Some(1_100));
        assert_eq!(o.tokens.total, Some(1_650));
        assert_eq!(o.previous_total, Some(15));
        assert_eq!(o.cost.requests, 2);
        assert_eq!(o.providers.len(), 2);
        assert_eq!(o.sessions[0].session_id, "s1");
        assert_eq!(o.trend.bucket, "1h");
        assert_eq!(o.trend.points.len(), 24);
        // 来源元数据与统计同一批行：数据时间是范围内最后一条，最早可用记录不受范围限制
        assert_eq!(o.provenance.data_at, Some(base + 2_000));
        assert_eq!(o.provenance.earliest_available, Some(base - 86_400_000 + 1_000));
        assert_eq!((o.provenance.window_start, o.provenance.window_end), (base, base + 86_400_000));
        assert_eq!(o.provenance.unit, crate::data_contract::Unit::Tokens);
        assert_eq!(
            o.provenance.completeness,
            crate::data_contract::Completeness::AsRecorded,
            "本机采集无法对照源端证明完整，只能是「已采到的部分」"
        );
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    /// P4 审计 D8：今天上午 10 点对比的应是昨天 0–10 点，而不是昨天最后 10 小时。
    #[test]
    fn todays_comparison_uses_the_same_hours_of_yesterday() {
        let today = local_ms(NaiveDate::from_ymd_opt(2026, 10, 21).unwrap());
        let yesterday = local_ms(NaiveDate::from_ymd_opt(2026, 10, 20).unwrap());
        let hour = 3_600_000;
        let (conn, path) = seeded(&[
            rec("claude", "y-morning", yesterday + 5 * hour, "claude-sonnet-4-5", [Some(60), Some(40), Some(0), Some(0), Some(100)], None),
            rec("claude", "y-evening", yesterday + 20 * hour, "claude-sonnet-4-5", [Some(5), Some(2), Some(0), Some(0), Some(7)], None),
            rec("claude", "t-morning", today + 2 * hour, "claude-sonnet-4-5", [Some(1), Some(1), Some(0), Some(0), Some(2)], None),
        ]);
        let o = overview(&conn, &filter(today, today + 10 * hour)).unwrap();
        assert_eq!(o.previous_total, Some(100), "应对比昨天 0–10 点（100），不是昨天 14–24 点（7）");
        // 整天区间平移结果不变
        assert_eq!(previous_window(today, today + 24 * hour), (yesterday, today));
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn overview_keeps_known_token_subtotal_when_native_requests_have_no_tokens() {
        let base = local_ms(NaiveDate::from_ymd_opt(2026, 10, 21).unwrap());
        let (conn, path) = seeded(&[
            rec("codex", "coverage-c", base + 1_000, "gpt-5", [Some(100), Some(20), Some(60), Some(0), Some(120)], None),
            rec("claude", "coverage-a", base + 2_000, "claude-sonnet-4-5", [Some(20), Some(10), Some(0), Some(0), Some(30)], None),
            rec("qoder", "coverage-q", base + 3_000, "qfmodel", [None; 5], None),
        ]);
        let all = overview(&conn, &filter(base, base + 3_600_000)).unwrap();
        assert_eq!(all.tokens.total, None, "未知请求不能伪装成完整总量");
        let json = serde_json::to_value(&all).unwrap();
        assert_eq!(json["token_coverage"]["known_total"], 150, "未知原生记录不能抹掉已知 Token 合计");
        assert_eq!(json["token_coverage"]["known_requests"], 2);
        assert_eq!(json["token_coverage"]["cache_hit_rate"], 0.5, "缓存分子与分母必须来自同一批可计算请求");
        assert_eq!(json["token_coverage"]["cache_requests"], 2);
        let qoder = overview(&conn, &StatsFilter { platform: Some("qoder".into()), ..filter(base, base + 3_600_000) }).unwrap();
        let json = serde_json::to_value(qoder).unwrap();
        assert!(json["token_coverage"]["known_total"].is_null(), "全部未知时不能显示零");
        assert_eq!(json["token_coverage"]["known_requests"], 0);
        assert!(json["token_coverage"]["cache_hit_rate"].is_null());
        assert_eq!(json["token_coverage"]["cache_requests"], 0);
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn missing_cache_field_makes_that_split_unknown_and_platform_filter_applies() {
        let base = local_ms(NaiveDate::from_ymd_opt(2026, 10, 21).unwrap());
        let (conn, path) = seeded(&[
            rec("claude", "a1", base + 1_000, "claude-sonnet-4-5", [Some(100), Some(50), None, Some(0), Some(150)], None),
            rec("codex", "c1", base + 2_000, "gpt-5", [Some(10), Some(5), Some(0), Some(0), Some(15)], None),
        ]);
        let all = overview(&conn, &filter(base, base + 3_600_000)).unwrap();
        assert_eq!(all.tokens.cache_read, None);
        assert_eq!(all.cache_hit_rate, None);
        assert_eq!(all.trend.bucket, "1h");
        let codex = overview(&conn, &StatsFilter { platform: Some("codex".into()), ..filter(base, base + 3_600_000) }).unwrap();
        assert_eq!(codex.tokens.cache_read, Some(0));
        assert_eq!(codex.requests, 1);
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn calls_paginate_newest_first_and_search_by_session() {
        let base = local_ms(NaiveDate::from_ymd_opt(2026, 10, 21).unwrap());
        let records: Vec<_> = (0..22)
            .map(|i| rec("claude", &format!("k{i}"), base + i * 1_000, "claude-sonnet-4-5", [Some(1), Some(1), Some(0), Some(0), Some(2)], Some(if i == 3 { "needle" } else { "other" })))
            .collect();
        let (conn, path) = seeded(&records);
        let page = calls(&conn, &filter(base, base + 60_000), 1).unwrap();
        assert_eq!(page.total_count, 22);
        assert_eq!(page.page_count, 2);
        assert_eq!(page.rows.len(), 20);
        assert_eq!(page.rows[0].call_id, "k21");
        assert_eq!(page.models, vec!["claude-sonnet-4-5".to_string()]);
        let found = calls(&conn, &StatsFilter { search: Some("needle".into()), ..filter(base, base + 60_000) }, 1).unwrap();
        assert_eq!(found.total_count, 1);
        assert_eq!(found.rows[0].call_id, "k3");
        let (csv, count) = calls_csv(&conn, &filter(base, base + 60_000)).unwrap();
        assert_eq!(count, 22);
        assert!(csv.starts_with('\u{feff}'));
        assert_eq!(csv.lines().count(), 23);
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn day_buckets_follow_local_midnight() {
        let start = local_ms(NaiveDate::from_ymd_opt(2026, 10, 15).unwrap());
        let end = local_ms(NaiveDate::from_ymd_opt(2026, 10, 22).unwrap());
        let (kind, ranges) = buckets(start, end);
        assert_eq!(kind, "day");
        assert_eq!(ranges.len(), 7);
        assert_eq!(ranges[0].2, "10/15");
        let (kind, ranges) = buckets(start, start + 12 * 3_600_000 + 1);
        assert_eq!(kind, "1h");
        assert_eq!(ranges.len(), 13);
        assert_eq!(ranges[12].2, "12:00");
        let (kind, ranges) = buckets(start, start + 2 * 86_400_000);
        assert_eq!(kind, "2h");
        assert_eq!(ranges.len(), 24);
    }

    #[test]
    fn csv_cells_are_quoted_when_needed() {
        assert_eq!(csv_cell("a,b"), "\"a,b\"");
        assert_eq!(csv_cell("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_cell("plain"), "plain");
    }

    /// P4 审计 D11：会话里有记录没给 Token 时，榜单给已知部分并带上未提供的次数，不把未知当 0。
    #[test]
    fn top_sessions_keep_unknown_requests_apart() {
        let base = local_ms(NaiveDate::from_ymd_opt(2026, 10, 21).unwrap());
        let (conn, path) = seeded(&[
            rec("claude", "k1", base + 1_000, "claude-sonnet-4-5", [Some(60), Some(40), Some(0), Some(0), Some(100)], Some("s")),
            rec("claude", "k2", base + 2_000, "claude-sonnet-4-5", [None; 5], Some("s")),
            rec("claude", "k3", base + 3_000, "claude-sonnet-4-5", [None; 5], Some("only-unknown")),
        ]);
        let o = overview(&conn, &filter(base, base + 3_600_000)).unwrap();
        assert_eq!(o.sessions.len(), 1, "一条已知都没有的会话无从排名，不进榜");
        assert_eq!((o.sessions[0].tokens, o.sessions[0].unknown_requests), (100, 1));
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn top_sessions_fills_cwd_from_source() {
        let base = local_ms(NaiveDate::from_ymd_opt(2026, 10, 21).unwrap());
        let (conn, path) = seeded(&[
            rec("claude", "a1", base + 1_000, "claude-sonnet-4-5", [Some(100), Some(50), Some(0), Some(0), Some(150)], Some("with-cwd")),
            rec("claude", "a2", base + 2_000, "claude-sonnet-4-5", [Some(10), Some(5), Some(0), Some(0), Some(15)], Some("gone")),
            rec("claude", "a3", base + 3_000, "claude-sonnet-4-5", [Some(10), Some(5), Some(0), Some(0), Some(15)], Some("with-cwd")),
            rec("codex", "c1", base + 4_000, "gpt-5", [Some(10), Some(5), Some(0), Some(0), Some(15)], Some("unregistered")),
        ]);
        let dir = std::env::temp_dir().join(format!("jolu-top-sessions-cwd-{}", std::process::id()));
        let projects = dir.join(".claude").join("projects").join("demo");
        std::fs::create_dir_all(&projects).unwrap();
        let file = projects.join("with-cwd.jsonl");
        std::fs::write(&file, "{\"type\":\"user\",\"cwd\":\"D:\\\\work\\\\demo-app\",\"sessionId\":\"with-cwd\"}\n").unwrap();
        let missing = projects.join("gone.jsonl");
        for p in [&file, &missing] {
            conn.execute("INSERT INTO scan_state(path, offset, mtime) VALUES(?1, 0, 0)", [p.to_string_lossy()]).unwrap();
        }
        let o = overview(&conn, &filter(base, base + 86_400_000)).unwrap();
        let with = o.sessions.iter().find(|s| s.session_id == "with-cwd").unwrap();
        assert_eq!(with.cwd.as_deref(), Some("D:\\work\\demo-app"));
        let gone = o.sessions.iter().find(|s| s.session_id == "gone").unwrap();
        assert_eq!(gone.cwd, None, "来源文件不存在时不猜项目");
        let unregistered = o.sessions.iter().find(|s| s.session_id == "unregistered").unwrap();
        assert_eq!(unregistered.cwd, None, "没有登记来源文件时不猜项目");
        drop(conn);
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 失败口径：error 计失败，cancelled 不算失败也不算成功，三种状态筛选互斥且合起来
    /// 覆盖全部有结论的行。这条测试锁定「取消不算失败」是有意为之，改动口径时必须同步改它。
    #[test]
    fn cancelled_is_neither_failure_nor_success() {
        let base = local_ms(NaiveDate::from_ymd_opt(2026, 11, 21).unwrap());
        let (conn, path) = seeded(&[
            rec("zcode", "ok", base + 1_000, "glm-4.7", [Some(10), Some(5), Some(0), Some(0), Some(15)], None),
            rec("zcode", "err", base + 2_000, "glm-4.7", [Some(10), Some(5), Some(0), Some(0), Some(15)], None),
            rec("zcode", "cancel", base + 3_000, "glm-4.7", [Some(10), Some(5), Some(0), Some(0), Some(15)], None),
            // 没有原生结论、也没有状态码的本机记录按成功处理
            rec("claude", "native-ok", base + 4_000, "claude-sonnet-4-5", [Some(10), Some(5), Some(0), Some(0), Some(15)], None),
            // 取消时上游可能留下非 2xx：cancelled 优先，不能既算取消又算失败
            rec("zcode", "cancel-500", base + 5_000, "glm-4.7", [Some(10), Some(5), Some(0), Some(0), Some(15)], None),
        ]);
        for (key, outcome) in [("ok", "success"), ("err", "failed"), ("cancel", "cancelled"), ("cancel-500", "cancelled")] {
            conn.execute(
                "UPDATE requests SET native_outcome = ?2 WHERE platform = 'zcode' AND dedup_key = ?1",
                rusqlite::params![key, outcome],
            ).unwrap();
        }
        conn.execute(
            "UPDATE requests SET status_code = 502 WHERE platform = 'zcode' AND dedup_key = 'cancel-500'",
            [],
        ).unwrap();

        let range = filter(base, base + 86_400_000);
        let o = overview(&conn, &range).unwrap();
        assert_eq!((o.requests, o.failed, o.cancelled), (5, 1, 2), "取消不并进失败数（即便带了 502）");
        assert_eq!(
            (o.requests - o.failed - o.cancelled) as f64 / o.requests as f64, 0.4,
            "成功率 = 成功 / 全部：2 条成功（含无状态码的本机记录）、1 失败、2 取消",
        );

        // 状态筛选：三档互斥，合起来正好是全部行
        let keys = |status: &str| -> Vec<String> {
            let mut f = filter(base, base + 86_400_000);
            f.status = Some(status.into());
            let mut ids: Vec<String> = calls(&conn, &f, 1).unwrap().rows.into_iter().map(|r| r.call_id).collect();
            ids.sort();
            ids
        };
        assert_eq!(keys("success"), vec!["native-ok", "ok"], "取消不能落进成功筛选");
        assert_eq!(keys("error"), vec!["err"], "取消不能落进失败筛选");
        assert_eq!(keys("cancelled"), vec!["cancel", "cancel-500"]);
        assert_eq!(
            keys("success").len() + keys("error").len() + keys("cancelled").len(), 5,
            "三档必须正好划分全部行：重复会让成功率被扣两次，遗漏会让某行哪档都不在",
        );

        // 明细行与 CSV 也带出独立状态
        let row = |key: &str| {
            calls(&conn, &range, 1).unwrap().rows.into_iter().find(|r| r.call_id == key).unwrap()
        };
        assert_eq!((row("cancel").failed, row("cancel").cancelled), (false, true));
        assert_eq!((row("err").failed, row("err").cancelled), (true, false));
        assert_eq!((row("cancel-500").failed, row("cancel-500").cancelled), (false, true), "cancel 优先于 502");
        let (csv, _) = calls_csv(&conn, &range).unwrap();
        assert!(csv.contains("已取消"), "CSV 状态列不能把取消写成失败");
        assert!(csv.contains("失败") && !csv.contains("失败 已取消"));

        // 非法状态值仍要被校验拦住；cancelled 必须放行
        let mut bad = filter(base, base + 1);
        bad.status = Some("canceled".into());
        assert!(bad.validate().is_err());
        let mut good = filter(base, base + 1);
        good.status = Some("cancelled".into());
        assert!(good.validate().is_ok());
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn billing_scope_splits_api_and_subscription_and_gemini_prices_without_cache_write() {
        let base = local_ms(NaiveDate::from_ymd_opt(2026, 11, 20).unwrap());
        let (conn, path) = seeded(&[
            // Gemini 缺 cache_write_tokens（cache_write_known = 0），仍应计价
            rec("gemini", "g1", base + 1_000, "gemini-2.5-pro", [Some(100_000), Some(20_000), Some(0), None, Some(120_000)], None),
            // API 连接（倍率 0.5）
            rec("claude", "c-api", base + 2_000, "claude-sonnet-4-5", [Some(1_000_000), Some(0), Some(0), Some(0), Some(1_000_000)], None),
            // 订阅连接
            rec("claude", "c-sub", base + 3_000, "claude-sonnet-4-5", [Some(1_000_000), Some(0), Some(0), Some(0), Some(1_000_000)], None),
            // 同模型一条取消无用量，模型行仍应保留已知费用小计
            rec("claude", "c-cancel", base + 4_000, "claude-sonnet-4-5", [None; 5], None),
        ]);
        conn.execute(
            "INSERT INTO connections(id,platform,kind,name,status,created_ms,billing_mode,price_multiplier)
             VALUES('conn-api','claude','api','半价中转','connected',1,'api',0.5),
                   ('conn-sub','claude','auth','官方订阅','connected',1,'auto',1.0)",
            [],
        ).unwrap();
        conn.execute("UPDATE requests SET connection_id='conn-api' WHERE dedup_key='c-api'", []).unwrap();
        conn.execute("UPDATE requests SET connection_id='conn-sub' WHERE dedup_key='c-sub'", []).unwrap();

        let all = overview(&conn, &filter(base, base + 86_400_000)).unwrap();
        assert_eq!(all.cost.priced_requests, 3, "Gemini 缺 cache_write 也应成功计价");
        assert!((all.cost.subscription_amount - 3.0).abs() < 1e-6);
        assert!(all.cost.api_amount > 1.5, "包含半价 API ($1.5) + 未归属 Gemini API");

        let claude_row = all.models.iter().find(|m| m.model.as_deref() == Some("claude-sonnet-4-5")).unwrap();
        assert_eq!(claude_row.priced_requests, 2);
        assert!((claude_row.cost.unwrap() - 4.5).abs() < 1e-6, "部分取消不应抹掉模型行已知费用（$1.5 + $3.0 = $4.5）");

        let mut only_api = filter(base, base + 86_400_000);
        only_api.billing_scope = Some("api".into());
        let api_view = overview(&conn, &only_api).unwrap();
        assert_eq!(api_view.cost.subscription_amount, 0.0);
        assert_eq!(api_view.cost.priced_requests, 2);

        let mut only_sub = filter(base, base + 86_400_000);
        only_sub.billing_scope = Some("subscription".into());
        let sub_view = overview(&conn, &only_sub).unwrap();
        assert_eq!(sub_view.requests, 1);
        assert!((sub_view.cost.amount - 3.0).abs() < 1e-6);

        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    /// P0 回归：
    /// 1) excludes_cache 缺 cache_write 时仍可算命中率（如 Antigravity / DSH）；
    /// 2) 趋势分桶混入单条 unknown 语义记录时，不把整根柱子抹零，并回报 unknown_requests 与 cache_hit_rate；
    /// 3) ModelRow.cache_hit_rate 不因单条取消/未知行归零；
    /// 4) 存量 Claude `<synthetic>` 零 Token 伪行自动从统计中排除。
    #[test]
    fn p0_excludes_cache_hit_rate_trend_partial_bucket_and_synthetic_exclusion() {
        let base = local_ms(NaiveDate::from_ymd_opt(2026, 11, 21).unwrap());
        let (conn, path) = seeded(&[
            // 正常 Claude 行：有缓存读 800、新增输入 200 → 命中率 80%
            rec("claude", "c-ok", base + 1_000, "claude-sonnet-4-5", [Some(200), Some(50), Some(800), Some(0), Some(1_050)], None),
            // 同模型一条取消行（无 Token）
            rec("claude", "c-cancel", base + 2_000, "claude-sonnet-4-5", [None; 5], None),
            // Claude `<synthetic>` 零 Token 伪行（应被排除）
            rec("claude", "c-syn", base + 3_000, "<synthetic>", [Some(0), Some(0), Some(0), Some(0), Some(0)], None),
        ]);
        // 一条 excludes_cache 但 cache_write_known=0 的原生记录（如 Antigravity）
        crate::source_store::write(&conn, &[crate::source_store::Record {
            request: RequestRecord {
                platform: "antigravity".into(),
                source: "native:antigravity:default".into(),
                dedup_key: "ag-1".into(),
                session_id: Some("native:antigravity:default:s1".into()),
                ts: base + 4_000,
                model: Some("gemini-4-neon-xhigh".into()),
                input_tokens: Some(3_000),
                output_tokens: Some(800),
                cache_read_tokens: Some(177_000),
                cache_write_tokens: None,
                total_tokens: Some(180_800),
                effort: None,
            },
            input_semantics: "excludes_cache",
            credits: None,
            original_credits: None,
            billable: None,
            context_ratio: None,
            reasoning: None,
            tool: None,
            duration_ms: Some(15_000),
            first_token_ms: Some(10_000),
            cache_write_1h: None,
        }]).unwrap();
        // 一条 input_semantics='unknown' 的 workbuddy 记录（曾导致整日趋势桶归零）
        crate::source_store::write(&conn, &[crate::source_store::Record {
            request: RequestRecord {
                platform: "workbuddy".into(),
                source: "native:workbuddy:main".into(),
                dedup_key: "wb-1".into(),
                session_id: None,
                ts: base + 5_000,
                model: Some("glm-5".into()),
                input_tokens: Some(100),
                output_tokens: Some(20),
                cache_read_tokens: None,
                cache_write_tokens: None,
                total_tokens: Some(120),
                effort: None,
            },
            input_semantics: "unknown",
            credits: None,
            original_credits: None,
            billable: None,
            context_ratio: None,
            reasoning: None,
            tool: None,
            duration_ms: None,
            first_token_ms: None,
            cache_write_1h: None,
        }]).unwrap();

        let o = overview(&conn, &filter(base, base + 86_400_000)).unwrap();
        // `<synthetic>` 应被排除：共 4 条有效请求（c-ok, c-cancel, ag-1, wb-1）
        assert_eq!(o.requests, 4);
        assert!(!o.cost.unpriced_no_price.iter().any(|m| m.contains("<synthetic>")));

        // 趋势图第 0 个 1h 桶不能被 wb-1 / c-cancel 吞零
        let b0 = &o.trend.points[0];
        assert_eq!(b0.fresh_input, Some(3_200), "已知新鲜输入 = 200 + 3000");
        assert_eq!(b0.cache_read, Some(177_800));
        assert_eq!(b0.unknown_requests, 2, "c-cancel 和 wb-1 缺分项或语义未知");
        assert!(b0.cache_hit_rate.unwrap() > 0.98);

        // Antigravity excludes_cache 缺 cache_write 仍可计算准确命中率：177_000 / 180_000 = 98.333%
        let ag = overview(&conn, &StatsFilter { platform: Some("antigravity".into()), ..filter(base, base + 86_400_000) }).unwrap();
        let rate = ag.cache_hit_rate.expect("excludes_cache 缺 cache_write 不应导致命中率为空");
        assert!((rate - (177_000.0 / 180_000.0)).abs() < 1e-6);

        // Claude 模型行虽含 1 条取消行，命中率仍保留 80%
        let claude_m = o.models.iter().find(|m| m.model.as_deref() == Some("claude-sonnet-4-5")).unwrap();
        assert!((claude_m.cache_hit_rate.unwrap() - 0.8).abs() < 1e-6);

        // Antigravity 写入的 first_token_ms 应完整落库并透传到调用明细
        let ag_calls = calls(&conn, &StatsFilter { platform: Some("antigravity".into()), ..filter(base, base + 86_400_000) }, 1).unwrap();
        assert_eq!(ag_calls.rows[0].first_token_ms, Some(10_000));
        assert_eq!(ag_calls.rows[0].duration_ms, Some(15_000));

        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn includes_cache_query_subtracts_cache_write_consistently() {
        let base = local_ms(NaiveDate::from_ymd_opt(2026, 10, 21).unwrap());
        let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        crate::source_store::write(&conn, &[crate::source_store::Record {
            request: RequestRecord {
                platform: "workbuddy".into(),
                source: "native:workbuddy:main".into(),
                dedup_key: "wb-cw".into(),
                session_id: None,
                ts: base + 1_000,
                model: Some("deepseek-v4.1-flash".into()),
                input_tokens: Some(1_000),
                output_tokens: Some(50),
                cache_read_tokens: Some(600),
                cache_write_tokens: Some(200),
                total_tokens: Some(1_050),
                effort: None,
            },
            input_semantics: "includes_cache",
            credits: None,
            original_credits: None,
            billable: None,
            context_ratio: None,
            reasoning: None,
            tool: None,
            duration_ms: None,
            first_token_ms: None,
            cache_write_1h: None,
        }]).unwrap();
        let o = overview(&conn, &StatsFilter { start: base, end: base + 86_400_000, ..Default::default() }).unwrap();
        assert_eq!(o.tokens.fresh_input, Some(200));
        let page = calls(&conn, &StatsFilter { start: base, end: base + 86_400_000, ..Default::default() }, 1).unwrap();
        assert_eq!(page.rows[0].fresh_input, Some(200));
    }

    fn assert_opt_f64_eq(a: Option<f64>, b: Option<f64>, ctx: &str) {
        match (a, b) {
            (None, None) => {}
            (Some(x), Some(y)) => assert!((x - y).abs() < 1e-9, "{ctx}: {x} vs {y}"),
            _ => panic!("{ctx}: {a:?} vs {b:?}"),
        }
    }

    fn assert_cost_summary_eq(a: &CostSummary, b: &CostSummary, ctx: &str) {
        assert!((a.amount - b.amount).abs() < 1e-9, "{ctx} amount: {} vs {}", a.amount, b.amount);
        assert!((a.api_amount - b.api_amount).abs() < 1e-9, "{ctx} api_amount: {} vs {}", a.api_amount, b.api_amount);
        assert!((a.subscription_amount - b.subscription_amount).abs() < 1e-9, "{ctx} sub_amount: {} vs {}", a.subscription_amount, b.subscription_amount);
        assert_eq!(a.free_requests, b.free_requests, "{ctx} free_requests");
        assert_eq!(a.priced_requests, b.priced_requests, "{ctx} priced_requests");
        assert_eq!(a.requests, b.requests, "{ctx} requests");
        assert!((a.credits - b.credits).abs() < 1e-9, "{ctx} credits: {} vs {}", a.credits, b.credits);
        assert_eq!(a.credited_requests, b.credited_requests, "{ctx} credited_requests");
        assert_opt_f64_eq(a.official_cost_usd, b.official_cost_usd, &format!("{ctx} official_cost"));
        assert_eq!(a.official_synced_ms, b.official_synced_ms, "{ctx} official_synced_ms");
        assert_opt_f64_eq(a.subscription_ref_amount, b.subscription_ref_amount, &format!("{ctx} sub_ref_amount"));
        assert_opt_f64_eq(a.subscription_ref_credits, b.subscription_ref_credits, &format!("{ctx} sub_ref_credits"));
        assert_eq!(a.unpriced_no_price, b.unpriced_no_price, "{ctx} unpriced_no_price");
        assert_eq!(a.unpriced_no_usage, b.unpriced_no_usage, "{ctx} unpriced_no_usage");
        assert_eq!(a.unpriced_partial, b.unpriced_partial, "{ctx} unpriced_partial");
    }

    fn assert_overview_eq(a: &Overview, b: &Overview, ctx: &str) {
        assert_eq!(a.tokens, b.tokens, "{ctx} tokens");
        assert_eq!(a.token_coverage.known_total, b.token_coverage.known_total, "{ctx} cov.known_total");
        assert_eq!(a.token_coverage.known_requests, b.token_coverage.known_requests, "{ctx} cov.known_requests");
        assert_opt_f64_eq(a.token_coverage.cache_hit_rate, b.token_coverage.cache_hit_rate, &format!("{ctx} cov.hit"));
        assert_eq!(a.token_coverage.cache_requests, b.token_coverage.cache_requests, "{ctx} cov.cache_requests");
        assert_eq!(a.provenance.origin, b.provenance.origin, "{ctx} prov.origin");
        assert_eq!(a.provenance.data_at, b.provenance.data_at, "{ctx} prov.data_at");
        assert_eq!(a.provenance.earliest_available, b.provenance.earliest_available, "{ctx} prov.earliest");
        assert_eq!(a.provenance.window_start, b.provenance.window_start, "{ctx} prov.ws");
        assert_eq!(a.provenance.window_end, b.provenance.window_end, "{ctx} prov.we");
        assert_eq!(a.requests, b.requests, "{ctx} requests");
        assert_eq!(a.failed, b.failed, "{ctx} failed");
        assert_eq!(a.cancelled, b.cancelled, "{ctx} cancelled");
        assert_eq!(a.unknown, b.unknown, "{ctx} unknown");
        assert_opt_f64_eq(a.cache_hit_rate, b.cache_hit_rate, &format!("{ctx} cache_hit_rate"));
        assert_cost_summary_eq(&a.cost, &b.cost, &format!("{ctx} cost"));
        assert_eq!(a.previous_total, b.previous_total, "{ctx} previous_total");
        assert_eq!(a.attributed, b.attributed, "{ctx} attributed");
        assert_eq!(a.trend.bucket, b.trend.bucket, "{ctx} trend.bucket");
        assert_eq!(a.trend.points.len(), b.trend.points.len(), "{ctx} trend.len");
        for (i, (pa, pb)) in a.trend.points.iter().zip(&b.trend.points).enumerate() {
            assert_eq!((pa.start, pa.end, &pa.label), (pb.start, pb.end, &pb.label), "{ctx} trend[{i}] bounds");
            assert_eq!((pa.fresh_input, pa.output, pa.cache_read, pa.cache_write, pa.total),
                       (pb.fresh_input, pb.output, pb.cache_read, pb.cache_write, pb.total), "{ctx} trend[{i}] split");
            assert_eq!((pa.requests, pa.unknown_requests), (pb.requests, pb.unknown_requests), "{ctx} trend[{i}] reqs");
            assert_opt_f64_eq(pa.cache_hit_rate, pb.cache_hit_rate, &format!("{ctx} trend[{i}] hit"));
            assert!((pa.cost - pb.cost).abs() < 1e-9, "{ctx} trend[{i}] cost: {} vs {}", pa.cost, pb.cost);
        }
        assert_eq!(a.models.len(), b.models.len(), "{ctx} models.len");
        for (i, (ma, mb)) in a.models.iter().zip(&b.models).enumerate() {
            assert_eq!((&ma.platform, &ma.model, ma.requests, ma.tokens, ma.known_tokens, ma.known_requests, ma.priced_requests),
                       (&mb.platform, &mb.model, mb.requests, mb.tokens, mb.known_tokens, mb.known_requests, mb.priced_requests),
                       "{ctx} model[{i}]");
            assert_opt_f64_eq(ma.cache_hit_rate, mb.cache_hit_rate, &format!("{ctx} model[{i}] hit"));
            assert_opt_f64_eq(ma.avg_duration_ms, mb.avg_duration_ms, &format!("{ctx} model[{i}] dur"));
            assert_opt_f64_eq(ma.cost, mb.cost, &format!("{ctx} model[{i}] cost"));
            assert_eq!((&ma.price_source, &ma.price_checked), (&mb.price_source, &mb.price_checked), "{ctx} model[{i}] src");
            assert_opt_f64_eq(ma.multiplier_hint, mb.multiplier_hint, &format!("{ctx} model[{i}] mult"));
        }
        assert_eq!(a.providers.len(), b.providers.len(), "{ctx} providers.len");
        for (i, (pa, pb)) in a.providers.iter().zip(&b.providers).enumerate() {
            assert_eq!((&pa.platform, pa.requests, pa.tokens, pa.known_tokens, pa.known_requests),
                       (&pb.platform, pb.requests, pb.tokens, pb.known_tokens, pb.known_requests), "{ctx} provider[{i}]");
            assert_cost_summary_eq(&pa.cost, &pb.cost, &format!("{ctx} provider[{i}] cost"));
        }
        assert_eq!(a.connections.len(), b.connections.len(), "{ctx} connections.len");
        for (i, (ca, cb)) in a.connections.iter().zip(&b.connections).enumerate() {
            assert_eq!((&ca.connection_id, &ca.name, &ca.platform, &ca.billing_mode, ca.requests, ca.priced_requests, ca.known_tokens),
                       (&cb.connection_id, &cb.name, &cb.platform, &cb.billing_mode, cb.requests, cb.priced_requests, cb.known_tokens),
                       "{ctx} conn[{i}]");
            assert!((ca.price_multiplier - cb.price_multiplier).abs() < 1e-9);
            assert!((ca.cost - cb.cost).abs() < 1e-9, "{ctx} conn[{i}] cost");
            assert!((ca.credits - cb.credits).abs() < 1e-9, "{ctx} conn[{i}] credits");
            assert_opt_f64_eq(ca.official_cost_usd, cb.official_cost_usd, &format!("{ctx} conn[{i}] official"));
            assert_eq!((ca.official_synced_ms, ca.budget_daily_usd, ca.budget_monthly_usd),
                       (cb.official_synced_ms, cb.budget_daily_usd, cb.budget_monthly_usd));
        }
        assert_eq!(a.sessions.len(), b.sessions.len(), "{ctx} sessions.len");
        for (i, (sa, sb)) in a.sessions.iter().zip(&b.sessions).enumerate() {
            assert_eq!((&sa.platform, &sa.session_id, &sa.title, sa.tokens, sa.unknown_requests, &sa.cwd),
                       (&sb.platform, &sb.session_id, &sb.title, sb.tokens, sb.unknown_requests, &sb.cwd),
                       "{ctx} session[{i}]");
        }
    }

    fn assert_call_page_eq(a: &CallPage, b: &CallPage, ctx: &str) {
        assert_eq!((a.total_count, a.unpriced_count, a.page, a.page_size, a.page_count, &a.models),
                   (b.total_count, b.unpriced_count, b.page, b.page_size, b.page_count, &b.models), "{ctx} page meta");
        assert_eq!(a.rows.len(), b.rows.len(), "{ctx} rows.len");
        for (i, (ra, rb)) in a.rows.iter().zip(&b.rows).enumerate() {
            assert_eq!(
                (ra.id, &ra.call_id, &ra.source, ra.ts, &ra.platform, &ra.model, &ra.upstream_model, &ra.served_model, &ra.session_id),
                (rb.id, &rb.call_id, &rb.source, rb.ts, &rb.platform, &rb.model, &rb.upstream_model, &rb.served_model, &rb.session_id),
                "{ctx} row[{i}] id"
            );
            assert_eq!(
                (ra.fresh_input, ra.cache_read, ra.cache_write, ra.cache_write_1h, ra.reasoning, ra.tool, ra.output, ra.total),
                (rb.fresh_input, rb.cache_read, rb.cache_write, rb.cache_write_1h, rb.reasoning, rb.tool, rb.output, rb.total),
                "{ctx} row[{i}] tokens"
            );
            assert_opt_f64_eq(ra.cost, rb.cost, &format!("{ctx} row[{i}] cost"));
            assert_eq!(
                (&ra.billing_mode, &ra.unpriced_reason, &ra.effort, ra.duration_ms, ra.first_token_ms, ra.status_code, ra.failed, ra.cancelled, ra.unknown, &ra.attribution),
                (&rb.billing_mode, &rb.unpriced_reason, &rb.effort, rb.duration_ms, rb.first_token_ms, rb.status_code, rb.failed, rb.cancelled, rb.unknown, &rb.attribution),
                "{ctx} row[{i}] meta"
            );
        }
    }

    fn assert_activity_eq(a: &Activity, b: &Activity, ctx: &str) {
        assert_eq!((&a.first_date, &a.last_date, a.today_active_minutes, a.week_active_days, a.month_active_days),
                   (&b.first_date, &b.last_date, b.today_active_minutes, b.week_active_days, b.month_active_days),
                   "{ctx} activity meta");
        assert_eq!(a.days.len(), b.days.len(), "{ctx} activity days.len");
        for (i, (da, db)) in a.days.iter().zip(&b.days).enumerate() {
            assert_eq!((&da.date, da.tokens, da.requests, da.unpriced_requests),
                       (&db.date, db.tokens, db.requests, db.unpriced_requests), "{ctx} day[{i}]");
            assert!((da.cost - db.cost).abs() < 1e-9, "{ctx} day[{i}] cost: {} vs {}", da.cost, db.cost);
        }
    }

    #[test]
    fn golden_equivalence_between_hybrid_rollup_and_legacy_queries() {
        let day0 = local_ms(NaiveDate::from_ymd_opt(2026, 11, 7).unwrap()); // 周六（谷时）
        let day2 = local_ms(NaiveDate::from_ymd_opt(2026, 11, 9).unwrap()); // 周一（峰时）
        let hour = 3_600_000;
        let conn_path = std::env::temp_dir().join(format!("jolu-golden-stats-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&conn_path);
        let mut conn = crate::db::open(&conn_path).unwrap();

        conn.execute(
            "INSERT INTO connections(id,platform,kind,name,status,created_ms,billing_mode,price_multiplier,budget_daily_usd)
             VALUES('c-api','claude','api','半价API','connected',1,'api',0.5,10.0),
                   ('c-sub','claude','auth','订阅号','connected',1,'auto',1.0,NULL),
                   ('c-free','codex','api','免费通道','connected',1,'free',1.0,NULL)",
            [],
        ).unwrap();
        // 自定义长上下文阈值：同一小时内 40_000 与 60_000 跨越自定义阈值 50_000，测试 straddle 回退
        crate::pricing::store::upsert_override(
            &conn,
            crate::pricing::store::PricingOverride {
                scope: "*".into(),
                model_id: "claude-sonnet-4-5".into(),
                display_name: "Sonnet 4.5".into(),
                input: 3.0,
                output: 15.0,
                cache_read: 0.3,
                cache_write: Some(3.75),
                cache_write_1h: Some(6.0),
                long_ctx_threshold: Some(50_000),
                long_ctx_input: Some(6.0),
                long_ctx_output: Some(22.5),
                long_ctx_cache_read: Some(0.6),
                long_ctx_cache_write: Some(7.5),
                disabled: false,
                updated_ms: 0,
            },
        ).unwrap();

        // 上期数据（非整小时偏移）与跨天/半小时边界样本
        insert_records(&mut conn, &[
            // 上一周期：精确落在 [day0 + 1800_000, day2 + 900_000) 的平移窗内
            rec("claude", "prev-1", day0 - 86_400_000 + 2_000_000, "claude-sonnet-4-5", [Some(100), Some(20), Some(10), Some(0), Some(130)], Some("s-prev")),
            // 非整点首尾小时 + 中间整小时
            rec("claude", "edge-l", day0 + 1_900_000, "claude-sonnet-4-5", [Some(40_000), Some(100), Some(0), Some(0), Some(40_100)], Some("s-main")),
            rec("claude", "mid-short", day0 + 3 * hour + 100, "claude-sonnet-4-5", [Some(40_000), Some(100), Some(10_000), Some(1_000), Some(51_100)], Some("s-main")),
            rec("claude", "mid-long", day0 + 3 * hour + 200, "claude-sonnet-4-5", [Some(60_000), Some(100), Some(10_000), Some(1_000), Some(71_100)], Some("s-main")),
            rec("claude", "mid-free", day0 + 4 * hour + 10, "claude-sonnet-4-5", [Some(500), Some(50), Some(0), Some(0), Some(550)], Some("s-free")),
            rec("claude", "mid-sub", day0 + 5 * hour + 10, "claude-sonnet-4-5", [Some(1_000), Some(100), Some(0), Some(0), Some(1_100)], Some("s-sub")),
            rec("codex", "mid-codex", day0 + 6 * hour + 10, "gpt-5", [Some(1_000), Some(50), Some(800), Some(0), Some(1_050)], Some("s-codex")),
            rec("zcode", "mid-ds-off", day0 + 7 * hour + 10, "deepseek-v4-flash", [Some(10_000), Some(1_000), Some(0), Some(0), Some(11_000)], Some("s-z")),
            rec("zcode", "edge-r-on", day2 + 7 * hour + 100_000, "deepseek-v4-flash", [Some(10_000), Some(1_000), Some(0), Some(0), Some(11_000)], Some("s-z")),
            // 未知与退化行与未收录模型
            rec("claude", "unk-partial", day0 + 8 * hour, "claude-sonnet-4-5", [Some(100), None, None, None, None], Some("s-unk")),
            rec("claude", "unk-none", day0 + 9 * hour, "claude-sonnet-4-5", [None; 5], Some("s-unk")),
            rec("claude", "no-price", day0 + 10 * hour, "unlisted-model-x", [Some(10), Some(5), Some(0), Some(0), Some(15)], Some("s-unk")),
            rec("claude", "syn-degen", day0 + 11 * hour, "<synthetic>", [Some(0), Some(0), Some(0), Some(0), Some(0)], None),
        ]).unwrap();
        // 原生记录：Gemini reasoning/tool + >200k 长上下文、ZCode 积分与 cancelled/unknown
        crate::source_store::write(&conn, &[
            crate::source_store::Record {
                request: rec("gemini", "gem-long", day0 + 12 * hour, "gemini-2.5-pro", [Some(210_000), Some(500), Some(10_000), None, Some(220_500)], Some("s-gem")),
                input_semantics: "excludes_cache",
                credits: None, original_credits: None, billable: None, context_ratio: None,
                reasoning: Some(200), tool: Some(300), duration_ms: Some(1200), first_token_ms: Some(400), cache_write_1h: None,
            },
            // B1：OpenCode 的 output 已含思考，聚合与逐行计价都不能再叠加 reasoning
            crate::source_store::Record {
                request: rec("opencode", "oc-gem-think", day0 + 12 * hour + 10, "gemini-2.5-pro", [Some(1_000), Some(700), Some(0), None, Some(1_700)], Some("s-oc")),
                input_semantics: "excludes_cache",
                credits: None, original_credits: None, billable: None, context_ratio: None,
                reasoning: Some(500), tool: None, duration_ms: None, first_token_ms: None, cache_write_1h: None,
            },
            crate::source_store::Record {
                request: rec("workbuddy", "wb-sub-cr", day0 + 13 * hour, "glm-5.3", [None; 5], Some("s-wb")),
                input_semantics: "unknown",
                credits: Some(1.75), original_credits: Some(2.0), billable: Some(true), context_ratio: None,
                reasoning: None, tool: None, duration_ms: None, first_token_ms: None, cache_write_1h: None,
            },
        ]).unwrap();

        conn.execute("UPDATE requests SET connection_id='c-api', duration_ms=500, status_code=200, cache_write_1h_tokens=400 WHERE dedup_key IN ('mid-short','mid-long')", []).unwrap();
        conn.execute("UPDATE requests SET connection_id='c-sub' WHERE dedup_key IN ('mid-sub','wb-sub-cr')", []).unwrap();
        conn.execute("UPDATE requests SET connection_id='c-free' WHERE dedup_key = 'mid-free'", []).unwrap();
        conn.execute("UPDATE requests SET connection_id='c-deleted' WHERE dedup_key = 'mid-codex'", []).unwrap();
        conn.execute("UPDATE requests SET native_outcome='cancelled', status_code=500 WHERE dedup_key = 'unk-none'", []).unwrap();
        crate::pricing::budget::record_official_cost(&conn, "c-api", 12.34, "test", day0 + 3 * hour).unwrap();

        let non_aligned = filter(day0 + 1_800_000, day2 + 7 * hour + 900_000);
        let cases = vec![
            ("all", non_aligned.clone()),
            ("api_scope", StatsFilter { billing_scope: Some("api".into()), ..non_aligned.clone() }),
            ("sub_scope", StatsFilter { billing_scope: Some("subscription".into()), ..non_aligned.clone() }),
            ("unattributed", StatsFilter { connections: vec![UNATTRIBUTED.into()], ..non_aligned.clone() }),
            ("multi_conn_platform", StatsFilter { platform: Some("claude".into()), connections: vec!["c-api".into(), UNATTRIBUTED.into()], ..non_aligned.clone() }),
            ("short_sub_hour", filter(day0 + 3 * hour + 50, day0 + 3 * hour + 250)),
        ];
        for (name, flt) in &cases {
            let new_ov = overview(&conn, flt).unwrap();
            let old_ov = overview_legacy(&conn, flt).unwrap();
            assert_overview_eq(&new_ov, &old_ov, name);

            for page_no in [1u32, 2u32] {
                let new_pg = calls(&conn, flt, page_no).unwrap();
                let old_pg = calls_legacy(&conn, flt, page_no).unwrap();
                assert_call_page_eq(&new_pg, &old_pg, &format!("{name}-p{page_no}"));
            }
        }
        let mut status_flt = non_aligned.clone();
        for st in ["success", "error", "cancelled", "unknown"] {
            status_flt.status = Some(st.into());
            assert_call_page_eq(&calls(&conn, &status_flt, 1).unwrap(), &calls_legacy(&conn, &status_flt, 1).unwrap(), st);
        }
        status_flt.status = None;
        status_flt.search = Some("mid-".into());
        assert_call_page_eq(&calls(&conn, &status_flt, 1).unwrap(), &calls_legacy(&conn, &status_flt, 1).unwrap(), "search");

        let act_now = day2 + 8 * hour;
        assert_activity_eq(&activity(&conn, None, vec![], act_now).unwrap(), &activity_legacy(&conn, None, vec![], act_now).unwrap(), "activity-all");
        assert_activity_eq(&activity(&conn, Some("claude".into()), vec!["c-api".into()], act_now).unwrap(), &activity_legacy(&conn, Some("claude".into()), vec!["c-api".into()], act_now).unwrap(), "activity-filtered");

        // 清理后再验证与 legacy 一致
        crate::db::cleanup_history(&mut conn, day0 + 5 * hour).unwrap();
        assert_overview_eq(&overview(&conn, &non_aligned).unwrap(), &overview_legacy(&conn, &non_aligned).unwrap(), "after-cleanup");
        assert_call_page_eq(&calls(&conn, &non_aligned, 1).unwrap(), &calls_legacy(&conn, &non_aligned, 1).unwrap(), "calls-after-cleanup");

        drop(conn);
        let _ = std::fs::remove_file(conn_path);
    }
