//! 小米 MiMo 订阅账号网关转发适配器（OpenAI Chat Completions 路由 + Token Plan 自动回退）。
//!
//! 协议参考 MIT 开源插件 `magpie-community/plugins`（`packages/mimo/index.mjs`）：
//! - 入口接受标准 OpenAI Chat Completions 请求体（Anthropic / Responses 均由 `registry` 经 `codec` 互转）；
//! - 携带 24h 会话 Cookie、App UA 与 `X-Mimo-Source` 请求 `{base}/route/chat/completions`；
//! - 若服务端返回 403 `membership_required`，自动读取同一小米账号的开放平台 Token Plan `tp-` Key 并在
//!   Token Plan 端点重试（`mimo-pro` → `mimo-v2.6-pro`、`mimo-flash` → `mimo-v2.6-flash`）。

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use serde_json::Value;

use crate::auth::browser::mimo::{self, cookie_header, Session, APP_VERSION, SOURCE_HEADER, USER_AGENT};
use crate::gateway::route::PoolEntry;
use crate::gateway::wire::{error_response, CallerProtocol};
use crate::provider_browser_auth::{self, Credential};
use crate::proxy::ProxyDeps;

const DEFAULT_MODELS: &[&str] = &["mimo-pro", "mimo-flash"];
const TP_KEY_TTL: std::time::Duration = std::time::Duration::from_secs(600);

static TP_KEY_CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, (String, String, std::time::Instant)>>,
> = std::sync::LazyLock::new(Default::default);

async fn cached_token_plan_key(connection_id: &str, session: &Session, force_refresh: bool) -> Option<(String, String)> {
    if !force_refresh {
        if let Ok(guard) = TP_KEY_CACHE.lock() {
            if let Some((key, base, at)) = guard.get(connection_id) {
                if at.elapsed() < TP_KEY_TTL {
                    return Some((key.clone(), base.clone()));
                }
            }
        }
    }
    let s_clone = session.clone();
    let fetched = tokio::task::spawn_blocking(move || crate::mimo_quota::fetch_token_plan_key(&s_clone))
        .await
        .ok()
        .flatten()?;
    if let Ok(mut guard) = TP_KEY_CACHE.lock() {
        guard.insert(connection_id.to_string(), (fetched.0.clone(), fetched.1.clone(), std::time::Instant::now()));
    }
    Some(fetched)
}

pub(crate) fn bound(conn: &rusqlite::Connection, id: &str) -> Result<(String, Session), String> {
    let secret = crate::gateway::subscription::ConnectionSecretStore::auth_secret(
        conn,
        id,
        "mimo",
        "所选小米 MiMo 账号缺少有效浏览器授权，请重新登录",
    )?;
    let Credential::Mimo { session } = provider_browser_auth::load(id, "mimo", &secret)? else {
        return Err("小米 MiMo 授权类型不匹配".into());
    };
    if session.user_id.trim().is_empty() || session.pass_token.trim().is_empty() {
        return Err("小米 MiMo 授权凭据不完整，请重新登录".into());
    }
    Ok((secret, session))
}

pub(crate) async fn models(_deps: &Arc<ProxyDeps>, _connection_id: &str) -> Result<Vec<String>, String> {
    Ok(DEFAULT_MODELS.iter().map(|m| (*m).to_string()).collect())
}

fn rewrite_model_for_mimo(body: &[u8], upstream_model: &str, to_token_plan: bool) -> (Vec<u8>, String) {
    let Ok(mut value) = serde_json::from_slice::<Value>(body) else {
        return (body.to_vec(), upstream_model.to_string());
    };
    let mut target = if upstream_model.trim().is_empty() {
        value.get("model").and_then(Value::as_str).unwrap_or("mimo-pro").to_string()
    } else {
        upstream_model.to_string()
    };
    if target == "mimo-auto" {
        target = "mimo-pro".to_string();
    }
    if to_token_plan {
        target = match target.as_str() {
            "mimo-pro" => "mimo-v2.6-pro".to_string(),
            "mimo-flash" => "mimo-v2.6-flash".to_string(),
            _ => target,
        };
    }
    value["model"] = Value::String(target.clone());
    (serde_json::to_vec(&value).unwrap_or_else(|_| body.to_vec()), target)
}

fn is_session_fresh(session: &Session) -> bool {
    let now_ms = chrono::Utc::now().timestamp_millis();
    !session.cookies.is_empty() && now_ms < session.expires_at_ms - 600_000
}

fn ensure_fresh_session(deps: &Arc<ProxyDeps>, id: &str, sealed: &str, session: Session) -> Result<Session, String> {
    if is_session_fresh(&session) {
        return Ok(session);
    }
    if let Ok(conn) = deps.db.lock() {
        if let Ok((latest_sealed, latest)) = bound(&conn, id) {
            if latest_sealed != sealed && is_session_fresh(&latest) {
                return Ok(latest);
            }
        }
    }
    match mimo::refresh_session(&session) {
        Ok(next) => {
            if let Ok(conn) = deps.db.lock() {
                let _ = provider_browser_auth::refresh_bound(
                    &conn,
                    id,
                    "mimo",
                    sealed,
                    &Credential::Mimo { session: next.clone() },
                );
            }
            Ok(next)
        }
        Err(_) if !session.cookies.is_empty() => Ok(session),
        Err(e) => Err(e),
    }
}

fn stream_response(
    deps: Arc<ProxyDeps>,
    entry: &PoolEntry,
    model: String,
    started: std::time::Instant,
    upstream: reqwest::Response,
) -> Response {
    let status = upstream.status();
    crate::gateway::adapter::record_upstream_signal(&deps, entry, &upstream);
    let mut out_headers = HeaderMap::new();
    for (name, value) in upstream.headers() {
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
    let status_i64 = status.as_u16() as i64;
    builder
        .body(Body::from_stream(MimoTimedStream {
            inner: upstream.bytes_stream(),
            deps,
            connection_id: entry.connection_id.clone(),
            model,
            started,
            status: status_i64,
            first_byte_ms: None,
            head: Vec::new(),
            settled: false,
        }))
        .unwrap_or_else(|e| error_response(StatusCode::BAD_GATEWAY, &format!("构造 MiMo 响应失败：{e}")))
}

struct MimoTimedStream<S> {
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

impl<S> MimoTimedStream<S> {
    fn settle(&mut self) {
        if self.settled {
            return;
        }
        self.settled = true;
        crate::gateway::adapter::settle_gateway_timing_with_model(
            &self.deps,
            &self.connection_id,
            "mimo",
            Some(&self.model),
            &self.head,
            self.first_byte_ms,
            self.started.elapsed().as_millis() as i64,
            self.status,
        );
    }
}

impl<S> Drop for MimoTimedStream<S> {
    fn drop(&mut self) {
        self.settle();
    }
}

impl<S> futures_util::Stream for MimoTimedStream<S>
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
    _protocol: CallerProtocol,
    body: Bytes,
) -> Response {
    let started = std::time::Instant::now();
    let loaded = {
        let Ok(conn) = deps.db.lock() else {
            return error_response(StatusCode::INTERNAL_SERVER_ERROR, "无法访问连接数据库");
        };
        bound(&conn, &entry.connection_id)
    };
    let (sealed, session) = match loaded {
        Ok(pair) => pair,
        Err(reason) => return error_response(StatusCode::UNAUTHORIZED, &reason),
    };
    let session = if is_session_fresh(&session) {
        session
    } else {
        let _guard = crate::gateway::subscription::lock(&entry.connection_id).await;
        let deps_refresh = deps.clone();
        let cid = entry.connection_id.clone();
        match tokio::task::spawn_blocking(move || ensure_fresh_session(&deps_refresh, &cid, &sealed, session)).await {
            Ok(Ok(s)) => s,
            Ok(Err(reason)) => return error_response(StatusCode::BAD_GATEWAY, &reason),
            Err(_) => return error_response(StatusCode::BAD_GATEWAY, "刷新小米 MiMo 会话异常"),
        }
    };

    let requested_model = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|v| v.get("model").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| "mimo-pro".into());
    let (payload, model) = rewrite_model_for_mimo(&body, &requested_model, false);
    let url = format!("{}/route/chat/completions", session.base.trim_end_matches('/'));
    let mut headers = HeaderMap::new();
    headers.insert("content-type", HeaderValue::from_static("application/json"));
    if let Ok(v) = HeaderValue::from_str(&cookie_header(&session.cookies)) {
        headers.insert("cookie", v);
    }
    headers.insert("x-mimo-source", HeaderValue::from_static(SOURCE_HEADER));
    headers.insert("user-agent", HeaderValue::from_static(USER_AGENT));
    headers.insert("x-client-version", HeaderValue::from_static(APP_VERSION));

    let resp = match deps.client.post(&url).headers(headers).body(payload).send().await {
        Ok(r) => r,
        Err(e) => return error_response(StatusCode::BAD_GATEWAY, &format!("小米 MiMo 上游不可达：{e}")),
    };
    if resp.status() == StatusCode::FORBIDDEN {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let is_membership_req = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.pointer("/error/code").and_then(Value::as_str).map(|s| s == "membership_required"))
            .unwrap_or(false);
        if is_membership_req {
            if let Some((tp_key, tp_base)) = cached_token_plan_key(&entry.connection_id, &session, false).await {
                let (tp_payload, tp_model) = rewrite_model_for_mimo(&body, &requested_model, true);
                let tp_url = format!("{}/chat/completions", tp_base.trim_end_matches('/'));
                if let Ok(mut tp_resp) = deps
                    .client
                    .post(&tp_url)
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {tp_key}"))
                    .body(tp_payload.clone())
                    .send()
                    .await
                {
                    if matches!(tp_resp.status(), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                        if let Some((fresh_key, fresh_base)) =
                            cached_token_plan_key(&entry.connection_id, &session, true).await
                        {
                            let fresh_url = format!("{}/chat/completions", fresh_base.trim_end_matches('/'));
                            if let Ok(retried) = deps
                                .client
                                .post(&fresh_url)
                                .header("content-type", "application/json")
                                .header("authorization", format!("Bearer {fresh_key}"))
                                .body(tp_payload)
                                .send()
                                .await
                            {
                                tp_resp = retried;
                            }
                        }
                    }
                    return stream_response(deps, entry, tp_model, started, tp_resp);
                }
            }
        }
        return Response::builder()
            .status(status)
            .header("content-type", "application/json")
            .body(Body::from(text))
            .unwrap_or_else(|_| error_response(StatusCode::FORBIDDEN, "小米 MiMo 拒绝请求"));
    }
    stream_response(deps, entry, model, started, resp)
}
