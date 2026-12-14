//! `DirectBridge`：单连接路由与协议转换网关。
//!
//! 挂载在 Relay、Observe 与独立 Bridge-Only 路由器上的 `/direct/{agent}/...` 子路由，
//! 让直连无法原生匹配的 CLI（如 `claude` → `openai`、`codex` → `openai`/`anthropic`、
//! `gemini` → `openai`、`qwen` → `anthropic`）仅走用户显式选定的单一连接，
//! 同时复用隐私脱敏、用量记账、限流观测与实时活动事件，且严格隔离 Relay 熔断。

pub(crate) mod codec;
pub(crate) mod forward;
pub(crate) mod snapshot;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, Uri};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;

use crate::proxy::ProxyDeps;

#[allow(unused_imports)]
pub(crate) use codec::{supports_bridge, supports_bridge_str, BridgeConversion, CallerProtocol};

/// CLI 默认接线协议（供 M2/M3 共享映射）。
pub(crate) fn caller_protocol_for_agent(agent: &str) -> Option<CallerProtocol> {
    match agent.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => Some(CallerProtocol::Anthropic),
        "codex" => Some(CallerProtocol::Responses),
        "gemini" => Some(CallerProtocol::Gemini),
        "opencode" | "kimi" | "dsh" | "openclaw" | "pi" | "qwen" | "antigravity-desktop" => {
            Some(CallerProtocol::Chat)
        }
        _ => None,
    }
}

pub(crate) fn caller_protocol_str_for_agent(agent: &str) -> &'static str {
    caller_protocol_for_agent(agent)
        .map(CallerProtocol::as_str)
        .unwrap_or("openai")
}

async fn post_anthropic(
    State(deps): State<Arc<ProxyDeps>>,
    Path(agent): Path<String>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let pq = uri.path_and_query().map(|v| v.as_str()).unwrap_or("/v1/messages").to_string();
    forward::handle_post(
        State(deps),
        CallerProtocol::Anthropic,
        agent,
        None,
        pq,
        headers,
        body,
    )
    .await
}

async fn post_chat(
    State(deps): State<Arc<ProxyDeps>>,
    Path(agent): Path<String>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let pq = uri
        .path_and_query()
        .map(|v| v.as_str())
        .unwrap_or("/v1/chat/completions")
        .to_string();
    forward::handle_post(
        State(deps),
        CallerProtocol::Chat,
        agent,
        None,
        pq,
        headers,
        body,
    )
    .await
}

async fn post_responses(
    State(deps): State<Arc<ProxyDeps>>,
    Path(agent): Path<String>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let pq = uri
        .path_and_query()
        .map(|v| v.as_str())
        .unwrap_or("/v1/responses")
        .to_string();
    forward::handle_post(
        State(deps),
        CallerProtocol::Responses,
        agent,
        None,
        pq,
        headers,
        body,
    )
    .await
}

async fn post_gemini(
    State(deps): State<Arc<ProxyDeps>>,
    Path((agent, call)): Path<(String, String)>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let pq = uri
        .path_and_query()
        .map(|v| v.as_str())
        .unwrap_or("/v1beta/models")
        .to_string();
    forward::handle_post(
        State(deps),
        CallerProtocol::Gemini,
        agent,
        Some(call),
        pq,
        headers,
        body,
    )
    .await
}

async fn get_models(
    State(deps): State<Arc<ProxyDeps>>,
    Path(agent): Path<String>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let pq = uri
        .path_and_query()
        .map(|v| v.as_str())
        .unwrap_or("/v1/models")
        .to_string();
    handle_models(deps, agent, false, pq, headers).await
}

async fn get_gemini_models(
    State(deps): State<Arc<ProxyDeps>>,
    Path(agent): Path<String>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let pq = uri
        .path_and_query()
        .map(|v| v.as_str())
        .unwrap_or("/v1beta/models")
        .to_string();
    handle_models(deps, agent, true, pq, headers).await
}

async fn handle_models(
    deps: Arc<ProxyDeps>,
    agent: String,
    gemini_mode: bool,
    inbound_path_and_query: String,
    headers: HeaderMap,
) -> Response {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;

    let query = inbound_path_and_query.split_once('?').map(|(_, q)| q);
    let caller = if gemini_mode {
        CallerProtocol::Gemini
    } else {
        CallerProtocol::Chat
    };
    let target = match forward::authenticate_and_check_health(&deps, &agent, &headers, query, caller) {
        Ok(t) => t,
        Err(resp) => return resp,
    };

    let mut models = if target.kind == "api" {
        let platform = target.platform.clone();
        let proto_opt = match target.upstream_protocol.as_str() {
            "anthropic" => Some("anthropic"),
            "gemini" => Some("gemini"),
            _ => Some("openai"),
        };
        let base = target.upstream_base_url.clone();
        let secret = target.secret.clone();
        match tokio::task::spawn_blocking(move || {
            crate::connections::fetch_models(&platform, proto_opt, &base, &secret)
        })
        .await
        {
            Ok(Ok(list)) if !list.is_empty() => list,
            _ => fallback_target_models(&target),
        }
    } else {
        fallback_target_models(&target)
    };

    if models.is_empty() {
        if let Some(def) = target
            .default_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            models.push(def.to_string());
        }
    }

    if gemini_mode {
        let items: Vec<serde_json::Value> = models
            .into_iter()
            .map(|id| {
                let name = if id.starts_with("models/") {
                    id.clone()
                } else {
                    format!("models/{id}")
                };
                serde_json::json!({
                    "name": name,
                    "displayName": id,
                })
            })
            .collect();
        return (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            serde_json::json!({ "models": items }).to_string(),
        )
            .into_response();
    }

    if crate::gateway::antigravity_models::is_antigravity_format(query) {
        let body = crate::gateway::antigravity_models::build_direct_bridge_catalog(
            &models,
            target.default_model.as_deref(),
            &target.platform,
        );
        return (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            body.to_string(),
        )
            .into_response();
    }

    let data: Vec<serde_json::Value> = models
        .into_iter()
        .map(|id| {
            serde_json::json!({
                "id": id,
                "object": "model",
                "owned_by": target.connection_slug,
            })
        })
        .collect();
    (
        StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        serde_json::json!({ "object": "list", "data": data }).to_string(),
    )
        .into_response()
}

fn fallback_target_models(target: &snapshot::DirectBridgeTarget) -> Vec<String> {
    if !target.models_json.is_empty() {
        return target.models_json.clone();
    }
    target
        .default_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|m| vec![m.to_string()])
        .unwrap_or_default()
}

/// 构建 `/direct/{agent}/...` 路由器；自带 `direct_local_only`（403）与 512 MiB 请求体上限。
pub(crate) fn router(deps: Arc<ProxyDeps>) -> Router {
    Router::new()
        .route("/direct/{agent}/v1/messages", post(post_anthropic))
        .route("/direct/{agent}/messages", post(post_anthropic))
        .route("/direct/{agent}/v1/chat/completions", post(post_chat))
        .route("/direct/{agent}/chat/completions", post(post_chat))
        .route("/direct/{agent}/v1/responses", post(post_responses))
        .route("/direct/{agent}/responses", post(post_responses))
        .route("/direct/{agent}/backend-api/codex/responses", post(post_responses))
        .route("/direct/{agent}/v1beta/models/{*call}", post(post_gemini))
        .route("/direct/{agent}/v1/models", get(get_models))
        .route("/direct/{agent}/models", get(get_models))
        .route("/direct/{agent}/backend-api/codex/models", get(get_models))
        .route("/direct/{agent}/v1beta/models", get(get_gemini_models))
        .layer(axum::middleware::from_fn_with_state(
            deps.clone(),
            forward::direct_local_only,
        ))
        .layer(DefaultBodyLimit::max(crate::proxy::REQUEST_BODY_LIMIT))
        .with_state(deps)
}
