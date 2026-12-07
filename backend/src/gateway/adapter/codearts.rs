//! 华为云码道（CodeArts Agent）订阅账号网关转发适配器（OpenAI Chat Completions + SDK-HMAC-SHA256 签名）。
//!
//! 协议参考 MIT 开源插件 `magpie-community/plugins`（`packages/codearts/index.mjs`）：
//! - 入口接受标准 OpenAI Chat Completions 请求体（Anthropic / Responses 均由 `registry` 经 `codec` 互转）；
//! - 每账号并发上限 3 个会话（`tokio::sync::Semaphore`），并保持跨进程稳定的 `x-ot-session-id`；
//! - 上游一律以 `stream: true` 发送（CodeArts 仅对流式响应计费），调用方要 JSON 时自动折叠 SSE；
//! - 自动处理每日免费模型 `maas_type: benefit`、401/过期签名一次性刷新、429 排队轮询、
//!   `TM.00001041` 并发退避、WAF 403 `TM.00000001` 转 503、内容审核转 400 及超长 MCP 工具名还原。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use futures_util::StreamExt;
use serde_json::json;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::auth::browser::codearts::{
    self, account_session_ids, random_hex, sign_for_station, station_for, RefreshErr, Session,
    CHAT_USER_AGENT, INBAND_REFRESH_MS,
};
use crate::gateway::adapter::codearts_body::{
    classify_head, embedded_error_status, error_code_of, error_message_of, fold_sse_to_completion,
    is_body_too_large, is_content_refused, is_not_multimodal, is_over_inferhub_limit,
    is_stale_credential, prepare_chat_body, restore_tool_names_in_sse_line, HeadVerdict,
    GATEWAY_REFUSED, MAX_SIGNED_BODY, SESSION_LIMIT_ERROR, SSE_PEEK_LIMIT,
};
use crate::gateway::route::PoolEntry;
use crate::gateway::wire::{error_response, CallerProtocol};
use crate::provider_browser_auth::{self, Credential};
use crate::proxy::ProxyDeps;
use crate::quota::vendors::codearts::{builtin_model_ids, ensure_benefit_claimed, BENEFIT_MODEL_FALLBACK};

const ACCOUNT_MAX_INFLIGHT: usize = 3;
const SESSION_RETRY_DELAYS_MS: &[u64] = &[2_000, 4_000, 6_000, 8_000, 10_000];
const SESSION_RETRY_BUDGET_MS: u128 = 150_000;
const QUEUE_BUDGET_MS: u128 = 300_000;

struct AccountRuntime {
    gate: Arc<Semaphore>,
    benefit_models: Option<HashSet<String>>,
    no_benefit: HashSet<String>,
}

static ACCOUNT_RUNTIME: LazyLock<Mutex<HashMap<String, Arc<Mutex<AccountRuntime>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn runtime_for(connection_id: &str) -> Arc<Mutex<AccountRuntime>> {
    let mut map = ACCOUNT_RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    map.entry(connection_id.to_string())
        .or_insert_with(|| {
            Arc::new(Mutex::new(AccountRuntime {
                gate: Arc::new(Semaphore::new(ACCOUNT_MAX_INFLIGHT)),
                benefit_models: None,
                no_benefit: HashSet::new(),
            }))
        })
        .clone()
}

fn is_benefit_model(connection_id: &str, model: &str) -> bool {
    let rt = runtime_for(connection_id);
    let Ok(guard) = rt.lock() else { return false };
    if guard.no_benefit.contains(model) {
        return false;
    }
    match &guard.benefit_models {
        Some(set) => set.contains(model),
        None => BENEFIT_MODEL_FALLBACK.contains(&model),
    }
}

fn mark_no_benefit(connection_id: &str, model: &str) {
    let rt = runtime_for(connection_id);
    if let Ok(mut guard) = rt.lock() {
        guard.no_benefit.insert(model.to_string());
    };
}

fn store_benefit_models(connection_id: &str, ids: Vec<String>) {
    let rt = runtime_for(connection_id);
    if let Ok(mut guard) = rt.lock() {
        guard.benefit_models = Some(ids.into_iter().collect());
    };
}

pub(crate) fn bound(conn: &rusqlite::Connection, id: &str) -> Result<(String, String, Session), String> {
    let secret = crate::gateway::subscription::ConnectionSecretStore::auth_secret(
        conn,
        id,
        "codearts",
        "所选华为云码道账号缺少有效授权，请重新登录",
    )?;
    let Credential::Codearts { edition, session } = provider_browser_auth::load(id, "codearts", &secret)? else {
        return Err("华为云码道授权类型不匹配".into());
    };
    if session.access_key_id.trim().is_empty()
        || session.secret_access_key.trim().is_empty()
        || session.security_token.trim().is_empty()
    {
        return Err("华为云码道临时凭据不完整，请重新登录".into());
    }
    Ok((secret, edition, session))
}

async fn renew_and_persist(
    deps: &Arc<ProxyDeps>,
    connection_id: &str,
    force: bool,
) -> Result<(String, Session), (StatusCode, String)> {
    let _guard = crate::gateway::subscription::lock(connection_id).await;
    let loaded = {
        let Ok(conn) = deps.db.lock() else {
            return Err((StatusCode::INTERNAL_SERVER_ERROR, "无法访问连接数据库".into()));
        };
        bound(&conn, connection_id)
    };
    let (sealed, edition, session) = loaded.map_err(|e| (StatusCode::UNAUTHORIZED, e))?;
    let now_ms = chrono::Utc::now().timestamp_millis();
    if !force && session.expires_at_ms > 0 && now_ms < session.expires_at_ms - INBAND_REFRESH_MS {
        return Ok((edition, session));
    }
    let to_refresh = session.clone();
    let refreshed = tokio::task::spawn_blocking(move || codearts::refresh_session(&to_refresh))
        .await
        .map_err(|_| (StatusCode::BAD_GATEWAY, "刷新华为云码道会话异常".to_string()))?;
    match refreshed {
        Ok(next) => {
            if let Ok(conn) = deps.db.lock() {
                let _ = provider_browser_auth::refresh_bound_sealed(
                    &conn,
                    connection_id,
                    "codearts",
                    &sealed,
                    &Credential::Codearts {
                        edition: edition.clone(),
                        session: next.clone(),
                    },
                );
            }
            Ok((edition, next))
        }
        Err(RefreshErr::Permanent(msg)) => Err((StatusCode::UNAUTHORIZED, msg)),
        Err(RefreshErr::Transient(msg)) => {
            if !force {
                Ok((edition, session))
            } else {
                Err((StatusCode::SERVICE_UNAVAILABLE, format!("临时凭据续期暂未成功：{msg}")))
            }
        }
    }
}

pub(crate) async fn models(deps: &Arc<ProxyDeps>, connection_id: &str) -> Result<Vec<String>, String> {
    let (_, session) = renew_and_persist(deps, connection_id, false)
        .await
        .map_err(|(_, m)| m)?;
    let cid = connection_id.to_string();
    let fetched = tokio::task::spawn_blocking(move || crate::codearts_quota::fetch_models_for_session(&session))
        .await
        .map_err(|e| e.to_string())?;
    match fetched {
        Ok((list, benefit)) => {
            store_benefit_models(&cid, benefit);
            Ok(list)
        }
        Err(_) => Ok(builtin_model_ids()),
    }
}

fn json_error_response(status: StatusCode, code: Option<&str>, message: &str, typ: &str) -> Response {
    let body = json!({
        "error": {
            "message": match code {
                Some(c) if !c.is_empty() => format!("{message} ({c})"),
                _ => message.to_string(),
            },
            "type": typ,
            "code": code.filter(|c| !c.is_empty()),
        }
    });
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap_or_else(|_| error_response(status, message))
}

async fn wait_in_trace_queue(
    client: &reqwest::Client,
    session: &Session,
    session_id: &str,
    trace_id: &str,
    initial_retry_after: u64,
    deadline: Instant,
) -> bool {
    let station = station_for(&session.edition);
    let url = format!("{}/api/v1/concurrency/trace-queues/{trace_id}", station.snap);
    let mut retry_after = initial_retry_after.max(1);
    let mut failures = 0u32;

    let leave = |c: reqwest::Client, s: Session, sid: String, u: String| async move {
        if let Ok(signed) = sign_for_station(&s, "DELETE", &u, &[], &[]) {
            let mut req = c.delete(&u).header("x-ot-session-id", sid).timeout(Duration::from_secs(10));
            for (k, v) in signed {
                req = req.header(&k, &v);
            }
            let _ = req.send().await;
        }
    };

    loop {
        let wait = Duration::from_secs(retry_after);
        if Instant::now() + wait > deadline {
            leave(client.clone(), session.clone(), session_id.to_string(), url).await;
            return false;
        }
        tokio::time::sleep(wait).await;
        let Ok(signed) = sign_for_station(session, "GET", &url, &[], &[]) else {
            return false;
        };
        let mut req = client
            .get(&url)
            .header("x-ot-session-id", session_id)
            .timeout(Duration::from_secs(20));
        for (k, v) in signed {
            req = req.header(&k, &v);
        }
        let resp = match req.send().await {
            Ok(r) => r,
            Err(_) => {
                failures += 1;
                if failures >= 3 {
                    leave(client.clone(), session.clone(), session_id.to_string(), url).await;
                    return false;
                }
                continue;
            }
        };
        let text = resp.text().await.unwrap_or_default();
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
        match parsed.get("status").and_then(serde_json::Value::as_str).unwrap_or("queued") {
            "promoted" => return true,
            "not_found" | "error" => return false,
            _ => {
                if let Some(ra) = parsed.get("retry_after").and_then(serde_json::Value::as_u64) {
                    if ra > 0 {
                        retry_after = ra;
                    }
                }
            }
        }
    }
}

struct CodeartsTimedStream<S> {
    head_chunks: std::collections::VecDeque<Bytes>,
    inner: S,
    tool_names: Option<HashMap<String, String>>,
    pending_line: String,
    deps: Arc<ProxyDeps>,
    connection_id: String,
    model: String,
    started: Instant,
    status: i64,
    first_byte_ms: Option<i64>,
    head_sample: Vec<u8>,
    settled: bool,
    _permit: OwnedSemaphorePermit,
}

impl<S> CodeartsTimedStream<S> {
    fn rewrite_bytes(&mut self, bytes: Bytes) -> Bytes {
        let Some(names) = self.tool_names.as_ref() else {
            return bytes;
        };
        let text = String::from_utf8_lossy(&bytes);
        self.pending_line.push_str(&text);
        let Some(cut) = self.pending_line.rfind('\n') else {
            return Bytes::new();
        };
        let whole = self.pending_line[..cut].to_string();
        self.pending_line = self.pending_line[cut + 1..].to_string();
        let mut out = String::with_capacity(whole.len() + 1);
        for (i, line) in whole.split('\n').enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&restore_tool_names_in_sse_line(line, names));
        }
        out.push('\n');
        Bytes::from(out)
    }

    fn flush_pending(&mut self) -> Option<Bytes> {
        if self.pending_line.is_empty() {
            return None;
        }
        let rest = std::mem::take(&mut self.pending_line);
        let out = match self.tool_names.as_ref() {
            Some(names) => restore_tool_names_in_sse_line(&rest, names),
            None => rest,
        };
        Some(Bytes::from(out))
    }

    fn settle(&mut self) {
        if self.settled {
            return;
        }
        self.settled = true;
        crate::gateway::adapter::settle_gateway_timing_with_model(
            &self.deps,
            &self.connection_id,
            "codearts",
            Some(&self.model),
            &self.head_sample,
            self.first_byte_ms,
            self.started.elapsed().as_millis() as i64,
            self.status,
        );
    }
}

impl<S> Drop for CodeartsTimedStream<S> {
    fn drop(&mut self) {
        self.settle();
    }
}

impl<S> futures_util::Stream for CodeartsTimedStream<S>
where
    S: futures_util::Stream<Item = Result<Bytes, reqwest::Error>> + Unpin,
{
    type Item = Result<Bytes, reqwest::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let this = &mut *self;
        while let Some(chunk) = this.head_chunks.pop_front() {
            if this.first_byte_ms.is_none() {
                this.first_byte_ms = Some(this.started.elapsed().as_millis() as i64);
            }
            if this.head_sample.len() < crate::proxy::HEAD_CAP {
                let room = crate::proxy::HEAD_CAP - this.head_sample.len();
                this.head_sample.extend_from_slice(&chunk[..chunk.len().min(room)]);
            }
            let out = this.rewrite_bytes(chunk);
            if !out.is_empty() {
                return std::task::Poll::Ready(Some(Ok(out)));
            }
        }
        loop {
            match std::pin::Pin::new(&mut this.inner).poll_next(cx) {
                std::task::Poll::Ready(Some(Ok(bytes))) => {
                    if this.first_byte_ms.is_none() {
                        this.first_byte_ms = Some(this.started.elapsed().as_millis() as i64);
                    }
                    if this.head_sample.len() < crate::proxy::HEAD_CAP {
                        let room = crate::proxy::HEAD_CAP - this.head_sample.len();
                        this.head_sample.extend_from_slice(&bytes[..bytes.len().min(room)]);
                    }
                    let out = this.rewrite_bytes(bytes);
                    if !out.is_empty() {
                        return std::task::Poll::Ready(Some(Ok(out)));
                    }
                }
                std::task::Poll::Ready(Some(Err(e))) => {
                    this.settle();
                    return std::task::Poll::Ready(Some(Err(e)));
                }
                std::task::Poll::Ready(None) => {
                    if let Some(tail) = this.flush_pending() {
                        return std::task::Poll::Ready(Some(Ok(tail)));
                    }
                    this.settle();
                    return std::task::Poll::Ready(None);
                }
                std::task::Poll::Pending => return std::task::Poll::Pending,
            }
        }
    }
}

async fn send_signed_chat(
    client: &reqwest::Client,
    session: &Session,
    url: &str,
    payload: &[u8],
    use_benefit: bool,
) -> Result<reqwest::Response, String> {
    let extra: &[(&str, &str)] = if use_benefit { &[("maas_type", "benefit")] } else { &[] };
    let signed = sign_for_station(session, "POST", url, payload, extra)?;
    let (session_id, chat_id) = account_session_ids(session);
    let mut headers = HeaderMap::new();
    for (k, v) in signed {
        if let (Ok(name), Ok(val)) = (
            axum::http::header::HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(&v),
        ) {
            headers.insert(name, val);
        }
    }
    let trace_id = random_hex(16).unwrap_or_else(|_| "0000000000000000".into());
    let span_id = random_hex(8).unwrap_or_else(|_| "00000000".into());
    let snap_trace = random_hex(16).unwrap_or_else(|_| "0000000000000000".into());
    for (k, v) in [
        ("chat-id", chat_id.as_str()),
        ("session-id", session_id.as_str()),
        ("x-ot-session-id", session_id.as_str()),
        ("user-session-id", session_id.as_str()),
        ("x-ot-parent-session-id", ""),
        ("x-ot-trace-id", trace_id.as_str()),
        ("x-ot-span-id", span_id.as_str()),
        ("x-snap-traceid", snap_trace.as_str()),
        ("lang", "en"),
        ("user-agent", CHAT_USER_AGENT),
    ] {
        if let (Ok(name), Ok(val)) = (
            axum::http::header::HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            headers.insert(name, val);
        }
    }
    client
        .post(url)
        .headers(headers)
        .body(payload.to_vec())
        .send()
        .await
        .map_err(|e| format!("华为云码道上游不可达：{e}"))
}

enum AttemptResult {
    Retry,
    Return(Response),
}

struct ForwardState {
    session: Session,
    prepared: crate::gateway::adapter::codearts_body::PreparedChat,
    payload: Vec<u8>,
    use_benefit: bool,
    renewed: bool,
    claim_tried: bool,
    queue_deadline: Option<Instant>,
    started: Instant,
}

async fn handle_200_stream(
    deps: Arc<ProxyDeps>,
    entry: &PoolEntry,
    upstream: reqwest::Response,
    permit: OwnedSemaphorePermit,
    state: &mut ForwardState,
    attempt: usize,
) -> (Option<OwnedSemaphorePermit>, AttemptResult) {
    let status = upstream.status();
    let resp_headers = upstream.headers().clone();
    let mut stream = upstream.bytes_stream();
    let mut head_chunks = std::collections::VecDeque::new();
    let mut head_text = String::new();
    let mut embedded_code: Option<String> = None;

    loop {
        let done = head_text.len() >= SSE_PEEK_LIMIT;
        match classify_head(&head_text, done) {
            HeadVerdict::Answer => break,
            HeadVerdict::Error(code) => {
                embedded_code = Some(code);
                break;
            }
            HeadVerdict::NeedMore => match stream.next().await {
                Some(Ok(chunk)) => {
                    head_text.push_str(&String::from_utf8_lossy(&chunk));
                    head_chunks.push_back(chunk);
                }
                Some(Err(_)) | None => {
                    if let HeadVerdict::Error(code) = classify_head(&head_text, true) {
                        embedded_code = Some(code);
                    }
                    break;
                }
            },
        }
    }

    if embedded_code.is_none() {
        if state.prepared.fold {
            while let Some(Ok(chunk)) = stream.next().await {
                head_text.push_str(&String::from_utf8_lossy(&chunk));
            }
            let first_ms = Some(state.started.elapsed().as_millis() as i64);
            let resp = match fold_sse_to_completion(
                &head_text,
                &state.prepared.model,
                state.prepared.tool_names.as_ref(),
            ) {
                Ok(val) => {
                    let bytes = serde_json::to_vec(&val).unwrap_or_default();
                    crate::gateway::adapter::settle_gateway_timing_with_model(
                        &deps,
                        &entry.connection_id,
                        "codearts",
                        Some(&state.prepared.model),
                        &bytes[..bytes.len().min(crate::proxy::HEAD_CAP)],
                        first_ms,
                        state.started.elapsed().as_millis() as i64,
                        200,
                    );
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/json")
                        .header("x-jolu-gateway", entry.slug.as_str())
                        .body(Body::from(bytes))
                        .unwrap_or_else(|_| error_response(StatusCode::BAD_GATEWAY, "构造码道响应失败"))
                }
                Err((st, code, msg)) => json_error_response(
                    StatusCode::from_u16(st).unwrap_or(StatusCode::BAD_GATEWAY),
                    code.as_deref(),
                    &msg,
                    if st == 429 { "rate_limit_exceeded" } else { "upstream_error" },
                ),
            };
            return (Some(permit), AttemptResult::Return(resp));
        }

        let mut out_headers = HeaderMap::new();
        for (name, value) in &resp_headers {
            let lower = name.as_str().to_ascii_lowercase();
            if matches!(lower.as_str(), "connection" | "transfer-encoding" | "keep-alive" | "content-length" | "content-encoding") {
                continue;
            }
            out_headers.insert(name.clone(), value.clone());
        }
        let mut builder = Response::builder().status(status);
        if let Some(slot) = builder.headers_mut() {
            *slot = out_headers;
        }
        let resp = builder
            .header("x-jolu-gateway", entry.slug.as_str())
            .body(Body::from_stream(CodeartsTimedStream {
                head_chunks,
                inner: stream,
                tool_names: state.prepared.tool_names.clone(),
                pending_line: String::new(),
                deps,
                connection_id: entry.connection_id.clone(),
                model: state.prepared.model.clone(),
                started: state.started,
                status: status.as_u16() as i64,
                first_byte_ms: None,
                head_sample: Vec::new(),
                settled: false,
                _permit: permit,
            }))
            .unwrap_or_else(|_| error_response(StatusCode::BAD_GATEWAY, "构造码道流响应失败"));
        return (None, AttemptResult::Return(resp));
    }

    let code = embedded_code.unwrap_or_default();
    if is_over_inferhub_limit(state.payload.len(), &head_text) {
        let mb = state.payload.len() as f64 / (1024.0 * 1024.0);
        return (
            Some(permit),
            AttemptResult::Return(json_error_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                Some(&code),
                &format!("CodeArts 网关单次对话上限约 10 MB，本次请求有 {mb:.1} MB，请压缩上下文后重试"),
                "invalid_request_error",
            )),
        );
    }
    if is_content_refused(&head_text) {
        let msg = error_message_of(&head_text).unwrap_or_else(|| "CodeArts 拒绝了本次提问内容".into());
        return (Some(permit), AttemptResult::Return(json_error_response(StatusCode::BAD_REQUEST, Some(&code), &msg, "content_filter")));
    }
    if state.use_benefit && head_text.contains("InferHub.APIG.0101.404") {
        mark_no_benefit(&entry.connection_id, &state.prepared.model);
        state.use_benefit = false;
        return (Some(permit), AttemptResult::Retry);
    }
    if state.use_benefit && (head_text.contains("InferHub.4004.200") || head_text.contains("InferHub.4005.200") || head_text.contains("benefit not found")) {
        if !state.claim_tried {
            state.claim_tried = true;
            let s_clone = state.session.clone();
            if tokio::task::spawn_blocking(move || ensure_benefit_claimed(&s_clone)).await.unwrap_or(false) {
                return (Some(permit), AttemptResult::Retry);
            }
        }
        mark_no_benefit(&entry.connection_id, &state.prepared.model);
        state.use_benefit = false;
        return (Some(permit), AttemptResult::Retry);
    }
    if code == SESSION_LIMIT_ERROR || head_text.contains(SESSION_LIMIT_ERROR) {
        let wait_ms = SESSION_RETRY_DELAYS_MS[attempt.min(SESSION_RETRY_DELAYS_MS.len() - 1)];
        if state.started.elapsed().as_millis() + wait_ms as u128 <= SESSION_RETRY_BUDGET_MS {
            tokio::time::sleep(Duration::from_millis(wait_ms)).await;
            return (Some(permit), AttemptResult::Retry);
        }
        let msg = error_message_of(&head_text).unwrap_or_else(|| "并发会话数已达上限，请稍后再试".into());
        return (Some(permit), AttemptResult::Return(json_error_response(StatusCode::TOO_MANY_REQUESTS, Some(SESSION_LIMIT_ERROR), &msg, "rate_limit_exceeded")));
    }
    let st = embedded_error_status(&code);
    let msg = error_message_of(&head_text).unwrap_or_else(|| "华为云码道返回了流内错误".into());
    (
        Some(permit),
        AttemptResult::Return(json_error_response(
            StatusCode::from_u16(st).unwrap_or(StatusCode::BAD_GATEWAY),
            Some(&code),
            &msg,
            if st == 429 { "rate_limit_exceeded" } else { "upstream_error" },
        )),
    )
}

async fn handle_non_200(
    deps: &Arc<ProxyDeps>,
    entry: &PoolEntry,
    status: StatusCode,
    text: String,
    state: &mut ForwardState,
    attempt: usize,
) -> AttemptResult {
    let code = error_code_of(&text).unwrap_or_default();
    if is_body_too_large(&text) {
        let mb = state.payload.len() as f64 / (1024.0 * 1024.0);
        return AttemptResult::Return(json_error_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            Some(&code),
            &format!("CodeArts 网关只接受 12 MB 以内的请求，本次请求有 {mb:.1} MB"),
            "invalid_request_error",
        ));
    }
    if is_over_inferhub_limit(state.payload.len(), &text) {
        let mb = state.payload.len() as f64 / (1024.0 * 1024.0);
        return AttemptResult::Return(json_error_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            Some(&code),
            &format!("CodeArts 网关单次对话上限约 10 MB，本次请求有 {mb:.1} MB"),
            "invalid_request_error",
        ));
    }
    if is_content_refused(&text) {
        let msg = error_message_of(&text).unwrap_or_else(|| "CodeArts 拒绝了本次提问内容".into());
        return AttemptResult::Return(json_error_response(StatusCode::BAD_REQUEST, Some(&code), &msg, "content_filter"));
    }
    if status == StatusCode::UNAUTHORIZED || is_stale_credential(&text) {
        if !state.renewed {
            state.renewed = true;
            return match renew_and_persist(deps, &entry.connection_id, true).await {
                Ok((_, next)) => {
                    state.session = next;
                    AttemptResult::Retry
                }
                Err((st, msg)) => AttemptResult::Return(error_response(st, &msg)),
            };
        }
        return AttemptResult::Return(error_response(StatusCode::UNAUTHORIZED, "华为云码道登录已过期，请重新授权"));
    }
    if status == StatusCode::FORBIDDEN && code == GATEWAY_REFUSED {
        let msg = error_message_of(&text).unwrap_or_else(|| "网络繁忙，请稍后重试".into());
        return AttemptResult::Return(json_error_response(StatusCode::SERVICE_UNAVAILABLE, Some(GATEWAY_REFUSED), &msg, "upstream_error"));
    }
    if status == StatusCode::BAD_REQUEST && state.prepared.injected_thinking && text.to_ascii_lowercase().contains("thinking") {
        state.prepared.injected_thinking = false;
        if let Some(obj) = state.prepared.body.as_object_mut() {
            obj.remove("thinking");
        }
        state.payload = serde_json::to_vec(&state.prepared.body).unwrap_or_else(|_| state.payload.clone());
        return AttemptResult::Retry;
    }
    if status == StatusCode::BAD_REQUEST && state.prepared.injected_tool_stream && text.to_ascii_lowercase().contains("tool_stream") {
        state.prepared.injected_tool_stream = false;
        if let Some(obj) = state.prepared.body.as_object_mut() {
            obj.remove("tool_stream");
        }
        state.payload = serde_json::to_vec(&state.prepared.body).unwrap_or_else(|_| state.payload.clone());
        return AttemptResult::Retry;
    }
    if code == SESSION_LIMIT_ERROR || text.contains(SESSION_LIMIT_ERROR) {
        let wait_ms = SESSION_RETRY_DELAYS_MS[attempt.min(SESSION_RETRY_DELAYS_MS.len() - 1)];
        if state.started.elapsed().as_millis() + wait_ms as u128 <= SESSION_RETRY_BUDGET_MS {
            tokio::time::sleep(Duration::from_millis(wait_ms)).await;
            return AttemptResult::Retry;
        }
        let msg = error_message_of(&text).unwrap_or_else(|| "并发会话数已达上限，请稍后再试".into());
        return AttemptResult::Return(json_error_response(StatusCode::TOO_MANY_REQUESTS, Some(SESSION_LIMIT_ERROR), &msg, "rate_limit_exceeded"));
    }
    if is_not_multimodal(&text) {
        let msg = error_message_of(&text).unwrap_or_else(|| "所选 CodeArts 模型不支持图片输入".into());
        return AttemptResult::Return(json_error_response(StatusCode::BAD_REQUEST, Some(&code), &msg, "invalid_request_error"));
    }
    AttemptResult::Return(
        Response::builder()
            .status(status)
            .header("content-type", "application/json")
            .body(Body::from(text))
            .unwrap_or_else(|_| error_response(status, "华为云码道上游返回错误")),
    )
}

pub(crate) async fn forward(
    deps: Arc<ProxyDeps>,
    entry: &PoolEntry,
    _protocol: CallerProtocol,
    body: Bytes,
) -> Response {
    let started = Instant::now();
    let (edition, session) = match renew_and_persist(&deps, &entry.connection_id, false).await {
        Ok(pair) => pair,
        Err((status, msg)) => return error_response(status, &msg),
    };
    let prepared = match prepare_chat_body(&body, &edition) {
        Ok(p) => p,
        Err(msg) => return error_response(StatusCode::BAD_REQUEST, &msg),
    };
    let payload = serde_json::to_vec(&prepared.body).unwrap_or_else(|_| body.to_vec());
    if payload.len() > MAX_SIGNED_BODY {
        let mb = payload.len() as f64 / (1024.0 * 1024.0);
        return json_error_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            None,
            &format!("CodeArts 网关只接受 12 MB 以内的请求，本次请求有 {mb:.1} MB，请压缩上下文或移除大图后重试"),
            "invalid_request_error",
        );
    }

    let sem = runtime_for(&entry.connection_id)
        .lock()
        .map(|g| g.gate.clone())
        .unwrap_or_else(|_| Arc::new(Semaphore::new(ACCOUNT_MAX_INFLIGHT)));
    let Ok(mut permit_opt) = sem.acquire_owned().await.map(Some) else {
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "并发控制器不可用");
    };

    let station = station_for(&edition);
    let url = format!("{}/api/v2/chat/completions", station.snap);
    let use_benefit = station.opengw.is_some() && is_benefit_model(&entry.connection_id, &prepared.model);
    let mut state = ForwardState {
        session,
        prepared,
        payload,
        use_benefit,
        renewed: false,
        claim_tried: false,
        queue_deadline: None,
        started,
    };

    for attempt in 0usize.. {
        let upstream = match send_signed_chat(&deps.client, &state.session, &url, &state.payload, state.use_benefit).await {
            Ok(r) => r,
            Err(msg) => return error_response(StatusCode::BAD_GATEWAY, &msg),
        };
        let status = upstream.status();
        crate::gateway::adapter::record_upstream_signal(&deps, entry, &upstream);

        if status == StatusCode::TOO_MANY_REQUESTS {
            let queued = upstream
                .headers()
                .get("queue-status")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.eq_ignore_ascii_case("queued"));
            if queued {
                if let Some(tid) = upstream.headers().get("trace-id").and_then(|v| v.to_str().ok()).map(str::to_string) {
                    let ra = upstream
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(5);
                    drop(upstream);
                    let dl = *state.queue_deadline.get_or_insert_with(|| Instant::now() + Duration::from_millis(QUEUE_BUDGET_MS as u64));
                    let (sid, _) = account_session_ids(&state.session);
                    if wait_in_trace_queue(&deps.client, &state.session, &sid, &tid, ra, dl).await {
                        continue;
                    }
                    return json_error_response(
                        StatusCode::TOO_MANY_REQUESTS,
                        None,
                        "华为云码道排队等待超时或已被移出队列，请稍后再试",
                        "rate_limit_exceeded",
                    );
                }
            }
        }

        if status.is_success() {
            let Some(permit) = permit_opt.take() else {
                return error_response(StatusCode::INTERNAL_SERVER_ERROR, "并发许可状态异常");
            };
            let (returned_permit, outcome) =
                handle_200_stream(deps.clone(), entry, upstream, permit, &mut state, attempt).await;
            permit_opt = returned_permit;
            match outcome {
                AttemptResult::Retry => continue,
                AttemptResult::Return(resp) => return resp,
            }
        }

        let text = upstream.text().await.unwrap_or_default();
        match handle_non_200(&deps, entry, status, text, &mut state, attempt).await {
            AttemptResult::Retry => continue,
            AttemptResult::Return(resp) => return resp,
        }
    }
    error_response(StatusCode::BAD_GATEWAY, "华为云码道转发重试已耗尽")
}
