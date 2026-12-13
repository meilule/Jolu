//! 请求预处理：身份提取、中间件链、命名客户端 Key 限额/并发槽/预算预扣与上下文采集。

use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde_json::Value;
use tokio::sync::OwnedSemaphorePermit;

use super::body::ParsedBody;
use super::{error_response, error_response_with_retry, missing_model_reason, CallerProtocol};
use crate::gateway::activity::RouteMeta;
use crate::gateway::route;
use crate::proxy::ProxyDeps;

pub(super) struct PreparedRequest {
    pub started: std::time::Instant,
    pub protocol: CallerProtocol,
    pub entry_label: &'static str,
    pub headers: HeaderMap,
    pub plain_parsed: ParsedBody,
    pub parsed: ParsedBody,
    pub mask_report: crate::gateway::mask::Report,
    pub model: String,
    pub inline_effort: Option<String>,
    pub session: String,
    pub request_id: u64,
    pub meta: RouteMeta,
    pub allowed_accounts: Option<Vec<String>>,
    pub routed: crate::gateway::budget::Routed,
    pub capture: Option<crate::gateway::context::capture::Capture>,
    pub reservation: Option<crate::gateway::budget::Reservation>,
    pub budget_db: Arc<Mutex<rusqlite::Connection>>,
    pub slot: Option<OwnedSemaphorePermit>,
    pub snap: Arc<crate::gateway::runtime_state::GatewaySnapshot>,
}

fn header_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 200)
        .map(str::to_string)
}

/// Anthropic 的 `metadata.user_id` 可能是整段 JSON（Claude Code 把 device_id 和
/// session_id 塞在一起），优先取出其中的 session_id。
fn anthropic_user_session(parsed: &ParsedBody) -> Option<String> {
    let top = parsed.top();
    if top.valid_object && !top.has_metadata {
        return None;
    }
    let value = parsed.dom()?;
    let user = value.pointer("/metadata/user_id")?.as_str()?.trim();
    if user.is_empty() {
        return None;
    }
    if let Ok(inner) = serde_json::from_str::<Value>(user) {
        if let Some(session) = inner
            .get("session_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(session.to_string());
        }
    }
    Some(user.to_string())
}

/// 提取会话亲和键。优先级：
/// `X-Jolu-Session` → Claude 的 `metadata.user_id` → Codex `session-id` / `thread-id` /
/// `x-client-request-id` → 通用会话头 → 请求体 `prompt_cache_key` → 调用方令牌 + slug。
#[cfg(test)]
pub(crate) fn session_key(protocol: CallerProtocol, headers: &HeaderMap, body: &[u8], model: &str) -> String {
    let parsed = ParsedBody::from_bytes(Bytes::copy_from_slice(body));
    session_key_parsed(protocol, headers, &parsed, model)
}

pub(crate) fn session_key_parsed(
    protocol: CallerProtocol,
    headers: &HeaderMap,
    parsed: &ParsedBody,
    model: &str,
) -> String {
    if let Some(session) = header_value(headers, "x-jolu-session") {
        return format!("hdr:x-jolu-session:{session}");
    }
    if protocol == CallerProtocol::Anthropic {
        if let Some(session) = anthropic_user_session(parsed) {
            return format!("user:{session}");
        }
    }
    for (name, prefix) in [
        ("session-id", "codex-session"),
        ("thread-id", "codex-thread"),
        ("x-client-request-id", "codex-request"),
        ("x-session-id", "session"),
        ("x-session-affinity", "affinity"),
        ("x-claude-code-session-id", "claude-session"),
        ("x-conversation-id", "conversation"),
        ("x-opencode-session", "opencode-session"),
    ] {
        if let Some(session) = header_value(headers, name) {
            return format!("hdr:{prefix}:{session}");
        }
    }
    if let Some(key) = parsed.prompt_cache_key() {
        return format!("body:prompt-cache:{key}");
    }
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.strip_prefix("Bearer ").unwrap_or(s).trim().to_string())
        .or_else(|| headers.get("x-api-key").and_then(|v| v.to_str().ok()).map(str::to_string))
        .unwrap_or_default();
    let slug = route::split_model_id(model).map(|(s, _)| s).unwrap_or("");
    format!("tok:{token}:{slug}")
}

/// 会话 ID 只接受常见的标识字符，避免把整段 JSON 或异常长值当成会话。
fn plausible_session_id(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()
        && value.len() <= 128
        && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
    .then(|| value.to_string())
}

/// Claude Code 的 `metadata.user_id`：新版是 JSON（含 session_id），旧版是
/// `user_<hash>_account_<uuid>_session_<uuid>`。两种都取不出会话时返回 None。
fn claude_session_from_user_id_parsed(parsed: &ParsedBody) -> Option<String> {
    let top = parsed.top();
    if top.valid_object && !top.has_metadata {
        return None;
    }
    let value = parsed.dom()?;
    let user = value.pointer("/metadata/user_id")?.as_str()?.trim();
    if let Ok(inner) = serde_json::from_str::<Value>(user) {
        return inner.get("session_id").and_then(|v| v.as_str()).and_then(plausible_session_id);
    }
    user.rsplit_once("_session_").and_then(|(_, session)| plausible_session_id(session))
}

/// 已验证的调用方会话（统一网关开发说明 §6.1）。只认工具原生携带、可与会话线程对应的会话 ID。
#[cfg(test)]
pub(crate) fn session_identity(
    agent: Option<&str>,
    headers: &HeaderMap,
    body: &[u8],
) -> Option<crate::gateway::activity::SessionRef> {
    let parsed = ParsedBody::from_bytes(Bytes::copy_from_slice(body));
    session_identity_parsed(agent, headers, &parsed)
}

fn session_identity_parsed(
    agent: Option<&str>,
    headers: &HeaderMap,
    parsed: &ParsedBody,
) -> Option<crate::gateway::activity::SessionRef> {
    let (platform, session) = match agent? {
        "claude-code" => (
            "claude",
            header_value(headers, "x-claude-code-session-id")
                .and_then(|v| plausible_session_id(&v))
                .or_else(|| claude_session_from_user_id_parsed(parsed))?,
        ),
        "codex" => (
            "codex",
            header_value(headers, "session-id")
                .or_else(|| header_value(headers, "session_id"))
                .and_then(|v| plausible_session_id(&v))?,
        ),
        "opencode" => (
            "opencode",
            header_value(headers, "x-opencode-parent-session-id")
                .or_else(|| header_value(headers, "x-opencode-session-id"))
                .and_then(|v| plausible_session_id(&v))
                .map(|id| format!("opencode:{id}"))?,
        ),
        _ => return None,
    };
    Some(crate::gateway::activity::SessionRef { platform: platform.into(), session_id: session })
}

fn platform_of_agent(agent: Option<&str>) -> String {
    match agent.map(str::trim).filter(|s| !s.is_empty()) {
        Some("claude-code") => "claude".into(),
        Some(other) => other.to_string(),
        None => "gateway".into(),
    }
}

fn explicit_routed_session_parsed(headers: &HeaderMap, parsed: &ParsedBody) -> Option<String> {
    for name in [
        "x-jolu-session",
        "x-session-id",
        "session-id",
        "session_id",
        "x-conversation-id",
        "conversation-id",
        "x-thread-id",
        "thread-id",
        "x-chat-id",
        "x-opencode-parent-session-id",
        "x-opencode-session-id",
        "x-opencode-session",
        "x-claude-code-session-id",
        "x-zcode-session-id",
        "x-kimi-session-id",
        "x-workbuddy-session-id",
        "x-qoder-session-id",
    ] {
        if let Some(id) = header_value(headers, name).and_then(|v| plausible_session_id(&v)) {
            return Some(id);
        }
    }
    if let Some(id) = claude_session_from_user_id_parsed(parsed) {
        return Some(id);
    }
    let top = parsed.top();
    if top.valid_object && !top.has_metadata {
        return top
            .session_id
            .as_deref()
            .and_then(plausible_session_id)
            .or_else(|| top.conversation_id.as_deref().and_then(plausible_session_id))
            .or_else(|| top.prompt_cache_key.as_deref().and_then(plausible_session_id));
    }
    let value = parsed.dom()?;
    for ptr in [
        "/metadata/session_id",
        "/metadata/conversation_id",
        "/session_id",
        "/conversation_id",
        "/prompt_cache_key",
    ] {
        if let Some(id) = value
            .pointer(ptr)
            .and_then(Value::as_str)
            .and_then(plausible_session_id)
        {
            return Some(id);
        }
    }
    None
}

fn extract_content_text(val: &Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
        return None;
    }
    if let Some(arr) = val.as_array() {
        let mut buf = String::new();
        for item in arr {
            let piece = item
                .as_str()
                .or_else(|| item.get("text").and_then(Value::as_str))
                .or_else(|| item.get("content").and_then(Value::as_str));
            if let Some(t) = piece.map(str::trim).filter(|s| !s.is_empty()) {
                if !buf.is_empty() {
                    buf.push(' ');
                }
                buf.push_str(t);
                if buf.len() >= 512 {
                    break;
                }
            }
        }
        if !buf.is_empty() {
            return Some(buf);
        }
    }
    None
}

/// 从 Anthropic / OpenAI Chat / OpenAI Responses / Gemini 请求体提取首轮用户文本，用于同会话稳定归组。
fn first_turn_fingerprint_seed_parsed(parsed: &ParsedBody) -> Option<String> {
    let value = parsed.dom()?;
    // 1. OpenAI Chat & Anthropic Messages: `messages[]`
    if let Some(messages) = value.get("messages").and_then(Value::as_array) {
        for msg in messages {
            if msg.get("role").and_then(Value::as_str) == Some("user") {
                if let Some(text) = msg.get("content").and_then(extract_content_text) {
                    return Some(text);
                }
            }
        }
    }
    // 2. OpenAI Responses: `input`
    if let Some(input) = value.get("input") {
        if let Some(s) = input.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            return Some(s.to_string());
        }
        if let Some(arr) = input.as_array() {
            for item in arr {
                let role = item.get("role").and_then(Value::as_str);
                if matches!(role, Some("user") | None) {
                    if let Some(text) = item
                        .get("content")
                        .and_then(extract_content_text)
                        .or_else(|| extract_content_text(item))
                    {
                        return Some(text);
                    }
                }
            }
        }
    }
    // 3. Gemini native: `contents[]`
    if let Some(contents) = value.get("contents").and_then(Value::as_array) {
        for turn in contents {
            let role = turn.get("role").and_then(Value::as_str);
            if matches!(role, Some("user") | None) {
                if let Some(text) = turn.get("parts").and_then(extract_content_text) {
                    return Some(text);
                }
            }
        }
    }
    // 4. 兜底：无用户消息时按 system / instructions / model 归组，保证经过路由的请求仍可被观测
    value
        .get("system")
        .and_then(extract_content_text)
        .or_else(|| value.get("instructions").and_then(extract_content_text))
        .or_else(|| value.get("model").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
}

fn conversation_hash(platform: &str, seed: &str) -> String {
    use sha2::{Digest, Sha256};
    let normalized: String = seed.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(256).collect();
    let mut hasher = Sha256::new();
    hasher.update(b"jolu-gw-session-v1\0");
    hasher.update(platform.as_bytes());
    hasher.update(b"\0");
    hasher.update(normalized.as_bytes());
    let digest = format!("{:x}", hasher.finalize());
    format!("gw:{}", &digest[..12])
}

/// 面向模型路由活跃会话与上下文观察的统一会话归组：
/// - 优先沿用原生可校验会话 ID（Claude Code / Codex / OpenCode），与本地会话线程无缝关联；
/// - 其余全部内置/自定义 Agent 依次尝试显式会话头/字段、首轮对话指纹（`gw:<12hex>`），
///   让 WorkBuddy / ZCode / Gemini CLI / Antigravity / Kimi / Qoder / Pi / Pencil / DSH / Qwen 等
///   所有经网关请求都能稳定归组、展示上下文与观察历史。
pub(crate) fn routed_session_identity(
    agent: Option<&str>,
    headers: &HeaderMap,
    body: &[u8],
) -> Option<crate::gateway::activity::SessionRef> {
    let parsed = ParsedBody::from_bytes(Bytes::copy_from_slice(body));
    routed_session_identity_parsed(agent, headers, &parsed)
}

pub(crate) fn routed_session_identity_parsed(
    agent: Option<&str>,
    headers: &HeaderMap,
    parsed: &ParsedBody,
) -> Option<crate::gateway::activity::SessionRef> {
    if let Some(native) = session_identity_parsed(agent, headers, parsed) {
        return Some(native);
    }
    let platform = platform_of_agent(agent);
    if let Some(explicit) = explicit_routed_session_parsed(headers, parsed) {
        return Some(crate::gateway::activity::SessionRef {
            platform,
            session_id: format!("gw:{explicit}"),
        });
    }
    let seed = first_turn_fingerprint_seed_parsed(parsed)?;
    let session_id = conversation_hash(&platform, &seed);
    Some(crate::gateway::activity::SessionRef { platform, session_id })
}

/// Codex 伪装成 Claude Code 的纠正（magpie `codexForClaudeCode` 同款）。
fn codex_masquerading_as_claude(headers: &HeaderMap) -> bool {
    let has_codex_marker = headers.contains_key("x-codex-window-id")
        || headers.contains_key("x-codex-turn-metadata");
    if !has_codex_marker {
        return false;
    }
    ["user-agent", "originator"].iter().any(|name| {
        headers
            .get(*name)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim().to_ascii_lowercase().starts_with("claude code"))
            .unwrap_or(false)
    })
}

/// VS Code 的 Agents 窗口用 `vscode_agent_host` 名字跑 Codex。
fn hosted_codex(headers: &HeaderMap) -> bool {
    ["user-agent", "originator"].iter().any(|name| {
        headers
            .get(*name)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim().to_ascii_lowercase().starts_with("vscode_agent_host"))
            .unwrap_or(false)
    })
}

/// agent 识别结果：agent id + 识别依据 + 识别不出时的 UA 首段。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AgentIdentity {
    pub agent: Option<String>,
    pub identified_by: Option<&'static str>,
    pub unidentified_ua: Option<String>,
}

impl AgentIdentity {
    fn identified(agent: &str, by: &'static str) -> Self {
        Self { agent: Some(agent.into()), identified_by: Some(by), unidentified_ua: None }
    }
    fn unknown(ua: &str) -> Self {
        let first = ua.split(['/', ' ']).next().unwrap_or(ua);
        let truncated: String = first.chars().take(64).collect();
        Self { agent: None, identified_by: None, unidentified_ua: (!truncated.is_empty()).then_some(truncated) }
    }
}

/// 从调用方令牌 / 客户端头识别是哪个 agent（只用于路由流水与灵动岛，不做鉴权）。
pub(crate) fn agent_from_headers(headers: &HeaderMap) -> AgentIdentity {
    if codex_masquerading_as_claude(headers) {
        return AgentIdentity::identified("codex", "codex_marker");
    }
    if hosted_codex(headers) {
        return AgentIdentity::identified("codex", "vscode_agent_host");
    }
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.strip_prefix("Bearer ").unwrap_or(s).trim())
        .or_else(|| headers.get("x-api-key").and_then(|v| v.to_str().ok()).map(str::trim))
        .or_else(|| headers.get("x-goog-api-key").and_then(|v| v.to_str().ok()).map(str::trim));
    if let Some(raw_agent) = token
        .and_then(|token| token.strip_prefix("jolu-"))
        .and_then(|rest| rest.split('.').next())
    {
        if crate::gateway::wiring::agents().contains(&raw_agent) {
            return AgentIdentity::identified(raw_agent, "token");
        }
        if let Some(custom_slug) = raw_agent.strip_prefix("custom-").filter(|s| {
            !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        }) {
            return AgentIdentity::identified(custom_slug, "custom_token");
        }
    }
    if let Some(originator) = headers.get("originator").and_then(|v| v.to_str().ok()) {
        let originator = originator.to_ascii_lowercase();
        if originator.contains("codex") {
            return AgentIdentity::identified("codex", "originator");
        }
        if originator.contains("claude") {
            return AgentIdentity::identified("claude-code", "originator");
        }
        if originator.contains("gemini") {
            return AgentIdentity::identified("gemini", "originator");
        }
    }
    let ua = headers.get("user-agent").and_then(|v| v.to_str().ok()).unwrap_or_default();
    if ua.to_ascii_lowercase().contains("proxy_client=geminicli") {
        return AgentIdentity::identified("gemini", "ua");
    }
    if headers.contains_key("x-opencode-client") || headers.contains_key("x-opencode-session-id") {
        return AgentIdentity::identified("opencode", "ua");
    }
    let product = ua.split(['/', ' ']).next().unwrap_or("").trim().to_ascii_lowercase();
    if !product.is_empty() {
        for spec in crate::gateway::wiring_specs::SPECS {
            if spec.ua.iter().any(|prefix| product == *prefix) {
                return AgentIdentity::identified(spec.id, "ua");
            }
        }
    }
    AgentIdentity::unknown(ua)
}

/// 命名 Key 的拒绝 → 响应：状态按拒绝种类，只有限额拒绝带 Retry-After。
pub(super) fn refusal_response(refusal: &crate::gateway::access::RequestLimitRefusal) -> Response {
    let status = StatusCode::from_u16(refusal.status).unwrap_or(StatusCode::TOO_MANY_REQUESTS);
    match refusal.retry_after() {
        Some(seconds) => error_response_with_retry(status, &refusal.message, seconds as u64),
        None => error_response(status, &refusal.message),
    }
}

fn apply_middlewares_parsed(
    snap: &crate::gateway::runtime_state::GatewaySnapshot,
    mut parsed: ParsedBody,
) -> Result<ParsedBody, Response> {
    let middleware_list = &snap.middlewares;
    if !crate::gateway::middleware::has_active_request_middleware(middleware_list) {
        return Ok(parsed);
    }
    let mut body_value = parsed.dom().map(|v| (**v).clone());
    let outcome = body_value
        .as_mut()
        .map(|value| crate::gateway::middleware::apply_chain(middleware_list, value));
    if outcome.as_ref().is_some_and(|o| o.modified) {
        if let Some(value) = body_value {
            if let Ok(bytes) = serde_json::to_vec(&value) {
                parsed = ParsedBody::from_value(bytes.into(), value);
            }
        }
    }
    if let Some(outcome) = &outcome {
        if let Some(from) = &outcome.mapped_from {
            let to = parsed.extract_model().unwrap_or_default();
            eprintln!("[中间件] model-map：{from} → {to}");
        }
        for reason in &outcome.skipped {
            eprintln!("[中间件] 跳过：{reason}");
        }
        if let Some(reason) = &outcome.blocked {
            return Err(error_response(StatusCode::BAD_REQUEST, reason));
        }
    }
    Ok(parsed)
}

pub(super) async fn prepare(
    protocol: CallerProtocol,
    deps: &Arc<ProxyDeps>,
    headers: HeaderMap,
    body: Bytes,
    client_key: Option<String>,
) -> Result<PreparedRequest, Response> {
    let started = std::time::Instant::now();
    let body = crate::gateway::base64_input::standardize_body(body);
    let request_id = crate::gateway::activity::next_request_id();
    let request_uid = deps.request_uids.take(&deps.db);
    let identity = agent_from_headers(&headers);
    let agent = identity.agent.clone();

    let entry_label = match protocol {
        CallerProtocol::Anthropic => "messages",
        CallerProtocol::Chat => "chat",
        CallerProtocol::Responses => "responses",
    };
    let mut snap = deps.runtime_state.snapshot(&deps.db);
    let parsed = ParsedBody::from_bytes(body);
    let parsed = apply_middlewares_parsed(&snap, parsed)?;
    let Some(raw_model) = parsed.extract_model() else {
        return Err(error_response(StatusCode::BAD_REQUEST, missing_model_reason(parsed.as_bytes())));
    };
    let (model, inline_effort) = crate::gateway::model_name::strip_markers_and_effort(&raw_model);
    // 隐私脱敏在中间件之后、上下文采集与转发之前执行，既覆盖中间件注入内容，
    // 又保留原文供「全部候选均为本地免脱敏供应商」时按需切回。
    let mask_outcome = crate::gateway::mask::prepare_outcome_parsed(parsed, entry_label, agent.as_deref(), Some(&model))?;
    let plain_parsed = mask_outcome.plain;
    let parsed = mask_outcome.masked;
    let mask_report = mask_outcome.report;

    if let Some(name) = client_key.as_deref() {
        if let Some(refusal) = snap.check_client_key_limit_for(
            name,
            chrono::Local::now(),
            Some(&model),
            true,
        ) {
            return Err(refusal_response(&refusal));
        }
    }

    let cap = client_key.as_deref().and_then(|name| snap.client_key_concurrency(name));
    let slot = match client_key.as_deref() {
        Some(name) => crate::gateway::key_slots::acquire(name, cap).await,
        None => None,
    };
    if client_key.is_some() {
        // 等并发槽期间前序请求可能刚完成结算并推进快照代次，这里重取最新快照再预扣，避免并发排队必中 503。
        snap = deps.runtime_state.snapshot(&deps.db);
    }

    let routed: crate::gateway::budget::Routed = Default::default();
    let allowed_accounts = client_key.as_deref().and_then(|name| snap.client_key_accounts(name));
    let reservation = match client_key.as_deref() {
        Some(name) => {
            let estimate = crate::gateway::budget::estimate_parsed(&parsed);
            match crate::gateway::budget::reserve_from_snapshot(
                &snap,
                name,
                estimate,
                chrono::Local::now(),
                routed.clone(),
            ) {
                Ok(reservation) => reservation,
                Err(refusal) => return Err(refusal_response(&refusal)),
            }
        }
        None => None,
    };

    let session_ref = routed_session_identity_parsed(agent.as_deref(), &headers, &parsed);
    crate::gateway::header_probe::record(
        agent.as_deref(),
        &headers,
        parsed.as_bytes(),
        session_ref.as_ref().map(|s| (s.platform.as_str(), s.session_id.as_str())),
    );
    let capture = session_ref.as_ref().map(|s| {
        crate::gateway::context::capture::Capture::start_parsed(
            deps.db.clone(),
            crate::gateway::context::Protocol::of_caller(protocol),
            parsed.clone(),
            &s.platform,
            &s.session_id,
            request_id,
            request_uid,
        )
    });

    let session = session_key_parsed(protocol, &headers, &parsed, &model);
    let meta = RouteMeta {
        request_uid,
        session: session_ref,
        agent,
        identified_by: identity.identified_by,
        unidentified_ua: identity.unidentified_ua,
        requested_model: model.clone(),
        connection_id: None,
        client_key,
        decision: None,
        masked_count: 0,
        warned_count: 0,
        mask_record_id: None,
    };

    Ok(PreparedRequest {
        started,
        protocol,
        entry_label,
        headers,
        plain_parsed,
        parsed,
        mask_report,
        model,
        inline_effort,
        session,
        request_id,
        meta,
        allowed_accounts,
        routed,
        capture,
        reservation,
        budget_db: deps.db.clone(),
        slot,
        snap,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn prepare_refreshes_snapshot_after_waiting_for_concurrency_slot() {
        let deps = crate::proxy::test_support::bare_deps();
        {
            let conn = deps.db.lock().unwrap();
            crate::gateway::budget::init(&conn).unwrap();
            crate::gateway::access::client_key_issue(
                &conn,
                "k-ingress-wait",
                None,
                None,
                None,
                None,
                false,
            )
            .unwrap();
            crate::gateway::access::client_key_set_concurrency(&conn, "k-ingress-wait", Some(1))
                .unwrap();
        }
        deps.runtime_state.warm(&deps.db);

        let held = crate::gateway::key_slots::acquire("k-ingress-wait", Some(1)).await;
        assert!(held.is_some());

        let deps_clone = deps.clone();
        let handle = tokio::spawn(async move {
            prepare(
                CallerProtocol::Chat,
                &deps_clone,
                HeaderMap::new(),
                Bytes::from_static(br#"{"model":"claude/m","messages":[]}"#),
                Some("k-ingress-wait".into()),
            )
            .await
        });

        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        crate::gateway::runtime_state::invalidate_global();
        drop(held);

        let prepared = match handle.await.unwrap() {
            Ok(prepared) => prepared,
            Err(resp) => panic!("等待并发槽后应刷新快照放行，实际返回状态：{}", resp.status()),
        };
        assert!(prepared.reservation.is_some());
        assert!(prepared.slot.is_some());
        drop(prepared);
    }
}
