//! 连接适配器：按连接类型选择数据路径。
//!
//! - `direct`：`kind=api` 连接按 `connections.protocol` 同协议直通（第 3 步实现）
//! - `codex`：Codex 官方订阅（第 5 步实现）
//! - `claude`：Claude 官方订阅，真实二进制 + MCP 工具桥（第 7 步实现）

pub mod claude;
mod claude_bridge;
pub(crate) use claude_bridge::mcp as claude_mcp;
pub(crate) use claude_bridge::assemble as assemble_anthropic_events;
pub mod codex;
mod codex_stream;
pub mod croli;
pub mod direct;
pub mod gemini;
pub mod grok;
pub mod mimo;
pub mod codearts;
pub mod antigravity;
pub mod codearts_body;
pub mod minimax;
mod gemini_chat;
pub mod gemini_subscription;
pub mod workbuddy;
mod workbuddy_request;
mod workbuddy_retry;
pub mod zcode;
pub mod zcode_start;
pub mod qoder;
mod qoder_chat;
mod qoder_cosy;
pub(crate) mod registry;
mod text_calls;
pub mod trae;
pub(crate) mod trae_models;
mod trae_chat;
mod trae_stream;

use std::sync::Arc;

use crate::gateway::route::PoolEntry;
use crate::proxy::ProxyDeps;

/// 上游信号落状态（执行文档 §9.3），所有适配器共用：
/// - 429 → 内存冷却（Retry-After 优先，默认 60s，上限 1 小时）
/// - 401/403 → `status='invalid'`（不自动恢复，界面标红）
/// - 402 → `status='exhausted'`（次日零点恢复）
/// 状态码本身仍原样回传，调用方的退避/重授权逻辑依赖真实状态码。
pub(crate) fn record_upstream_signal(deps: &Arc<ProxyDeps>, entry: &PoolEntry, upstream: &reqwest::Response) {
    // 限流头的最近一次观测（4.3）：官方额度接口缺失时作降级来源，200 与 429 都可能带
    crate::gateway::ratelimit::observe(&entry.connection_id, upstream.headers(), chrono::Utc::now().timestamp_millis());
    let status = upstream.status().as_u16();
    if status == 429 {
        let retry_after = upstream
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<i64>().ok())
            .unwrap_or(60)
            .clamp(1, 3600);
        if let Some(table) = deps.cooldowns.as_ref() {
            if let Ok(mut cooldowns) = table.lock() {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                // 按账号冷却：同一把 Key 的多个端点一起退避，不互相「接力」撞限额
                cooldowns.cool(&entry.cred_key(), now + retry_after * 1000);
            }
        }
        return;
    }
    // ZCode Start Plan 的额度按模型分桶（每个 -Trial 模型一桶）：一个模型用完不代表账号用完，
    // 不能把整条连接（连同它的 Coding Plan 通道）标成用尽——按模型休息由 zcode_start 管（P2-8）
    if entry.base_url.as_deref() == Some(super::adapter::zcode_start::START_BASE) {
        return;
    }
    let next_status = match status {
        401 | 403 => Some("invalid"),
        402 => Some("exhausted"),
        _ => None,
    };
    if let Some(next) = next_status {
        let connection_id = entry.connection_id.clone();
        // 402 记下当天日期：额度多按天重置，次日零点起自动恢复（route::recover_exhausted）
        let day = (next == "exhausted").then(|| chrono::Local::now().format("%Y-%m-%d").to_string());
        crate::gateway::route_log::submit_db_op(&deps.db, move |conn| {
            let changed = conn
                .execute(
                    "UPDATE connections SET status = ?2, exhausted_day = ?3 WHERE id = ?1 AND status != 'paused'",
                    rusqlite::params![connection_id, next, day],
                )
                ?;
            if changed > 0 {
                return Ok(Some(Box::new(crate::gateway::runtime_state::invalidate_global)));
            }
            Ok(None)
        });
    }
}

/// 网关请求计时回填（执行文档 §9）：从响应头快照提取上游去重键，按连接归账写 `requests`。
/// 与观测模式共用 `apply_proxy_timing`，区别是连接 id 已知（不必靠凭证指纹匹配）。
/// 记录尚未入库时（CLI 还没写日志）转进待关联队列，由采集扫描后的 `flush_pending` 补写。
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn settle_gateway_timing(
    deps: &Arc<ProxyDeps>,
    connection_id: &str,
    platform: &str,
    head: &[u8],
    first_token_ms: i64,
    duration_ms: i64,
    status_code: i64,
) {
    settle_gateway_timing_with_model(deps, connection_id, platform, None, head, Some(first_token_ms), duration_ms, status_code);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn settle_gateway_timing_with_model(
    deps: &Arc<ProxyDeps>,
    connection_id: &str,
    platform: &str,
    upstream_model: Option<&str>,
    head: &[u8],
    first_token_ms: Option<i64>,
    duration_ms: i64,
    status_code: i64,
) {
    let Some(dedup_key) = crate::proxy::extract_dedup_key(crate::proxy_config::ProxyPlatform::from_platform(platform), head) else {
        return;
    };
    let served_model = crate::proxy::extract_served_model(head);
    let upstream = upstream_model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let connection_id = connection_id.to_string();
    crate::gateway::route_log::submit_db_op(&deps.db, move |conn| {
        let applied = crate::db::apply_proxy_timing_with_models(
            conn,
            &dedup_key,
            first_token_ms,
            duration_ms,
            status_code,
            Some(&connection_id),
            upstream.as_deref(),
            served_model.as_deref(),
        )
        ?;
        if applied == 0 {
            return Ok(Some(Box::new(move || crate::proxy::queue_pending_timing_with_models(
                &dedup_key,
                first_token_ms.unwrap_or(-1),
                duration_ms,
                status_code,
                Some(&connection_id),
                upstream.as_deref(),
                served_model.as_deref(),
            ))));
        }
        Ok(None)
    });
}

/// 订阅适配器的归账：没有 HTTP 响应头可提取去重键，由适配器直接给出唯一键。
/// `requests` 行可能尚未由采集器建立（claude 的会话日志写得晚），此时入待关联队列。
pub(crate) fn settle_subscription_timing(
    deps: &Arc<ProxyDeps>,
    connection_id: &str,
    dedup_key: &str,
    first_token_ms: i64,
    duration_ms: i64,
    status_code: i64,
) {
    let connection_id = connection_id.to_string();
    let dedup_key = dedup_key.to_string();
    crate::gateway::route_log::submit_db_op(&deps.db, move |conn| {
        let applied = crate::db::apply_proxy_timing(
            conn,
            &dedup_key,
            first_token_ms,
            duration_ms,
            status_code,
            Some(&connection_id),
        )
        ?;
        if applied == 0 {
            return Ok(Some(Box::new(move || crate::proxy::queue_pending_timing(
                &dedup_key,
                first_token_ms,
                duration_ms,
                status_code,
                Some(&connection_id),
            ))));
        }
        Ok(None)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insert_request(conn: &rusqlite::Connection, dedup: &str) {
        conn.execute(
            "INSERT INTO requests(platform, source, dedup_key, ts, model, total_tokens)
             VALUES('claude','local-session',?1,1,'claude-sonnet-5',100)",
            [dedup],
        )
        .unwrap();
    }

    fn connection_id_of(conn: &rusqlite::Connection, dedup: &str) -> Option<String> {
        conn.query_row(
            "SELECT connection_id FROM requests WHERE source='local-session' AND dedup_key=?1",
            [dedup],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// 归账主路径：网关请求的计时回填到对应 requests 行，并带上连接 id。
    #[test]
    fn settle_writes_timing_and_connection_id_into_requests() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        insert_request(&conn, "msg_gateway_1");
        drop(conn);

        // 上游响应头快照里带 Anthropic 的 message.id
        let head = br#"{"type":"message_start","message":{"id":"msg_gateway_1"}}"#;
        settle_gateway_timing(&deps, "c-kimi", "custom", head, 120, 3400, 200);
        crate::gateway::route_log::flush();

        let conn = deps.db.lock().unwrap();
        let (first, duration, status, cid): (Option<i64>, Option<i64>, Option<i64>, Option<String>) = conn
            .query_row(
                "SELECT first_token_ms, duration_ms, status_code, connection_id FROM requests
                 WHERE source='local-session' AND dedup_key='msg_gateway_1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(first, Some(120), "首字时间要回填");
        assert_eq!(duration, Some(3400), "总时长要回填");
        assert_eq!(status, Some(200));
        assert_eq!(cid.as_deref(), Some("c-kimi"), "归账必须带连接 id");
    }

    /// 记录尚未入库（CLI 还没写日志）→ 进待关联队列，不丢计时。
    #[test]
    fn settle_queues_when_request_row_missing() {
        let deps = crate::proxy::test_support::bare_deps();
        let head = br#"{"type":"message_start","message":{"id":"msg_not_yet_logged"}}"#;
        settle_gateway_timing(&deps, "c-glm", "custom", head, 88, 1200, 200);
        crate::gateway::route_log::flush();
        let conn = deps.db.lock().unwrap();
        let hits: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM requests WHERE dedup_key='msg_not_yet_logged'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hits, 0, "记录不在库里时不该凭空建行");
        drop(conn);
        // 队列里有待关联项（同进程内共享 PENDING）
        assert!(
            crate::proxy::pending_len() > 0,
            "应进入待关联队列，由采集扫描后的 flush_pending 补写"
        );
    }

    /// 订阅路径：用 claude session_id 作去重键归账，首字传 0（未测到，不编造）。
    #[test]
    fn settle_subscription_records_session_key_and_zero_first_token() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        insert_request(&conn, "ses_claude_1");
        drop(conn);
        settle_subscription_timing(&deps, "c-claude", "ses_claude_1", 0, 4200, 200);
        crate::gateway::route_log::flush();
        let conn = deps.db.lock().unwrap();
        let (first, duration, cid): (Option<i64>, Option<i64>, Option<String>) = conn
            .query_row(
                "SELECT first_token_ms, duration_ms, connection_id FROM requests WHERE dedup_key='ses_claude_1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(first, Some(0), "首字未测到如实记 0，不编造数值");
        assert_eq!(duration, Some(4200));
        assert_eq!(cid.as_deref(), Some("c-claude"));
    }

    /// 没有去重键（响应头里解析不到 id）时不写任何东西，也不误归账。
    #[test]
    fn settle_ignores_responses_without_dedup_key() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        insert_request(&conn, "msg_other");
        drop(conn);
        settle_gateway_timing(&deps, "c-kimi", "custom", b"not-json-at-all", 10, 20, 200);
        crate::gateway::route_log::flush();
        let conn = deps.db.lock().unwrap();
        assert_eq!(connection_id_of(&conn, "msg_other"), None, "无去重键时不能乱归账");
    }
}
