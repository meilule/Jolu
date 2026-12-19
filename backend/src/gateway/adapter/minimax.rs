//! MiniMax Code 订阅账号网关转发适配器（原生 Anthropic Messages 协议）。
//!
//! 协议参考 MIT 开源插件 `magpie-community/plugins`（`packages/minimax/index.mjs`）：
//! - 上游接口：`POST {site.llm}/mavis/api/v1/llm/v1/messages`（原生 Anthropic Messages）；
//! - 鉴权头：`Authorization: Bearer <access>` + `x-api-key: sk-xxx` + `User-Agent: MiniMaxAgent` +
//!   `X-Mavis-Agent-Id: main` + `X-Mavis-Timezone-Offset` + `X-Mavis-Session-Id` + `accept-encoding: identity`；
//! - 模型列表：`GET {site.llm}/mavis/api/v1/models?region={region}&buildEnv=prod`，失败回落内置列表；
//! - 遇到 401 自动串行刷新一次性 Refresh Token 并写回库中重试一次；
//! - 遇到 402/403 且命中额度不足关键词时归一为 429，触发模型池故障转移。

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use serde_json::Value;

use crate::auth::browser::minimax::{self, site_for, Session, EARLY_REFRESH_MS};
use crate::gateway::route::PoolEntry;
use crate::gateway::wire::{codec, error_response, CallerProtocol};
use crate::provider_browser_auth::{self, Credential};
use crate::proxy::ProxyDeps;

const FALLBACK_MODELS: &[&str] = &[
    "MiniMax-M4",
    "MiniMax-M4-Highspeed",
    "MiniMax-M3.1-Flash-Preview",
    "MiniMax-M3",
    "MiniMax-M2.7",
    "MiniMax-M2.7-highspeed",
];

pub(crate) fn bound(conn: &rusqlite::Connection, id: &str) -> Result<(String, String, Session), String> {
    let secret = crate::gateway::subscription::ConnectionSecretStore::auth_secret(
        conn,
        id,
        "minimax",
        "所选 MiniMax Code 账号缺少有效浏览器授权，请重新登录",
    )?;
    let Credential::Minimax { edition, session } = provider_browser_auth::load(id, "minimax", &secret)? else {
        return Err("MiniMax Code 授权类型不匹配".into());
    };
    if session.access_token.trim().is_empty() {
        return Err("MiniMax Code 授权令牌为空，请重新登录".into());
    }
    Ok((secret, edition, session))
}

pub(crate) fn parse_live_models(body: &Value) -> Vec<String> {
    let Some(providers) = body.get("providers").and_then(Value::as_array) else {
        return Vec::new();
    };
    let Some(provider) = providers
        .iter()
        .find(|p| p.get("providerId").and_then(Value::as_str) == Some("minimax"))
    else {
        return Vec::new();
    };
    let Some(models_obj) = provider.pointer("/config/models").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    if let Some(order) = provider.pointer("/config/model_order").and_then(Value::as_array) {
        for item in order {
            if let Some(id) = item.as_str().map(str::trim).filter(|s| !s.is_empty() && models_obj.contains_key(*s)) {
                if !ids.iter().any(|x| x == id) {
                    ids.push(id.to_string());
                }
            }
        }
    }
    for id in models_obj.keys() {
        let trimmed = id.trim();
        if !trimmed.is_empty() && !ids.iter().any(|x| x == trimmed) {
            ids.push(trimmed.to_string());
        }
    }
    ids
}

pub(crate) async fn models(deps: &Arc<ProxyDeps>, connection_id: &str) -> Result<Vec<String>, String> {
    let loaded = {
        let conn = deps.db.lock().map_err(|_| "数据库不可用".to_string())?;
        bound(&conn, connection_id)
    };
    let (_, edition, session) = loaded?;
    let site = site_for(&edition);
    let url = format!("{}/mavis/api/v1/models?region={}&buildEnv=prod", site.llm, site.region);
    let ask = |with_auth: bool| {
        let mut req = deps.client.get(&url).header("Accept", "application/json");
        if with_auth {
            req = req.header("Authorization", format!("Bearer {}", session.access_token));
        }
        req.send()
    };
    let mut res = ask(true).await.ok();
    if res.as_ref().is_some_and(|r| matches!(r.status().as_u16(), 401 | 403)) {
        res = ask(false).await.ok();
    }
    if let Some(resp) = res {
        if resp.status().is_success() {
            if let Ok(body) = resp.json::<Value>().await {
                let ids = parse_live_models(&body);
                if !ids.is_empty() {
                    return Ok(ids);
                }
            }
        }
    }
    Ok(FALLBACK_MODELS.iter().map(|m| (*m).to_string()).collect())
}

fn is_session_fresh(session: &Session) -> bool {
    let now_ms = chrono::Utc::now().timestamp_millis();
    now_ms < session.expires_at_ms - EARLY_REFRESH_MS
}

fn ensure_fresh_session(
    deps: &Arc<ProxyDeps>,
    id: &str,
    edition: &str,
    sealed: &str,
    session: Session,
    force: bool,
) -> Result<(String, Session), String> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    if !force && now_ms < session.expires_at_ms - EARLY_REFRESH_MS {
        return Ok((sealed.to_string(), session));
    }
    if let Ok(conn) = deps.db.lock() {
        if let Ok((latest_sealed, _, latest_session)) = bound(&conn, id) {
            if latest_sealed != sealed && (!force || is_session_fresh(&latest_session)) {
                return Ok((latest_sealed, latest_session));
            }
        }
    }
    match minimax::refresh_session(&session) {
        Ok(next) => {
            let next_sealed = if let Ok(conn) = deps.db.lock() {
                provider_browser_auth::refresh_bound_sealed(
                    &conn,
                    id,
                    "minimax",
                    sealed,
                    &Credential::Minimax {
                        edition: edition.to_string(),
                        session: next.clone(),
                    },
                )
                .unwrap_or_else(|_| sealed.to_string())
            } else {
                sealed.to_string()
            };
            Ok((next_sealed, next))
        }
        Err(_) if !force && now_ms < session.expires_at_ms => Ok((sealed.to_string(), session)),
        Err(e) => Err(e),
    }
}

fn is_quota_refusal(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["insufficient", "balance", "credit", "quota", "exhaust", "limit"]
        .iter()
        .any(|k| lower.contains(k))
        || ["余额", "积分", "额度", "不足", "用完", "上限"]
            .iter()
            .any(|k| text.contains(k))
}

fn build_headers(access: &str, session_id: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("content-type", HeaderValue::from_static("application/json"));
    if let Ok(v) = HeaderValue::from_str(&format!("Bearer {access}")) {
        headers.insert("authorization", v);
    }
    headers.insert("x-api-key", HeaderValue::from_static("sk-xxx"));
    headers.insert("user-agent", HeaderValue::from_static("MiniMaxAgent"));
    headers.insert("x-mavis-agent-id", HeaderValue::from_static("main"));
    let tz = chrono::Local::now().offset().local_minus_utc().to_string();
    if let Ok(v) = HeaderValue::from_str(&tz) {
        headers.insert("x-mavis-timezone-offset", v);
    }
    let sid = if session_id.trim().is_empty() { "jolu-main" } else { session_id.trim() };
    if let Ok(v) = HeaderValue::from_str(sid) {
        headers.insert("x-mavis-session-id", v);
    }
    headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
    headers.insert("accept-encoding", HeaderValue::from_static("identity"));
    headers
}

struct MinimaxTimedStream<S> {
    inner: S,
    deps: Arc<ProxyDeps>,
    connection_id: String,
    model: String,
    started: std::time::Instant,
    status: i64,
    first_byte_ms: Option<i64>,
    head: Vec<u8>,
    settled: bool,
}

impl<S> MinimaxTimedStream<S> {
    fn settle(&mut self) {
        if self.settled {
            return;
        }
        self.settled = true;
        crate::gateway::adapter::settle_gateway_timing_with_model(
            &self.deps,
            &self.connection_id,
            "minimax",
            Some(&self.model),
            &self.head,
            self.first_byte_ms,
            self.started.elapsed().as_millis() as i64,
            self.status,
        );
    }
}

impl<S> Drop for MinimaxTimedStream<S> {
    fn drop(&mut self) {
        self.settle();
    }
}

impl<S> futures_util::Stream for MinimaxTimedStream<S>
where
    S: futures_util::Stream<Item = Result<Bytes, reqwest::Error>> + Unpin,
{
    type Item = Result<Bytes, reqwest::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let this = &mut *self;
        let polled = std::pin::Pin::new(&mut this.inner).poll_next(cx);
        match &polled {
            std::task::Poll::Ready(Some(Ok(bytes))) => {
                if this.first_byte_ms.is_none() {
                    this.first_byte_ms = Some(this.started.elapsed().as_millis() as i64);
                }
                if this.head.len() < crate::proxy::HEAD_CAP {
                    let room = crate::proxy::HEAD_CAP - this.head.len();
                    this.head.extend_from_slice(&bytes[..bytes.len().min(room)]);
                }
            }
            std::task::Poll::Ready(None) | std::task::Poll::Ready(Some(Err(_))) => {
                this.settle();
            }
            std::task::Poll::Pending => {}
        }
        polled
    }
}

pub(crate) async fn forward(
    deps: Arc<ProxyDeps>,
    entry: &PoolEntry,
    protocol: CallerProtocol,
    upstream_model: &str,
    requested_model: &str,
    body: Bytes,
    session_id: &str,
) -> Response {
    let started = std::time::Instant::now();
    let conversion = match protocol {
        CallerProtocol::Anthropic => codec::Conversion::None,
        CallerProtocol::Chat => codec::Conversion::ChatToAnthropic,
        CallerProtocol::Responses => codec::Conversion::ResponsesToAnthropic,
    };
    let original_body = body.clone();
    let (anthropic_body, _) = match codec::encode_api_request(conversion, protocol, &body, "/v1/messages") {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let rewritten = crate::gateway::adapter::direct::rewrite_model(&anthropic_body, upstream_model)
        .unwrap_or_else(|| anthropic_body.to_vec());

    let loaded = {
        let Ok(conn) = deps.db.lock() else {
            return error_response(StatusCode::INTERNAL_SERVER_ERROR, "无法访问连接数据库");
        };
        bound(&conn, &entry.connection_id)
    };
    let (sealed, edition, session) = match loaded {
        Ok(triple) => triple,
        Err(reason) => return error_response(StatusCode::UNAUTHORIZED, &reason),
    };
    let site = site_for(&edition);
    let url = format!("{}/mavis/api/v1/llm/v1/messages", site.llm);

    let (mut current_sealed, mut current_session) = if is_session_fresh(&session) {
        (sealed, session)
    } else {
        let _guard = crate::gateway::subscription::lock(&entry.connection_id).await;
        let (d1, cid1, ed1) = (deps.clone(), entry.connection_id.clone(), edition.clone());
        match tokio::task::spawn_blocking(move || {
            ensure_fresh_session(&d1, &cid1, &ed1, &sealed, session, false)
        })
        .await
        {
            Ok(Ok(pair)) => pair,
            Ok(Err(reason)) => return error_response(StatusCode::UNAUTHORIZED, &reason),
            Err(_) => return error_response(StatusCode::BAD_GATEWAY, "刷新 MiniMax Code 令牌异常"),
        }
    };

    let mut resp = match deps
        .client
        .post(&url)
        .headers(build_headers(&current_session.access_token, session_id))
        .body(rewritten.clone())
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return error_response(StatusCode::BAD_GATEWAY, &format!("{} 上游不可达：{e}", site.name)),
    };

    if resp.status() == StatusCode::UNAUTHORIZED && !current_session.refresh_token.is_empty() {
        let _guard = crate::gateway::subscription::lock(&entry.connection_id).await;
        let (d2, cid2, ed2) = (deps.clone(), entry.connection_id.clone(), edition.clone());
        if let Ok(Ok((next_sealed, next_session))) = tokio::task::spawn_blocking(move || {
            ensure_fresh_session(&d2, &cid2, &ed2, &current_sealed, current_session, true)
        })
        .await
        {
            current_sealed = next_sealed;
            current_session = next_session;
            let _ = current_sealed;
            if let Ok(retried) = deps
                .client
                .post(&url)
                .headers(build_headers(&current_session.access_token, session_id))
                .body(rewritten)
                .send()
                .await
            {
                resp = retried;
            }
        }
    }

    let status = resp.status();
    if matches!(status.as_u16(), 402 | 403) {
        let text = resp.text().await.unwrap_or_default();
        if is_quota_refusal(&text) {
            let msg = format!("MiniMax Code 额度已用尽：{text}");
            return error_response(StatusCode::TOO_MANY_REQUESTS, &msg);
        }
        return Response::builder()
            .status(status)
            .header("content-type", "application/json")
            .body(Body::from(text))
            .unwrap_or_else(|_| error_response(status, "MiniMax Code 拒绝请求"));
    }

    crate::gateway::adapter::record_upstream_signal(&deps, entry, &resp);
    let mut out_headers = HeaderMap::new();
    for (name, value) in resp.headers() {
        let lower = name.as_str().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "connection" | "transfer-encoding" | "keep-alive" | "content-length" | "content-encoding"
        ) {
            continue;
        }
        out_headers.insert(name.clone(), value.clone());
    }
    let mut builder = Response::builder().status(status);
    if let Some(slot) = builder.headers_mut() {
        *slot = out_headers;
    }
    builder = builder.header("x-jolu-gateway", entry.slug.as_str());
    let raw_response = builder
        .body(Body::from_stream(MinimaxTimedStream {
            inner: resp.bytes_stream(),
            deps,
            connection_id: entry.connection_id.clone(),
            model: upstream_model.to_string(),
            started,
            status: status.as_u16() as i64,
            first_byte_ms: None,
            head: Vec::new(),
            settled: false,
        }))
        .unwrap_or_else(|e| error_response(StatusCode::BAD_GATEWAY, &format!("构造 MiniMax 响应失败：{e}")));

    codec::decode_api_response(conversion, protocol, raw_response, requested_model, &original_body).await
}
