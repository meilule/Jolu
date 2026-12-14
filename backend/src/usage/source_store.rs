//! 原生来源的完整记录写入。积分和上下文占用不进入 Token 总量。
use crate::db::RequestRecord;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone)]
pub struct Record {
    pub request: RequestRecord,
    pub input_semantics: &'static str,
    pub credits: Option<f64>,
    pub original_credits: Option<f64>,
    pub billable: Option<bool>,
    pub context_ratio: Option<f64>,
    pub reasoning: Option<i64>,
    /// 工具调用提示 Token（Gemini `tokens.tool`）。来源没有该字段时为 None。
    pub tool: Option<i64>,
    /// 源端记录的请求总耗时（毫秒，如 ZCode `completed_at - started_at`、OpenCode `time.completed - time.created`）；未知为 None。
    pub duration_ms: Option<i64>,
    /// 源端记录的首字延迟（毫秒，如 Antigravity `first_token_at - created_at`）；未知为 None。
    pub first_token_ms: Option<i64>,
    /// 1h TTL 缓存写入 Token（如 Anthropic `cache_creation.ephemeral_1h_input_tokens`、Pi `cacheWrite1h`）；未知或为 0 时为 None。
    pub cache_write_1h: Option<i64>,
}

/// 清理历史后的采集下限：早于它的记录不再重新入库。
pub(crate) fn cutoff(conn: &Connection) -> rusqlite::Result<i64> {
    conn.prepare_cached("SELECT cutoff_ms FROM collection_policy WHERE singleton=1")?
        .query_row([], |r| r.get(0))
}

pub fn write(conn: &Connection, records: &[Record]) -> rusqlite::Result<usize> {
    let mut changed = 0;
    let cutoff = cutoff(conn)?;
    for item in records {
        let r = &item.request;
        if r.ts < cutoff {
            continue;
        }
        let old: Option<(i64, Option<i64>, Option<i64>)> = conn.prepare_cached(
            "SELECT id, CASE WHEN total_known=1 THEN total_tokens END,
             CASE WHEN input_known=1 AND output_known=1 THEN
               CASE input_semantics WHEN 'includes_cache' THEN CASE WHEN cache_read_known=1 THEN max(input_tokens-cache_read_tokens-CASE WHEN cache_write_known=1 THEN cache_write_tokens ELSE 0 END,0)+output_tokens END
                 WHEN 'excludes_cache' THEN input_tokens+output_tokens END END
             FROM requests WHERE source=?1 AND dedup_key=?2",
        )?.query_row(
            params![r.source, r.dedup_key], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
        ).optional()?;
        let incoming = [
            r.input_tokens,
            r.output_tokens,
            r.cache_read_tokens,
            r.cache_write_tokens,
            r.total_tokens,
        ];
        let incoming_cw1h = item.cache_write_1h.filter(|v| *v > 0).unwrap_or(0);
        let count = conn.prepare_cached("INSERT INTO requests(platform,source,dedup_key,session_id,ts,model,
            input_tokens,output_tokens,cache_read_tokens,cache_write_tokens,cache_write_1h_tokens,total_tokens,
            input_known,output_known,cache_read_known,cache_write_known,total_known,effort,input_semantics,duration_ms,first_token_ms)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)
            ON CONFLICT(source,dedup_key) DO UPDATE SET
            session_id=excluded.session_id,ts=excluded.ts,model=excluded.model,
            input_tokens=excluded.input_tokens,output_tokens=excluded.output_tokens,
            cache_read_tokens=excluded.cache_read_tokens,cache_write_tokens=excluded.cache_write_tokens,
            cache_write_1h_tokens=MAX(requests.cache_write_1h_tokens,excluded.cache_write_1h_tokens),
            total_tokens=excluded.total_tokens,input_known=excluded.input_known,output_known=excluded.output_known,
            cache_read_known=excluded.cache_read_known,cache_write_known=excluded.cache_write_known,
            total_known=excluded.total_known,effort=excluded.effort,input_semantics=excluded.input_semantics,
            duration_ms=COALESCE(requests.duration_ms,excluded.duration_ms),
            first_token_ms=COALESCE(requests.first_token_ms,excluded.first_token_ms)
            WHERE (session_id,ts,model,input_tokens,output_tokens,cache_read_tokens,cache_write_tokens,cache_write_1h_tokens,total_tokens,
              input_known,output_known,cache_read_known,cache_write_known,total_known,effort,input_semantics,duration_ms,first_token_ms)
            IS NOT (excluded.session_id,excluded.ts,excluded.model,excluded.input_tokens,excluded.output_tokens,
              excluded.cache_read_tokens,excluded.cache_write_tokens,MAX(requests.cache_write_1h_tokens,excluded.cache_write_1h_tokens),excluded.total_tokens,excluded.input_known,
              excluded.output_known,excluded.cache_read_known,excluded.cache_write_known,excluded.total_known,
              excluded.effort,excluded.input_semantics,COALESCE(requests.duration_ms,excluded.duration_ms),COALESCE(requests.first_token_ms,excluded.first_token_ms))")?.execute(params![r.platform,r.source,r.dedup_key,r.session_id,r.ts,r.model,
              incoming[0].unwrap_or(0),incoming[1].unwrap_or(0),incoming[2].unwrap_or(0),incoming[3].unwrap_or(0),incoming_cw1h,incoming[4].unwrap_or(0),
              incoming[0].is_some(),incoming[1].is_some(),incoming[2].is_some(),incoming[3].is_some(),incoming[4].is_some(),r.effort,item.input_semantics,item.duration_ms.filter(|d|*d>0),item.first_token_ms.filter(|d|*d>0)])?;
        let id = match old {
            Some((id, _, _)) => id,
            None => conn.last_insert_rowid(),
        };
        let metric_count = conn.prepare_cached("INSERT INTO request_metrics(request_id,credits,original_credits,billable,context_ratio,reasoning,tool)
            VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(request_id) DO UPDATE SET credits=excluded.credits,
            original_credits=excluded.original_credits,billable=excluded.billable,context_ratio=excluded.context_ratio,reasoning=excluded.reasoning,tool=excluded.tool
            WHERE (credits,original_credits,billable,context_ratio,reasoning,tool) IS NOT
              (excluded.credits,excluded.original_credits,excluded.billable,excluded.context_ratio,excluded.reasoning,excluded.tool)",
        )?.execute(
            params![id,item.credits,item.original_credits,item.billable,item.context_ratio,item.reasoning,item.tool])?;
        if count > 0 || metric_count > 0 {
            changed += 1;
        }
        let fresh = match item.input_semantics {
            "includes_cache" => r
                .input_tokens
                .zip(r.cache_read_tokens)
                .zip(r.output_tokens)
                .map(|((i, cr), o)| i.saturating_sub(cr).saturating_sub(r.cache_write_tokens.unwrap_or(0)).max(0) + o),
            "excludes_cache" => r.input_tokens.zip(r.output_tokens).map(|(i, o)| i + o),
            _ => None,
        };
        let delta = r.total_tokens.unwrap_or(0) - old.and_then(|o| o.1).unwrap_or(0);
        let delta_fresh = fresh.unwrap_or(0) - old.and_then(|o| o.2).unwrap_or(0);
        if delta != 0 || delta_fresh != 0 {
            conn.prepare_cached("INSERT INTO usage_events(request_id,platform,session_id,ts,delta_total,delta_fresh) VALUES(?1,?2,?3,?4,?5,?6)")?
                .execute(params![id,r.platform,r.session_id,r.ts,delta,delta_fresh])?;
        }
        if !r.source.starts_with("gateway-") {
            crate::db::supersede_gateway_for_local(conn, &r.source, &r.dedup_key)?;
        }
    }
    Ok(changed)
}

#[derive(Serialize)]
pub struct Metrics {
    pub credits: Option<f64>,
    pub credit_requests: i64,
    pub context_ratio: Option<f64>,
    pub context_at_ms: Option<i64>,
    /// 区间内思考 / 推理 Token 合计；来源不提供时为 None。
    pub reasoning: Option<i64>,
    /// 区间内工具调用提示 Token 合计（Gemini tokens.tool）；来源不提供时为 None。
    pub tool: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ContextSnapshot {
    pub platform: String,
    pub source: String,
    pub session_id: String,
    pub model: Option<String>,
    pub ratio: f64,
    pub ts: i64,
}

pub fn context(conn: &Connection, value: &ContextSnapshot) -> rusqlite::Result<usize> {
    if !value.ratio.is_finite() || !(0.0..=1.0).contains(&value.ratio) || value.ts <= 0 {
        return Ok(0);
    }
    if value.ts < cutoff(conn)? {
        return Ok(0);
    }
    conn.prepare_cached("INSERT INTO native_context(platform,source,session_id,model,ratio,ts) VALUES(?1,?2,?3,?4,?5,?6)
        ON CONFLICT(source,session_id) DO UPDATE SET model=excluded.model,ratio=excluded.ratio,ts=excluded.ts
        WHERE excluded.ts>=native_context.ts AND (model,ratio,ts) IS NOT (excluded.model,excluded.ratio,excluded.ts)")?
        .execute(params![value.platform,value.source,value.session_id,value.model,value.ratio,value.ts])
}

pub fn contexts(
    conn: &Connection,
    platform: Option<&str>,
    start_ms: Option<i64>,
    end_ms: Option<i64>,
) -> rusqlite::Result<Vec<ContextSnapshot>> {
    // 日期区间左闭右开，不传表示全部
    let mut q=conn.prepare("SELECT platform,source,session_id,model,ratio,ts FROM native_context
        WHERE (?1 IS NULL OR platform=?1) AND (?2 IS NULL OR ts>=?2) AND (?3 IS NULL OR ts<?3)")?;
    let result = q
        .query_map(params![platform, start_ms, end_ms], |r| {
            Ok(ContextSnapshot {
                platform: r.get(0)?,
                source: r.get(1)?,
                session_id: r.get(2)?,
                model: r.get(3)?,
                ratio: r.get(4)?,
                ts: r.get(5)?,
            })
        })?
        .collect();
    result
}

pub fn metrics(
    conn: &Connection,
    platform: &str,
    start: i64,
    end: i64,
    model: Option<&str>,
) -> rusqlite::Result<Metrics> {
    let (credits,credit_requests,reasoning,tool) = conn.query_row("SELECT SUM(m.credits),COUNT(m.credits),SUM(m.reasoning),SUM(m.tool) FROM request_metrics m
        JOIN requests r ON r.id=m.request_id WHERE r.platform=?1 AND r.ts>=?2 AND r.ts<?3 AND (?4 IS NULL OR r.model=?4)",
        params![platform,start,end,model], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    let context: Option<(f64,i64)> = conn.query_row("SELECT ratio,ts FROM (
        SELECT m.context_ratio AS ratio,r.ts AS ts FROM request_metrics m
        JOIN requests r ON r.id=m.request_id WHERE r.platform=?1 AND r.ts>=?2 AND r.ts<?3 AND m.context_ratio IS NOT NULL
        AND (?4 IS NULL OR r.model=?4)
        UNION ALL SELECT ratio,ts FROM native_context WHERE platform=?1 AND ts>=?2 AND ts<?3 AND (?4 IS NULL OR model=?4)
        ) ORDER BY ts DESC LIMIT 1",
        params![platform,start,end,model], |r| Ok((r.get(0)?,r.get(1)?))).optional()?;
    Ok(Metrics {
        credits,
        credit_requests,
        context_ratio: context.map(|c| c.0),
        context_at_ms: context.map(|c| c.1),
        reasoning,
        tool,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(source: &str) -> Record {
        Record {
            request: RequestRecord {
                platform: "workbuddy".into(),
                source: source.into(),
                dedup_key: "r".into(),
                session_id: Some("s".into()),
                ts: 1000,
                model: None,
                input_tokens: Some(1000),
                output_tokens: Some(20),
                cache_read_tokens: Some(800),
                cache_write_tokens: None,
                total_tokens: Some(1020),
                effort: None,
            },
            input_semantics: "includes_cache",
            credits: Some(0.65),
            original_credits: None,
            billable: None,
            context_ratio: None,
            reasoning: None,
            tool: None,
            duration_ms: None,
            first_token_ms: None,
            cache_write_1h: None,
        }
    }
    #[test]
    fn snapshots_are_idempotent_and_credits_are_separate() {
        let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        let mut record = sample("native:workbuddy:main");
        assert_eq!(write(&conn, &[record.clone()]).unwrap(), 1);
        assert_eq!(write(&conn, &[record.clone()]).unwrap(), 0);
        record.request.total_tokens = Some(1010);
        write(&conn, &[record]).unwrap();
        assert_eq!(
            conn.query_row("SELECT SUM(delta_total) FROM usage_events", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1010
        );
        assert_eq!(
            metrics(&conn, "workbuddy", 0, 2000, None).unwrap().credits,
            Some(0.65)
        );
        write(&conn, &[sample("native:workbuddy:ai")]).unwrap();
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM requests", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
    }
    #[test]
    fn missing_cache_creation_survives_trend_and_backup_without_becoming_zero() {
        let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        write(&conn, &[sample("native:workbuddy:main")]).unwrap();
        let breakdown =
            crate::db::usage_breakdown_at(&conn, "workbuddy", "total", None, None, 2000).unwrap();
        assert_eq!(breakdown.cache_write, None);
        assert_eq!(breakdown.cache_hit_rate, Some(0.8));
        let trend = crate::db::trend_at(&conn, "workbuddy", "total", None, None, 2000).unwrap();
        assert_eq!(trend.points[0].cache_write, None);
        assert_eq!(trend.points[0].tokens, Some(1020));
        let json = crate::db::export_backup(&conn, None, None, None).unwrap();
        let mut target = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        assert_eq!(
            crate::db::import_backup(&mut target, &json)
                .unwrap()
                .requests_changed,
            1
        );
        assert_eq!(
            crate::db::import_backup(&mut target, &json)
                .unwrap()
                .requests_changed,
            0
        );
        assert_eq!(
            crate::db::usage_breakdown_at(&target, "workbuddy", "total", None, None, 2000)
                .unwrap()
                .cache_write,
            None
        );
        assert_eq!(
            metrics(&target, "workbuddy", 0, 2000, None)
                .unwrap()
                .credits,
            Some(0.65)
        );
    }

    #[test]
    fn includes_cache_delta_fresh_subtracts_both_cache_read_and_write() {
        let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        let mut record = sample("native:workbuddy:main");
        record.request.input_tokens = Some(1_000);
        record.request.output_tokens = Some(50);
        record.request.cache_read_tokens = Some(600);
        record.request.cache_write_tokens = Some(200);
        record.request.total_tokens = Some(1_050);
        write(&conn, &[record]).unwrap();
        let delta_fresh: i64 = conn
            .query_row("SELECT delta_fresh FROM usage_events ORDER BY id DESC LIMIT 1", [], |r| r.get(0))
            .unwrap();
        // fresh_input = 1000 - 600 - 200 = 200; + output 50 = 250
        assert_eq!(delta_fresh, 250);
    }

    #[test]
    fn cache_write_1h_persists_and_updates_monotonically_with_rollup() {
        let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        let mut record = sample("native:pi:agent");
        record.request.platform = "pi".into();
        record.input_semantics = "excludes_cache";
        record.request.cache_write_tokens = Some(500);
        record.cache_write_1h = Some(120);
        assert_eq!(write(&conn, &[record.clone()]).unwrap(), 1);
        assert_eq!(write(&conn, &[record.clone()]).unwrap(), 0, "重复写入幂等");

        let read_cw1h = || -> (i64, i64, i64) {
            let cw1h: i64 = conn
                .query_row("SELECT cache_write_1h_tokens FROM requests WHERE dedup_key = 'r'", [], |r| r.get(0))
                .unwrap();
            let (r5m, r1h): (i64, i64) = conn
                .query_row(
                    "SELECT p_cache_write_5m_sum, p_cache_write_1h_sum FROM usage_utc_hourly_rollup WHERE platform = 'pi'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            (cw1h, r5m, r1h)
        };
        assert_eq!(read_cw1h(), (120, 380, 120));

        // 更大值触发更新并同步 rollup 触发器
        record.cache_write_1h = Some(300);
        assert_eq!(write(&conn, &[record.clone()]).unwrap(), 1);
        assert_eq!(read_cw1h(), (300, 200, 300));

        // 缺省或更小值不回退已有 1h 写入量且保持幂等
        record.cache_write_1h = None;
        assert_eq!(write(&conn, &[record.clone()]).unwrap(), 0);
        record.cache_write_1h = Some(100);
        assert_eq!(write(&conn, &[record]).unwrap(), 0);
        assert_eq!(read_cw1h(), (300, 200, 300));
    }
}
