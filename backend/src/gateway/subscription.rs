//! 订阅授权只能来自选中的连接。明文仅在后端短暂持有。
use rusqlite::Connection;
use serde_json::Value;

pub(crate) struct BoundAuth {
    pub secret: String,
    pub bundle: Value,
}

/// 只保存上游真实提供的数字；不保存 prompt、回答正文或凭据。
pub(crate) fn record_usage(deps: &std::sync::Arc<crate::proxy::ProxyDeps>, entry: &super::route::PoolEntry, response: &Value, elapsed_ms: i64) {
    record_usage_with_timing(deps, entry, response, elapsed_ms, None);
}

pub(crate) fn record_usage_with_timing(
    deps: &std::sync::Arc<crate::proxy::ProxyDeps>,
    entry: &super::route::PoolEntry,
    response: &Value,
    elapsed_ms: i64,
    first_token_ms: Option<i64>,
) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let now = chrono::Utc::now();
    let id = response.get("id").and_then(Value::as_str).map(str::to_owned)
        .unwrap_or_else(|| format!("{}-{}", now.timestamp_micros(), SEQUENCE.fetch_add(1, Ordering::Relaxed)));
    let usage = &response["usage"];
    let n = |key: &str| usage.get(key).and_then(Value::as_i64).filter(|v| *v >= 0);
    let ptr = |pointer: &str| usage.pointer(pointer).and_then(Value::as_i64).filter(|v| *v >= 0);
    let cached = if matches!(entry.platform.as_str(), "codex" | "opencode") {
        ptr("/input_tokens_details/cached_tokens")
    } else { n("cache_read_input_tokens") };
    let cache_write_1h = ptr("/cache_creation/ephemeral_1h_input_tokens");
    let cache_write = n("cache_creation_input_tokens")
        .or_else(|| n("cache_write_input_tokens"))
        .or_else(|| {
            let e5m = ptr("/cache_creation/ephemeral_5m_input_tokens");
            match (e5m, cache_write_1h) {
                (Some(a), Some(b)) => a.checked_add(b),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            }
        });
    let total = n("total_tokens").or_else(|| {
        let base = n("input_tokens")?.checked_add(n("output_tokens")?)?;
        if matches!(entry.platform.as_str(), "codex" | "opencode") { Some(base) }
        else { base.checked_add(cached.unwrap_or(0))?.checked_add(cache_write.unwrap_or(0)) }
    });
    let record = crate::db::RequestRecord {
        platform: entry.platform.clone(), source: "gateway-subscription".into(),
        dedup_key: format!("{}:{}:{id}",entry.connection_id.len(), entry.connection_id), session_id: None,
        // 归日用请求**开始**时间（now − 耗时），与原生记录（ZCode 等取开始时间）和路由概览按首次尝试归日一致；
        // 以前取结束时间，23:59 开始、00:01 结束的请求两边归到不同的日（P4 审计 D14）
        ts: now.timestamp_millis() - elapsed_ms.max(0), model: response.get("model").and_then(Value::as_str).map(str::to_owned),
        input_tokens: n("input_tokens"), output_tokens: n("output_tokens"), cache_read_tokens: cached,
        cache_write_tokens: cache_write, total_tokens: total, effort: None,
    };
    let saved = deps.db.lock().map_err(|_| ()).and_then(|mut conn| {
        // `tool_prompt_tokens`：工具调用提示 Token（目前只有 Gemini 订阅给），进 request_metrics.tool
        crate::db::insert_gateway_record_with_timing(&mut conn, &record, &entry.connection_id, elapsed_ms, first_token_ms, n("tool_prompt_tokens")).map_err(|_| ())?;
        if let Some(cw1h) = cache_write_1h.filter(|v| *v > 0) {
            crate::db::set_cache_write_1h(&conn, &record.source, &record.dedup_key, cw1h).map_err(|_| ())?;
        }
        Ok(())
    });
    if saved.is_err() { eprintln!("[网关] 订阅调用已完成，但本次用量记录保存失败"); }
}

/// 给不自己记账的订阅适配器（Grok、WorkBuddy、ZCode、Croli）套一层：响应流读完（或客户端断开）时
/// 从流里读出用量写进 `requests`。只认上游给出的数字（`budget::UsageMeter`），读不到就不记——
/// 不按字数估算，未知与零要分开。
///
/// 为什么不在各适配器里分别解析：几家回的格式各不相同（Chat 流、Responses、转回 Anthropic 后的流），
/// 计量器已经认这几种，套在响应外层一处就够。
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_usage_on_end(
    deps: std::sync::Arc<crate::proxy::ProxyDeps>,
    entry: super::route::PoolEntry,
    requested_model: String,
    upstream_model: Option<String>,
    effort: Option<String>,
    started: std::time::Instant,
    response: axum::response::Response,
) -> axum::response::Response {
    record_usage_with_source(
        deps,
        entry,
        GATEWAY_SUBSCRIPTION_SOURCE,
        None,
        requested_model,
        upstream_model,
        effort,
        started,
        response,
    )
}

/// API 直连转发的流式/非流式用量记录：当无本地采集器或本地日志未先落地时写 `gateway-api` 行，
/// 若本机日志稍后落地且带有相同 `caller_key`（`msg_...`/`resp_...`），由数据库重启安全地自动合并并替换。
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_api_usage_on_end(
    deps: std::sync::Arc<crate::proxy::ProxyDeps>,
    entry: super::route::PoolEntry,
    protocol: super::wire::CallerProtocol,
    requested_model: String,
    upstream_model: Option<String>,
    effort: Option<String>,
    started: std::time::Instant,
    response: axum::response::Response,
) -> axum::response::Response {
    record_usage_with_source(
        deps,
        entry,
        GATEWAY_API_SOURCE,
        Some(protocol),
        requested_model,
        upstream_model,
        effort,
        started,
        response,
    )
}

/// API 转发流式/非流式共享计量状态（供融合出口流使用）。
pub(crate) struct ApiUsagePending {
    pub deps: std::sync::Arc<crate::proxy::ProxyDeps>,
    pub entry: super::route::PoolEntry,
    pub protocol: Option<super::wire::CallerProtocol>,
    pub requested_model: String,
    pub upstream_model: Option<String>,
    pub effort: Option<String>,
    pub started: std::time::Instant,
}

pub(crate) fn settle_api_usage_from_meter(
    pending: ApiUsagePending,
    meter: &mut super::budget::UsageMeter,
    first_token_ms: Option<i64>,
    head: &[u8],
) {
    meter.finish();
    if !meter.has_usage() {
        return;
    }
    let (input, output) = meter.parts();
    let caller_key = extract_caller_key(pending.protocol, &pending.entry.platform, head);
    let usage = MeteredUsage {
        input_semantics: meter.input_semantics_str(),
        input,
        output,
        cache_read: meter.cache_read(),
        cache_write: meter.cache_write(),
        cache_write_1h: meter.cache_write_1h(),
        elapsed_ms: pending.started.elapsed().as_millis() as i64,
        first_token_ms,
        caller_key,
        served_model: crate::proxy::extract_served_model(head),
        effort: pending.effort,
    };
    record_metered_usage(
        &pending.deps,
        &pending.entry,
        GATEWAY_API_SOURCE,
        &pending.requested_model,
        pending.upstream_model.as_deref(),
        &usage,
    );
}

#[allow(clippy::too_many_arguments)]
fn record_usage_with_source(
    deps: std::sync::Arc<crate::proxy::ProxyDeps>,
    entry: super::route::PoolEntry,
    source: &'static str,
    protocol: Option<super::wire::CallerProtocol>,
    requested_model: String,
    upstream_model: Option<String>,
    effort: Option<String>,
    started: std::time::Instant,
    response: axum::response::Response,
) -> axum::response::Response {
    if !response.status().is_success() {
        return response;
    }
    let (parts, body) = response.into_parts();
    let stream = UsageRecorder {
        inner: body.into_data_stream(),
        meter: Default::default(),
        first_token_ms: None,
        head: Vec::new(),
        pending: Some(Pending { deps, entry, source, protocol, requested_model, upstream_model, effort, started }),
    };
    axum::response::Response::from_parts(parts, axum::body::Body::from_stream(stream))
}

struct Pending {
    deps: std::sync::Arc<crate::proxy::ProxyDeps>,
    entry: super::route::PoolEntry,
    source: &'static str,
    protocol: Option<super::wire::CallerProtocol>,
    requested_model: String,
    upstream_model: Option<String>,
    effort: Option<String>,
    started: std::time::Instant,
}

/// 一次调用从响应流里读到的用量与原协议输入口径。
pub(crate) struct MeteredUsage {
    pub input_semantics: &'static str,
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub cache_read: Option<i64>,
    pub cache_write: Option<i64>,
    pub cache_write_1h: Option<i64>,
    pub elapsed_ms: i64,
    pub first_token_ms: Option<i64>,
    /// 调用方看到的消息 / 响应 ID（Claude Code 的 `msg_…`、Codex 的 `resp_…`），本机日志按它去重
    pub caller_key: Option<String>,
    pub served_model: Option<String>,
    pub effort: Option<String>,
}

fn caller_proxy_platform(entry_platform: &str) -> crate::proxy_config::ProxyPlatform {
    match entry_platform {
        "codex" => crate::proxy_config::ProxyPlatform::Codex,
        _ => crate::proxy_config::ProxyPlatform::Claude,
    }
}

fn extract_caller_key(
    protocol: Option<super::wire::CallerProtocol>,
    entry_platform: &str,
    head: &[u8],
) -> Option<String> {
    match protocol {
        Some(super::wire::CallerProtocol::Anthropic) => {
            crate::proxy::extract_dedup_key(crate::proxy_config::ProxyPlatform::Claude, head)
        }
        Some(super::wire::CallerProtocol::Chat | super::wire::CallerProtocol::Responses) => {
            crate::proxy::extract_dedup_key(crate::proxy_config::ProxyPlatform::Codex, head)
        }
        None => crate::proxy::extract_dedup_key(caller_proxy_platform(entry_platform), head)
            .or_else(|| crate::proxy::extract_dedup_key(crate::proxy_config::ProxyPlatform::Codex, head)),
    }
}

struct UsageRecorder {
    inner: axum::body::BodyDataStream,
    meter: super::budget::UsageMeter,
    first_token_ms: Option<i64>,
    head: Vec<u8>,
    pending: Option<Pending>,
}

impl UsageRecorder {
    fn settle(&mut self) {
        let Some(pending) = self.pending.take() else { return };
        self.meter.finish();
        if !self.meter.has_usage() {
            return;
        }
        let (input, output) = self.meter.parts();
        let caller_key = extract_caller_key(pending.protocol, &pending.entry.platform, &self.head);
        let usage = MeteredUsage {
            input_semantics: self.meter.input_semantics_str(),
            input,
            output,
            cache_read: self.meter.cache_read(),
            cache_write: self.meter.cache_write(),
            cache_write_1h: self.meter.cache_write_1h(),
            elapsed_ms: pending.started.elapsed().as_millis() as i64,
            first_token_ms: self.first_token_ms,
            caller_key,
            served_model: crate::proxy::extract_served_model(&self.head),
            effort: pending.effort,
        };
        record_metered_usage(
            &pending.deps,
            &pending.entry,
            pending.source,
            &pending.requested_model,
            pending.upstream_model.as_deref(),
            &usage,
        );
    }
}

/// 网关调用（订阅适配与 API 直连共用）的用量入库。
///
/// 调用方是 Claude Code / Codex 这类本机有日志的工具时，同一次调用会被采集器再记一行；
/// 那一行已存在就只把它归到所选账号，不另记。还没入库时先记网关行，等本机日志入库后
/// 由本机采集事务内触发或 [`flush_superseded`] 把网关行换成带账号归属的本机行，避免同一请求算两次。
fn record_metered_usage(
    deps: &std::sync::Arc<crate::proxy::ProxyDeps>,
    entry: &super::route::PoolEntry,
    source: &'static str,
    requested_model: &str,
    upstream_model: Option<&str>,
    usage: &MeteredUsage,
) {
    let upstream = upstream_model
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .or_else(|| super::route::split_model_id(requested_model).map(|(_, model)| model.to_string()));
    let served = usage.served_model.clone();
    let db = deps.db.clone();
    let entry_id = entry.connection_id.clone();
    let entry_platform = entry.platform.clone();
    let requested_model = requested_model.to_string();
    let caller_key = usage.caller_key.clone();
    let input_semantics = usage.input_semantics;
    let first_token_ms = usage.first_token_ms;
    let elapsed_ms = usage.elapsed_ms;
    let input = usage.input;
    let output = usage.output;
    let cache_read = usage.cache_read;
    let cache_write = usage.cache_write;
    let cache_write_1h = usage.cache_write_1h;
    let effort = usage.effort.clone();

    // 异步排队写入请求线程之外的后台批处理线程，绝不在响应流结束阶段同步阻塞 Tokio 工作线程。
    crate::gateway::route_log::submit(move || {
        let Ok(mut conn) = db.lock() else {
            eprintln!("[网关] 订阅调用已完成，但数据库不可用，本次用量未保存");
            return;
        };
        if let Some(key) = caller_key.as_deref() {
            let applied = crate::db::apply_proxy_timing_with_models(
                &conn,
                key,
                first_token_ms,
                elapsed_ms,
                200,
                Some(&entry_id),
                upstream.as_deref(),
                served.as_deref(),
            )
            .unwrap_or(0);
            if applied > 0 {
                return;
            }
        }
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let now = chrono::Utc::now();
        let id = caller_key
            .clone()
            .unwrap_or_else(|| format!("{}-{}", now.timestamp_micros(), SEQUENCE.fetch_add(1, Ordering::Relaxed)));
        let dedup_key = format!("{}:{}:{id}", entry_id.len(), entry_id);
        let semantics = input_semantics;
        let total = match (semantics, input, output) {
            ("includes_cache", Some(input), Some(output)) => Some(input + output),
            ("excludes_cache", Some(input), Some(output)) => {
                Some(input + output + cache_read.unwrap_or(0) + cache_write.unwrap_or(0))
            }
            _ => None,
        };
        let record = crate::db::RequestRecord {
            platform: entry_platform,
            source: source.into(),
            dedup_key: dedup_key.clone(),
            session_id: None,
            ts: now.timestamp_millis() - elapsed_ms.max(0),
            model: Some(requested_model).filter(|m| !m.trim().is_empty()),
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: cache_read,
            cache_write_tokens: cache_write,
            total_tokens: total,
            effort,
        };
        let saved = crate::db::insert_gateway_usage(
            &mut conn,
            &record,
            &crate::db::GatewayUsageExtra {
                connection_id: &entry_id,
                duration_ms: elapsed_ms,
                first_token_ms,
                input_semantics: semantics,
                upstream_model: upstream.as_deref(),
                served_model: served.as_deref(),
                caller_key: caller_key.as_deref(),
                cache_write_1h,
            },
        );
        if saved.is_err() {
            eprintln!("[网关] 调用已完成，但本次用量记录保存失败");
            return;
        }
        drop(conn);
        if let Some(key) = caller_key.as_deref() {
            crate::proxy::queue_pending_timing_with_models(
                key,
                first_token_ms.unwrap_or(-1),
                elapsed_ms,
                200,
                Some(&entry_id),
                upstream.as_deref(),
                served.as_deref(),
            );
            if let Ok(mut queue) = SUPERSEDED.lock() {
                queue.push((source, key.to_string(), dedup_key, chrono::Utc::now().timestamp_millis()));
            }
        }
    });
}

pub(crate) const GATEWAY_SUBSCRIPTION_SOURCE: &str = "gateway-subscription";
pub(crate) const GATEWAY_API_SOURCE: &str = "gateway-api";

/// 待替换的网关行：(来源, 调用方消息 ID, 网关行去重键, 入队时刻)。本机日志 10 分钟内没出现就保留网关行；
/// 同时落库 `requests.caller_key`，应用重启后仍可由数据库兜底清理。
static SUPERSEDED: std::sync::LazyLock<std::sync::Mutex<Vec<(&'static str, String, String, i64)>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Vec::new()));

/// 采集扫描之后调用：本机日志已记下同一调用时删掉网关临时行，只留带账号归属的本机行。
pub(crate) fn flush_superseded(conn: &Connection) {
    let _ = crate::db::flush_superseded_in_db(conn);
    let Ok(mut queue) = SUPERSEDED.lock() else { return };
    if queue.is_empty() {
        return;
    }
    let cutoff = chrono::Utc::now().timestamp_millis() - crate::proxy::PENDING_TTL_MS;
    queue.retain(|(source, caller_key, gateway_key, created)| {
        match crate::db::supersede_gateway_row(conn, source, caller_key, gateway_key) {
            Ok(true) => false,
            Ok(false) => *created >= cutoff,
            Err(_) => *created >= cutoff,
        }
    });
}

impl futures_util::Stream for UsageRecorder {
    type Item = Result<axum::body::Bytes, axum::Error>;
    fn poll_next(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Self::Item>> {
        let polled = std::pin::Pin::new(&mut self.inner).poll_next(cx);
        match &polled {
            std::task::Poll::Ready(Some(Ok(chunk))) => {
                if !chunk.is_empty() && self.first_token_ms.is_none() {
                    if let Some(pending) = self.pending.as_ref() {
                        self.first_token_ms = Some(pending.started.elapsed().as_millis() as i64);
                    }
                }
                if self.head.len() < crate::proxy::HEAD_CAP {
                    let room = crate::proxy::HEAD_CAP - self.head.len();
                    self.head.extend_from_slice(&chunk[..chunk.len().min(room)]);
                }
                let chunk = chunk.clone();
                self.meter.feed(&chunk);
            }
            std::task::Poll::Ready(None) => self.settle(),
            _ => {}
        }
        polled
    }
}

impl Drop for UsageRecorder {
    fn drop(&mut self) {
        self.settle();
    }
}

#[derive(serde::Serialize)]
pub(crate) struct Capability {
    pub connection_id: String,
    pub can_serve: bool,
    pub state: &'static str,
    pub reason: String,
}

pub(crate) fn capability(conn: &Connection, id: &str) -> Capability {
    let mut result = Capability {
        connection_id: id.into(),
        can_serve: false,
        state: "unsupported",
        reason: "暂未支持模型转发".into(),
    };
    let row: Result<(String, String), _> = conn.query_row(
        "SELECT platform,kind FROM connections WHERE id=?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    );
    let Ok((platform, kind)) = row else {
        result.reason = "账号不存在，请刷新".into();
        return result;
    };
    if kind == "api" {
        result.can_serve = true;
        result.state = "ready";
        result.reason = "可通过 API 接入".into();
        return result;
    }
    if matches!(platform.as_str(), "grok" | "gemini" | "workbuddy" | "zcode" | "qoder" | "trae" | "croli" | "mimo" | "minimax" | "codearts" | "antigravity") {
        let bound = match platform.as_str() {
            "grok" => super::adapter::grok::bound(conn,id).map(|_|()),
            "workbuddy" => super::adapter::workbuddy::bound(conn,id).map(|_|()),
            // zcode 的判定与转发走同一套凭据顺序：本机 Coding Plan 凭据优先，
            // 只看浏览器授权会把本机来源镜像误报成「需要重新登录」（登录与额度都正常）
            "zcode" => super::adapter::zcode::serve_capability(conn,id).map(|_|()),
            "qoder" => super::adapter::qoder::bound(conn,id).map(|_|()),
            "trae" => super::adapter::trae::bound(conn,id).map(|_|()),
            "croli" => super::adapter::croli::bound(conn,id).map(|_|()),
            "mimo" => super::adapter::mimo::bound(conn,id).map(|_|()),
            "minimax" => super::adapter::minimax::bound(conn,id).map(|_|()),
            "codearts" => super::adapter::codearts::bound(conn,id).map(|_|()),
            "antigravity" => super::adapter::antigravity::bound(conn,id).map(|_|()),
            _ => super::adapter::gemini_subscription::bound(conn,id).map(|_|()),
        };
        match bound {
            Ok(_) => { result.can_serve = true; result.state = "ready"; result.reason = match platform.as_str() {
                "grok" => "支持 API 调用 · Chat / Responses，真实账号待验收",
                "workbuddy" => "支持 API 调用 · Chat，真实账号待验收",
                "zcode" => "支持 API 调用 · 个人 Coding Plan / Messages，真实账号待验收",
                "qoder" => "已接入隔离 CLI · Chat 非流式文本 / auto，真实账号待验收",
                "trae" => "已接入账号目录 · Chat / Messages 流式与工具转换；真实账号待验收",
                "croli" => "支持 API 调用 · 独立网关 Key 与 P-256 设备签名直连",
                "mimo" => "支持 API 调用 · 小米 MiMo 账号 Cookie 转发（含 Token Plan 自动回退），真实账号待验收",
                "minimax" => "支持 API 调用 · MiniMax Code 原生 Anthropic Messages 转发，真实账号待验收",
                "codearts" => "支持 API 调用 · 华为云码道 SDK-HMAC-SHA256 流式转发与免费权益支持",
                "antigravity" => "支持 API 调用 · 经本机 agy 的 ACP 常驻桥转发；每轮约 19k 输入 token 计入 Antigravity 额度，工具调用一律拒绝",
                _ => "支持 API 调用 · Gemini 非流式 generateContent，真实账号待验收",
            }.into(); }
            Err(reason) => { result.state = "needs_auth"; result.reason = reason; }
        }
        return result;
    }
    if !matches!(platform.as_str(), "claude" | "codex" | "opencode") {
        result.reason = "暂未支持订阅转发；已保存登录不代表可以调用模型".into();
        return result;
    }
    match load(conn, id, &platform) {
        Ok(_) => {
            result.can_serve = true;
            result.state = "ready";
            result.reason = if platform == "claude" {
                "支持 API 调用 · Messages 非流式文本"
            } else {
                "支持 API 调用 · Chat / Responses"
            }
            .into();
        }
        Err(reason) => {
            result.state = "needs_auth";
            result.reason = reason;
        }
    }
    result
}

pub(crate) fn capabilities(conn: &Connection) -> Result<Vec<Capability>, String> {
    let mut statement = conn
        .prepare("SELECT id FROM connections ORDER BY created_ms")
        .map_err(|_| "无法读取来源能力")?;
    let ids = statement
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|_| "无法读取来源能力")?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "无法读取来源能力")?;
    Ok(ids.iter().map(|id| capability(conn, id)).collect())
}

pub(crate) fn load(conn: &Connection, id: &str, platform: &str) -> Result<BoundAuth, String> {
    let secret: Option<String> = conn
        .query_row(
            "SELECT secret FROM connections WHERE id=?1 AND platform=?2 AND kind='auth'",
            [id, platform],
            |r| r.get(0),
        )
        .map_err(|_| "所选订阅账号不存在，请刷新来源列表")?;
    let secret = secret
        .filter(|v| !v.is_empty())
        .ok_or("所选账号缺少授权，请重新登录并保存")?;
    let (bundle, token) = if crate::provider_browser_auth::is_browser(Some(&secret)) {
        match crate::provider_browser_auth::load(id, platform, &secret)? {
            crate::provider_browser_auth::Credential::Cli { session } => {
                let pointer = if platform == "claude" { "/claudeAiOauth/accessToken" } else { "/tokens/access_token" };
                let token = session.credentials.pointer(pointer).and_then(Value::as_str).ok_or("所选账号缺少模型调用凭据")?.to_owned();
                (session.credentials, token)
            }
            _ => return Err("该订阅需要对应平台的模型适配器".into()),
        }
    } else {
        (crate::auth_snapshot::load(conn, id, &secret)?
            .ok_or("所选账号缺少完整授权，请在账号管理中重新登录并保存；不会使用其他账号代替")?, secret.clone())
    };
    let valid = match platform {
        "codex" | "opencode" => crate::auth_snapshot::same_codex_identity(&bundle, &bundle, &token),
        "claude" => crate::claude_auth::complete(&bundle, &token).is_some(),
        _ => false,
    };
    if !valid {
        return Err("所选账号的授权身份无法确认，请重新登录并保存".into());
    }
    Ok(BoundAuth { secret, bundle })
}

/// 同一账号刷新串行化；固定数量的锁避免请求驱动的无界注册表。
pub(crate) async fn lock(id: &str) -> tokio::sync::MutexGuard<'static, ()> {
    use std::hash::{Hash, Hasher};
    static LOCKS: std::sync::LazyLock<Vec<tokio::sync::Mutex<()>>> =
        std::sync::LazyLock::new(|| (0..64).map(|_| tokio::sync::Mutex::new(())).collect());
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut hash);
    LOCKS[hash.finish() as usize % LOCKS.len()].lock().await
}

/// 校验身份 + 比较旧凭据 + 原子更新；并发重新登录不会被迟到的刷新覆盖。
pub(crate) fn save_refresh(
    conn: &Connection,
    id: &str,
    platform: &str,
    old: &BoundAuth,
    next: &Value,
) -> Result<(), String> {
    let token = match platform {
        "codex" | "opencode" => next.pointer("/tokens/access_token"),
        "claude" => next.pointer("/claudeAiOauth/accessToken"),
        _ => None,
    }
    .and_then(Value::as_str)
    .ok_or("刷新后的授权不完整")?;
    let same = match platform {
        "codex" | "opencode" => crate::auth_snapshot::same_codex_identity(&old.bundle, next, token),
        "claude" => {
            crate::claude_auth::complete(next, token).is_some()
                && crate::claude_auth::identity(next) == crate::claude_auth::identity(&old.bundle)
        }
        _ => false,
    };
    if !same {
        return Err("刷新后的账号身份发生变化，已停止转发，请重新登录".into());
    }
    conn.execute_batch("SAVEPOINT jolu_gateway_auth")
        .map_err(|_| "无法保存订阅授权")?;
    let result = (|| {
        if crate::provider_browser_auth::is_browser(Some(&old.secret)) {
            let mut credential = crate::provider_browser_auth::load(id, platform, &old.secret)?;
            let crate::provider_browser_auth::Credential::Cli { session } = &mut credential else { return Err("授权类型不匹配".into()); };
            session.credentials = next.clone();
            crate::provider_browser_auth::refresh_bound(conn, id, platform, &old.secret, &credential)?;
            crate::connections::refresh_account_fp(conn, id).map_err(|_| "无法更新账号标识")?;
            return Ok(());
        }
        let changed = conn.execute("UPDATE connections SET secret=?3,masked=?4 WHERE id=?1 AND platform=?2 AND kind='auth' AND secret=?5", rusqlite::params![id,platform,token,crate::connections::mask(token),old.secret])
            .map_err(|_| "无法更新订阅授权")?;
        if changed != 1 {
            return Err("账号授权已被更新，请重试；旧请求不会覆盖新登录".to_string());
        }
        crate::auth_snapshot::save(conn, id, next)?;
        crate::connections::refresh_account_fp(conn, id).map_err(|_| "无法更新账号标识")?;
        Ok(())
    })();
    if result.is_err() {
        conn.execute_batch("ROLLBACK TO jolu_gateway_auth; RELEASE jolu_gateway_auth")
            .map_err(|_| "订阅授权保存失败且无法回滚")?;
    } else {
        conn.execute_batch("RELEASE jolu_gateway_auth")
            .map_err(|_| "无法完成订阅授权保存")?;
    }
    result
}


/// 订阅适配器共用的连接密文与模型目录缓存访问仓库，收口散落在各订阅平台里的重复 SQL。
pub(crate) struct ConnectionSecretStore;

impl ConnectionSecretStore {
    pub(crate) fn auth_secret(
        conn: &Connection,
        id: &str,
        platform: &str,
        missing_err: &str,
    ) -> Result<String, String> {
        conn.query_row(
            "SELECT secret FROM connections WHERE id=?1 AND platform=?2 AND kind='auth'",
            [id, platform],
            |r| r.get::<_, String>(0),
        )
        .map_err(|_| missing_err.to_string())
    }

    pub(crate) fn secret_and_models_json(
        conn: &Connection,
        id: &str,
        platform: &str,
    ) -> Option<(String, String)> {
        conn.query_row(
            "SELECT secret, models_json FROM connections WHERE id=?1 AND platform=?2 AND kind='auth'",
            [id, platform],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok()
    }

    pub(crate) fn save_models_json_if_secret(
        conn: &Connection,
        id: &str,
        platform: &str,
        sealed: &str,
        models_json: &str,
        write_err: &str,
        stale_err: &str,
    ) -> Result<(), String> {
        let changed = conn
            .execute(
                "UPDATE connections SET models_json=?4 WHERE id=?1 AND platform=?2 AND kind='auth' AND secret=?3",
                rusqlite::params![id, platform, sealed, models_json],
            )
            .map_err(|_| write_err.to_string())?;
        if changed != 1 {
            return Err(stale_err.to_string());
        }
        Ok(())
    }
}

#[cfg(all(test, windows))]
pub(crate) mod tests {
    use super::*;

    fn workbuddy_entry() -> crate::gateway::route::PoolEntry {
        crate::gateway::route::PoolEntry {
            connection_id: "c-wb".into(), slug: "wb".into(), name: "WorkBuddy".into(), platform: "workbuddy".into(),
            kind: "auth".into(), protocol: "openai".into(), supported_protocols: vec!["openai".into()], protocol_urls: std::collections::HashMap::new(), base_url: None, secret: None, account_fp: None, model: None,
            status: "connected".into(), unredacted: false,
        }
    }

    #[tokio::test]
    async fn streamed_usage_is_recorded_once_the_body_is_read_and_unknown_usage_is_not_invented() {
        let deps = crate::proxy::test_support::bare_deps();
        let chat_stream = "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}

data: {\"choices\":[],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":30}}

data: [DONE]

";
        let response = axum::response::Response::new(axum::body::Body::from(chat_stream));
        let wrapped = super::record_usage_on_end(deps.clone(), workbuddy_entry(), "wb/deepseek-v4.1-flash".into(), None, None, std::time::Instant::now(), response);
        let text = axum::body::to_bytes(wrapped.into_body(), 1 << 20).await.unwrap();
        assert!(text.ends_with(b"[DONE]

"), "正文原样透传");
        crate::gateway::route_log::flush();
        let rows: Vec<(String, Option<i64>, Option<i64>, Option<i64>, Option<String>, Option<String>, String)> = {
            let conn = deps.db.lock().unwrap();
            let mut stmt = conn.prepare("SELECT platform, input_tokens, output_tokens, total_tokens, model, upstream_model, input_semantics FROM requests").unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))).unwrap().map(Result::unwrap).collect()
        };
        assert_eq!(rows, vec![(
            "workbuddy".to_string(), Some(120), Some(30), Some(150),
            Some("wb/deepseek-v4.1-flash".to_string()), Some("deepseek-v4.1-flash".to_string()),
            "excludes_cache".to_string(),
        )], "上游没报缓存命中：输入口径写明，不留 unknown；实际模型去掉来源前缀");
        // 流里没有用量：不记，不编
        let silent = axum::response::Response::new(axum::body::Body::from("data: {\"choices\":[]}

"));
        let wrapped = super::record_usage_on_end(deps.clone(), workbuddy_entry(), "wb/x".into(), None, None, std::time::Instant::now(), silent);
        let _ = axum::body::to_bytes(wrapped.into_body(), 1 << 20).await.unwrap();
        crate::gateway::route_log::flush();
        let count: i64 = deps.db.lock().unwrap().query_row("SELECT COUNT(*) FROM requests", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 1);
    }

    /// Claude Code 经网关走订阅：本机日志随后也记同一调用，网关临时行要被替换，账号归到本机行上。
    #[tokio::test]
    async fn caller_logged_requests_are_not_counted_twice() {
        let deps = crate::proxy::test_support::bare_deps();
        let anthropic_stream = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_dup_1\",\"model\":\"claude-opus-5.5\",\"usage\":{\"input_tokens\":100,\"cache_read_input_tokens\":900,\"output_tokens\":1}}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":40}}\n\n";
        let response = axum::response::Response::new(axum::body::Body::from(anthropic_stream));
        let wrapped = super::record_usage_on_end(deps.clone(), workbuddy_entry(), "wb/claude-opus-5.5".into(), None, None, std::time::Instant::now(), response);
        let _ = axum::body::to_bytes(wrapped.into_body(), 1 << 20).await.unwrap();
        crate::gateway::route_log::flush();
        {
            let conn = deps.db.lock().unwrap();
            let (semantics, input, cache, total): (String, i64, i64, i64) = conn
                .query_row("SELECT input_semantics, input_tokens, cache_read_tokens, total_tokens FROM requests WHERE source='gateway-subscription'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap();
            assert_eq!((semantics.as_str(), input, cache, total), ("excludes_cache", 100, 900, 1040));
            conn.execute(
                "INSERT INTO requests(platform, source, dedup_key, ts, model, input_tokens, output_tokens, total_tokens, input_known, output_known, total_known)
                 VALUES('claude', 'local-session', 'msg_dup_1', 1, 'wb/claude-opus-5.5', 100, 40, 1040, 1, 1, 1)",
                [],
            )
            .unwrap();
            crate::proxy::flush_pending(&conn);
            super::flush_superseded(&conn);
            let rows: Vec<(String, Option<String>)> = conn
                .prepare("SELECT source, connection_id FROM requests ORDER BY id")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            assert_eq!(rows, vec![("local-session".to_string(), Some("c-wb".to_string()))], "只留本机行并归到所选账号");
        }
        // 本机行先到：直接归账，不另记网关行
        let second = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_dup_2\",\"usage\":{\"input_tokens\":5,\"output_tokens\":1}}}\n\n";
        deps.db.lock().unwrap().execute(
            "INSERT INTO requests(platform, source, dedup_key, ts, input_tokens, output_tokens, total_tokens, input_known, output_known, total_known)
             VALUES('claude', 'local-session', 'msg_dup_2', 2, 5, 1, 6, 1, 1, 1)",
            [],
        ).unwrap();
        let wrapped = super::record_usage_on_end(deps.clone(), workbuddy_entry(), "wb/m".into(), None, None, std::time::Instant::now(), axum::response::Response::new(axum::body::Body::from(second)));
        let _ = axum::body::to_bytes(wrapped.into_body(), 1 << 20).await.unwrap();
        crate::gateway::route_log::flush();
        let conn = deps.db.lock().unwrap();
        let gateway: i64 = conn.query_row("SELECT COUNT(*) FROM requests WHERE source='gateway-subscription'", [], |r| r.get(0)).unwrap();
        let attributed: Option<String> = conn.query_row("SELECT connection_id FROM requests WHERE dedup_key='msg_dup_2'", [], |r| r.get(0)).unwrap();
        assert_eq!((gateway, attributed.as_deref()), (0, Some("c-wb")));
    }

    #[tokio::test]
    async fn anthropic_cache_write_without_cache_read_uses_excludes_cache_no_double_bill() {
        let deps = crate::proxy::test_support::bare_deps();
        let stream = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_cw_1\",\"model\":\"claude-sonnet-4-5\",\"usage\":{\"input_tokens\":100,\"cache_creation_input_tokens\":500,\"output_tokens\":40}}}\n\n";
        let response = axum::response::Response::new(axum::body::Body::from(stream));
        let wrapped = super::record_usage_on_end(deps.clone(), workbuddy_entry(), "wb/claude-sonnet-4-5".into(), None, None, std::time::Instant::now(), response);
        let _ = axum::body::to_bytes(wrapped.into_body(), 1 << 20).await.unwrap();
        crate::gateway::route_log::flush();
        let conn = deps.db.lock().unwrap();
        let (sem, input, output, cw, total): (String, i64, i64, i64, i64) = conn
            .query_row("SELECT input_semantics, input_tokens, output_tokens, cache_write_tokens, total_tokens FROM requests WHERE source='gateway-subscription'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .unwrap();
        assert_eq!((sem.as_str(), input, output, cw, total), ("excludes_cache", 100, 40, 500, 640));
        // Sonnet 4.5 输入 $3/M, 输出 $15/M, 5m cache_write $3.75/M => 不能按 excludes_cache 之外多收一遍 500
        let mut resolver = crate::pricing::PriceResolver::load(&conn);
        let pr = resolver.price_request(&crate::pricing::PriceRequest {
            platform: "workbuddy",
            model: Some("claude-sonnet-4-5"),
            upstream_model: None,
            served_model: None,
            connection_id: None,
            input_semantics: &sem,
            input: Some(input),
            output: Some(output),
            cache_read: None,
            cache_write: Some(cw),
            cache_write_1h: 0,
            reasoning: 0,
            tool: 0,
            at: chrono::Utc::now(),
        });
        let expected = (100.0 * 3.0 + 40.0 * 15.0 + 500.0 * 3.75) / 1_000_000.0;
        assert!((pr.cost.unwrap() - expected).abs() < 1e-9, "实际={:?} 期望={expected}", pr.cost);
    }

    #[tokio::test]
    async fn api_gateway_records_usage_and_supersedes_across_restart() {
        let deps = crate::proxy::test_support::bare_deps();
        let api_entry = super::super::route::PoolEntry {
            connection_id: "c-api-1".into(),
            slug: "relay".into(),
            name: "中转".into(),
            platform: "custom".into(),
            kind: "api".into(),
            protocol: "anthropic".into(),
            supported_protocols: vec!["anthropic".into()],
            protocol_urls: std::collections::HashMap::new(),
            base_url: Some("https://relay.example.com".into()),
            secret: Some("sk".into()),
            account_fp: None,
            model: None,
            status: "connected".into(),
            unredacted: false,
        };
        // 1) 纯 Anthropic API 请求（含 1h cache_creation_input_tokens）：记录到 gateway-api
        let stream1 = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_api_1\",\"model\":\"claude-sonnet-4-5\",\"usage\":{\"input_tokens\":50,\"cache_creation_input_tokens\":200,\"cache_creation\":{\"ephemeral_1h_input_tokens\":120},\"output_tokens\":1}}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":30}}\n\n";
        let resp1 = super::record_api_usage_on_end(
            deps.clone(),
            api_entry.clone(),
            super::super::wire::CallerProtocol::Anthropic,
            "relay/claude-sonnet-4-5".into(),
            Some("claude-sonnet-4-5".into()),
            Some("high".into()),
            std::time::Instant::now(),
            axum::response::Response::new(axum::body::Body::from(stream1)),
        );
        let _ = axum::body::to_bytes(resp1.into_body(), 1 << 20).await.unwrap();
        crate::gateway::route_log::flush();

        {
            let mut conn = deps.db.lock().unwrap();
            let (src, ck, sem, cw, cw1h, cid): (String, Option<String>, String, i64, i64, Option<String>) = conn
                .query_row(
                    "SELECT source, caller_key, input_semantics, cache_write_tokens, cache_write_1h_tokens, connection_id FROM requests WHERE caller_key = 'msg_api_1'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                )
                .unwrap();
            assert_eq!(src, "gateway-api");
            assert_eq!(ck.as_deref(), Some("msg_api_1"));
            assert_eq!(sem, "excludes_cache");
            assert_eq!((cw, cw1h), (200, 120));
            assert_eq!(cid.as_deref(), Some("c-api-1"));

            // 清空内存 queue 模拟应用重启：仅靠数据库里落盘的 caller_key 完成跨重启去重
            super::SUPERSEDED.lock().unwrap().clear();

            // 2) 本机日志稍后写入同 dedup_key = 'msg_api_1'
            crate::db::insert_records(
                &mut conn,
                &[crate::db::RequestRecord {
                    platform: "claude".into(),
                    source: crate::db::LOCAL_SESSION_SOURCE.into(),
                    dedup_key: "msg_api_1".into(),
                    session_id: Some("ses-api".into()),
                    ts: 1000,
                    model: Some("relay/claude-sonnet-4-5".into()),
                    input_tokens: Some(50),
                    output_tokens: Some(30),
                    cache_read_tokens: Some(0),
                    cache_write_tokens: Some(200),
                    total_tokens: Some(280),
                    effort: None,
                }],
            )
            .unwrap();
            let gw_left: i64 = conn
                .query_row("SELECT COUNT(*) FROM requests WHERE source = 'gateway-api'", [], |r| r.get(0))
                .unwrap();
            assert_eq!(gw_left, 0, "本机行入库后应跨重启自动清掉 gateway-api 临时行");
            let (local_cid, local_upstream, local_effort): (Option<String>, Option<String>, Option<String>) = conn
                .query_row(
                    "SELECT connection_id, upstream_model, effort FROM requests WHERE source = 'local-session' AND dedup_key = 'msg_api_1'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert_eq!(local_cid.as_deref(), Some("c-api-1"));
            assert_eq!(local_upstream.as_deref(), Some("claude-sonnet-4-5"));
            assert_eq!(local_effort.as_deref(), Some("high"), "本机缺失 effort 时应继承网关捕获值");
        }

        // 3) Codex Responses 协议无本机日志（例如外部客户端直连网关）：保留 gateway-api 行并带 resp_ caller_key
        let codex_entry = super::super::route::PoolEntry {
            platform: "codex".into(),
            protocol: "openai".into(),
            supported_protocols: vec!["openai".into()],
            ..api_entry
        };
        let stream2 = "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_api_2\",\"model\":\"gpt-5\",\"usage\":{\"input_tokens\":100,\"output_tokens\":25,\"input_tokens_details\":{\"cached_tokens\":60}}}}\n\n";
        let resp2 = super::record_api_usage_on_end(
            deps.clone(),
            codex_entry,
            super::super::wire::CallerProtocol::Responses,
            "relay/gpt-5".into(),
            Some("gpt-5".into()),
            None,
            std::time::Instant::now(),
            axum::response::Response::new(axum::body::Body::from(stream2)),
        );
        let _ = axum::body::to_bytes(resp2.into_body(), 1 << 20).await.unwrap();
        crate::gateway::route_log::flush();
        let conn = deps.db.lock().unwrap();
        let (ck2, sem2, cr2, total2): (Option<String>, String, i64, i64) = conn
            .query_row(
                "SELECT caller_key, input_semantics, cache_read_tokens, total_tokens FROM requests WHERE source = 'gateway-api'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!((ck2.as_deref(), sem2.as_str(), cr2, total2), (Some("resp_api_2"), "includes_cache", 60, 125));
    }
    use base64::Engine;

    pub(crate) fn codex_bundle(token: &str, account: &str) -> Value {
        let claims = serde_json::json!({"https://api.openai.com/auth":{"chatgpt_account_id":account,"chatgpt_user_id":format!("user-{account}")}});
        let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string());
        serde_json::json!({"tokens":{"access_token":token,"refresh_token":format!("refresh-{account}"),"account_id":account,"id_token":format!("h.{encoded}.s")},"last_refresh":chrono::Utc::now().to_rfc3339()})
    }

    pub(crate) fn claude_bundle(token: &str, account: &str) -> Value {
        serde_json::json!({"type":"claude_oauth_v1","claudeAiOauth":{"accessToken":token,"refreshToken":"fixture-refresh","expiresAt":4102444800000i64,"scopes":["user:profile"]},"oauthAccount":{"accountUuid":account,"organizationUuid":"org"},"verifiedIdentity":{"accountUuid":account,"organizationUuid":"org"}})
    }

    pub(crate) fn insert(conn: &Connection, id: &str, platform: &str, token: &str, bundle: &Value) {
        conn.execute("INSERT INTO connections(id,platform,kind,name,secret,created_ms,slug) VALUES(?1,?2,'auth',?1,?3,1,?1)", rusqlite::params![id,platform,token]).unwrap();
        crate::auth_snapshot::save(conn, id, bundle).unwrap();
    }

    #[test]
    fn sealed_cli_accounts_refresh_without_changing_storage_or_neighbours() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        for platform in ["codex", "opencode", "claude"] {
            let make = if platform == "claude" { claude_bundle } else { codex_bundle };
            let mut originals = Vec::new();
            for suffix in ["a", "b"] {
                let id = format!("{platform}-{suffix}");
                let credential = crate::provider_browser_auth::Credential::Cli { session: crate::cli_browser_auth::Session {
                    platform: platform.into(), credentials: make(suffix, suffix), account: Some(format!("{suffix}@example.invalid")),
                }};
                let sealed = crate::provider_browser_auth::seal(&id, &credential).unwrap();
                conn.execute("INSERT INTO connections(id,platform,kind,name,secret,created_ms,slug) VALUES(?1,?2,'auth',?1,?3,1,?1)", rusqlite::params![id,platform,sealed]).unwrap();
                originals.push((id,sealed));
            }
            let (a, _) = &originals[0];
            let (b, b_secret) = &originals[1];
            let old = load(&conn, a, platform).unwrap();
            assert!(save_refresh(&conn, a, platform, &old, &make("wrong", "b")).is_err());
            let next = make("new", "a");
            save_refresh(&conn, a, platform, &old, &next).unwrap();
            let updated = load(&conn, a, platform).unwrap();
            assert!(crate::provider_browser_auth::is_browser(Some(&updated.secret)));
            assert_eq!(updated.bundle, next);
            assert_eq!(load(&conn, b, platform).unwrap().secret, *b_secret);
            assert!(save_refresh(&conn, a, platform, &old, &make("late", "a")).is_err());
            assert!(crate::provider_browser_auth::load(b, platform, &updated.secret).is_err());
        }
    }

    #[test]
    fn selected_account_has_its_own_complete_auth_and_never_falls_back() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        insert(
            &conn,
            "a",
            "codex",
            "token-a",
            &codex_bundle("token-a", "account-a"),
        );
        insert(
            &conn,
            "b",
            "codex",
            "token-b",
            &codex_bundle("token-b", "account-b"),
        );
        let auth = load(&conn, "a", "codex").unwrap();
        assert_eq!(auth.secret, "token-a");
        assert_eq!(auth.bundle["tokens"]["account_id"], "account-a");
        assert!(load(&conn, "a", "claude").is_err());
        conn.execute("DELETE FROM auth_snapshots WHERE connection_id='a'", [])
            .unwrap();
        assert!(load(&conn, "a", "codex").is_err());
        assert_eq!(load(&conn, "b", "codex").unwrap().secret, "token-b");
        assert!(load(&conn, "missing", "codex").is_err());
    }

    #[test]
    fn refresh_is_scoped_atomic_and_rejects_identity_or_concurrent_changes() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        for platform in ["claude", "codex"] {
            let make = if platform == "claude" {
                claude_bundle
            } else {
                codex_bundle
            };
            let a = format!("{platform}-a");
            let b = format!("{platform}-b");
            insert(&conn, &a, platform, "a-old", &make("a-old", "account-a"));
            insert(&conn, &b, platform, "b-old", &make("b-old", "account-b"));
            let old = load(&conn, &a, platform).unwrap();
            assert!(save_refresh(&conn, &a, platform, &old, &make("wrong", "account-b")).is_err());
            assert_eq!(load(&conn, &a, platform).unwrap().secret, "a-old");
            save_refresh(&conn, &a, platform, &old, &make("a-new", "account-a")).unwrap();
            assert_eq!(load(&conn, &b, platform).unwrap().secret, "b-old");
            assert!(save_refresh(&conn, &a, platform, &old, &make("late", "account-a")).is_err());
            assert_eq!(load(&conn, &a, platform).unwrap().secret, "a-new");
            assert!(capability(&conn, &a).can_serve);
        }
        assert!(!capability(&conn, "missing").can_serve);
    }

    #[test]
    fn qoder_and_trae_require_bound_authorization_instead_of_native_fallback() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        for platform in ["qoder", "trae"] {
            insert(
                &conn,
                platform,
                platform,
                "synthetic-secret",
                &claude_bundle("synthetic-secret", "account"),
            );
            let state = capability(&conn, platform);
            assert!(!state.can_serve);
            assert_eq!(state.state, "needs_auth", "{platform} 应走自己的授权检查，不再是未接入适配器");
            assert!(!serde_json::to_string(&state)
                .unwrap()
                .contains("synthetic-secret"));
        }
    }
}

#[cfg(test)]
mod start_time_tests {
    /// P4 审计 D14：订阅用量记录按请求开始时间归日，不是结束时间。
    #[test]
    fn subscription_usage_is_stamped_with_the_request_start() {
        let deps = crate::proxy::test_support::bare_deps();
        let entry = super::super::route::PoolEntry {
            connection_id: "c-start".into(),
            slug: "s".into(),
            name: "订阅".into(),
            platform: "claude".into(),
            kind: "auth".into(),
            protocol: "anthropic".into(),
            supported_protocols: vec!["anthropic".into()],
            protocol_urls: std::collections::HashMap::new(),
            base_url: None,
            secret: None,
            account_fp: None,
            model: None,
            status: "connected".into(),
            unredacted: false,
        };
        let before = chrono::Utc::now().timestamp_millis();
        let response = serde_json::json!({"id": "msg_start", "model": "m", "usage": {"input_tokens": 1, "output_tokens": 1}});
        super::record_usage(&deps, &entry, &response, 120_000);
        let ts: i64 = deps.db.lock().unwrap().query_row("SELECT ts FROM requests WHERE source = 'gateway-subscription'", [], |r| r.get(0)).unwrap();
        assert!(ts <= before - 119_000, "两分钟的请求应记在开始时刻：ts={ts} before={before}");
    }

    #[test]
    fn record_usage_with_timing_handles_missing_cache_and_nested_cache_creation() {
        let deps = crate::proxy::test_support::bare_deps();
        let entry = super::super::route::PoolEntry {
            connection_id: "c-sub-cw".into(),
            slug: "s".into(),
            name: "订阅".into(),
            platform: "claude".into(),
            kind: "auth".into(),
            protocol: "anthropic".into(),
            supported_protocols: vec!["anthropic".into()],
            protocol_urls: std::collections::HashMap::new(),
            base_url: None,
            secret: None,
            account_fp: None,
            model: None,
            status: "connected".into(),
            unredacted: false,
        };

        // 1) 上游缺缓存字段：total_tokens 不得被 ? 变成 None，且缓存保持 unknown
        let no_cache = serde_json::json!({
            "id": "msg_no_cache",
            "model": "claude-sonnet-4-5",
            "usage": {"input_tokens": 100, "output_tokens": 50}
        });
        super::record_usage_with_timing(&deps, &entry, &no_cache, 500, Some(100));

        // 2) 上游缺顶层 cache_creation_input_tokens，仅报嵌套 cache_creation.{ephemeral_5m, ephemeral_1h}
        let nested_cw = serde_json::json!({
            "id": "msg_nested_cw",
            "model": "claude-sonnet-4-5",
            "usage": {
                "input_tokens": 80,
                "output_tokens": 20,
                "cache_read_input_tokens": 100,
                "cache_creation": {
                    "ephemeral_5m_input_tokens": 250,
                    "ephemeral_1h_input_tokens": 350
                }
            }
        });
        super::record_usage_with_timing(&deps, &entry, &nested_cw, 800, Some(120));

        let conn = deps.db.lock().unwrap();
        let r1: (i64, i64, i64, i64, i64, i64, i64) = conn
            .query_row(
                "SELECT input_tokens, output_tokens, total_tokens, total_known, cache_read_known, cache_write_known, cache_write_1h_tokens
                 FROM requests WHERE dedup_key = '8:c-sub-cw:msg_no_cache'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            )
            .unwrap();
        assert_eq!(r1, (100, 50, 150, 1, 0, 0, 0));

        let r2: (i64, i64, i64, i64, i64, i64, i64) = conn
            .query_row(
                "SELECT input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, cache_write_1h_tokens, total_tokens, total_known
                 FROM requests WHERE dedup_key = '8:c-sub-cw:msg_nested_cw'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            )
            .unwrap();
        assert_eq!(r2, (80, 20, 100, 600, 350, 800, 1));
    }
}
