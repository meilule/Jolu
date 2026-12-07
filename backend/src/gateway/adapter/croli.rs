//! Croli 订阅适配器：使用一次性导入换取的 `csk_` 网关 Key 与 0.0.18+ P-256 设备签名直连 `https://ds.croli.net/v1`。
//!
//! 特点：
//! - 零提示词注入，messages / system / tools 原样透传；
//! - 流式请求缺省补 `stream_options.include_usage: true` 以回传真实 Token 用量；
//! - 所有发往 `ds.croli.net/v1/*` 的请求附带动态客户端版本 `croli/<ver>` UA 及 `x-croli-device-*` ECDSA P-256 签名；
//! - 模型查询遇到 401/403 时自动单飞续期 Clerk、重新注册设备并换取最新网关 Key 重试一次。

use std::sync::Arc;

use axum::{
    body::Bytes,
    http::{HeaderMap, Method, StatusCode},
    response::Response,
};

use crate::{
    croli_browser_auth::Session,
    croli_device,
    croli_quota::{self, CLERK_CLIENT_ID, CLERK_TOKEN_URL, GATEWAY_BASE, RELAY_SEARCH_URL},
    gateway::{
        route::PoolEntry,
        wire::{error_response, CallerProtocol},
    },
    provider_browser_auth::{self, Credential},
    proxy::ProxyDeps,
};

pub(crate) fn bound(conn: &rusqlite::Connection, id: &str) -> Result<(String, Session), String> {
    let secret = crate::gateway::subscription::ConnectionSecretStore::auth_secret(
        conn,
        id,
        "croli",
        "所选 Croli 账号缺少授权，请重新从本机导入",
    )?;
    let Credential::Croli { session } = provider_browser_auth::load(id, "croli", &secret)? else {
        return Err("Croli 授权类型不匹配".into());
    };
    if session.gateway_key.trim().is_empty() {
        return Err("Croli 网关 Key 缺失，请重新导入登录态".into());
    }
    Ok((secret, session))
}

async fn refresh_session(
    deps: &Arc<ProxyDeps>,
    id: &str,
    force_device: bool,
) -> Result<Session, String> {
    let _guard = crate::gateway::subscription::lock(id).await;
    let (secret, mut session) = {
        let conn = deps.db.lock().map_err(|_| "无法读取 Croli 授权")?;
        bound(&conn, id)?
    };
    let now = chrono::Utc::now().timestamp_millis();
    let jwt_fresh = session
        .access_token
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .is_some()
        && session.expires_at.is_some_and(|at| at > now + 60_000);

    let (jwt, next_rt, expires_at) = if jwt_fresh && force_device {
        (
            session.access_token.clone().unwrap_or_default(),
            session.refresh_token.clone(),
            session.expires_at.unwrap_or(now + 300_000),
        )
    } else {
        let mut refresh = session
            .refresh_token
            .clone()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "Croli 网关 Key 已失效且无刷新凭据，请重新导入登录态".to_string())?;
        let mut renewed = clerk_refresh_once(&deps.client, &refresh).await;
        if let Err((true, _)) = &renewed {
            if let Some(desktop_rt) =
                croli_quota::desktop_refresh_for_user(&session.user_id, &refresh)
            {
                refresh = desktop_rt;
                renewed = clerk_refresh_once(&deps.client, &refresh).await;
            }
        }
        let (access, rotated, exp) = renewed.map_err(|(_, msg)| msg)?;
        if !session.user_id.is_empty()
            && croli_quota::jwt_sub(&access).as_deref() != Some(session.user_id.as_str())
        {
            return Err("Croli 刷新后的账号身份不一致，已停止更新".into());
        }
        (access, rotated.or(Some(refresh)), exp)
    };

    let device = croli_device::ensure_registered_async(
        &deps.client,
        &session.user_id,
        &jwt,
        force_device,
    )
    .await?;
    let ua = croli_device::client_user_agent_async(&deps.client).await;
    let relay_resp = deps
        .client
        .get(RELAY_SEARCH_URL)
        .header("user-agent", &ua)
        .header("accept", "application/json")
        .bearer_auth(&jwt)
        .send()
        .await
        .map_err(|_| "Croli 刷新后重新换取网关 Key 失败")?;
    if !relay_resp.status().is_success() {
        return Err(format!(
            "Croli 换取网关 Key 失败（HTTP {}）",
            relay_resp.status().as_u16()
        ));
    }
    let relay_json: serde_json::Value = relay_resp
        .json()
        .await
        .map_err(|_| "Croli 资源接口响应无效")?;
    let (new_key, _) = croli_quota::select_relay_key(&relay_json)?;

    session.gateway_key = new_key;
    session.access_token = Some(jwt);
    session.refresh_token = next_rt;
    session.expires_at = Some(expires_at);
    session.device_id = Some(device.device_id);
    session.device_pkcs8 = Some(device.pkcs8_b64);

    let conn = deps.db.lock().map_err(|_| "无法保存 Croli 刷新后的授权")?;
    provider_browser_auth::refresh_bound(
        &conn,
        id,
        "croli",
        &secret,
        &Credential::Croli {
            session: session.clone(),
        },
    )?;
    Ok(session)
}

async fn clerk_refresh_once(
    client: &reqwest::Client,
    refresh_token: &str,
) -> Result<(String, Option<String>, i64), (bool, String)> {
    let ua = croli_device::client_user_agent_async(client).await;
    let resp = client
        .post(CLERK_TOKEN_URL)
        .header("user-agent", &ua)
        .header("accept", "application/json")
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", CLERK_CLIENT_ID),
            ("refresh_token", refresh_token),
        ])
        .send()
        .await
        .map_err(|_| (false, "Clerk 刷新连接失败".to_string()))?;
    let status = resp.status();
    let body: serde_json::Value = resp.json().await.unwrap_or(serde_json::Value::Null);
    if !status.is_success() {
        let invalid_grant = body.get("error").and_then(|v| v.as_str()) == Some("invalid_grant");
        return Err((
            invalid_grant,
            format!("Croli 会话续期失败（HTTP {}）", status.as_u16()),
        ));
    }
    let access = croli_quota::clean_secret(body.get("access_token").and_then(|v| v.as_str()))
        .ok_or_else(|| (false, "Clerk 刷新响应缺少 access_token".to_string()))?;
    let expires_in = body
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .filter(|n| *n > 0)
        .ok_or_else(|| (false, "Clerk 刷新响应缺少有效 expires_in".to_string()))?;
    let next_rt = croli_quota::clean_secret(body.get("refresh_token").and_then(|v| v.as_str()));
    let expires_at = chrono::Utc::now().timestamp_millis() + expires_in * 1000;
    Ok((access, next_rt, expires_at))
}

async fn fetch_models_with_session(
    client: &reqwest::Client,
    session: &Session,
    url: &str,
) -> Result<Vec<String>, (u16, String)> {
    let ua = croli_device::client_user_agent_async(client).await;
    let mut req = client
        .get(url)
        .header("user-agent", &ua)
        .header("accept", "application/json")
        .bearer_auth(&session.gateway_key);
    if let (Some(dev_id), Some(pkcs8)) = (
        session.device_id.as_deref(),
        session.device_pkcs8.as_deref(),
    ) {
        let signed =
            croli_device::sign_request(dev_id, pkcs8, &session.gateway_key, "GET", url, b"")
                .map_err(|m| (500, m))?;
        req = req
            .header("x-croli-device-id", signed.device_id)
            .header("x-croli-timestamp", signed.timestamp)
            .header("x-croli-nonce", signed.nonce)
            .header("x-croli-signature", signed.signature);
    }
    let resp = req
        .send()
        .await
        .map_err(|_| (503, "Croli 模型目录查询失败".to_string()))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err((status, format!("Croli 模型目录返回 HTTP {status}")));
    }
    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|_| (502, "Croli 模型列表不是有效 JSON".to_string()))?;
    croli_quota::extract_live_models(&body).map_err(|e| (502, e))
}

/// 实时拉取 Croli 订阅账号可用模型（缺少设备签名或遇到 401/403 时自动注册设备并刷新重试一次）。
pub(crate) async fn models(deps: &Arc<ProxyDeps>, id: &str) -> Result<Vec<String>, String> {
    let mut session = {
        let conn = deps.db.lock().map_err(|_| "无法读取 Croli 授权")?;
        bound(&conn, id)?.1
    };
    if session.device_id.is_none() || session.device_pkcs8.is_none() {
        session = refresh_session(deps, id, false).await?;
    }
    let url = format!("{GATEWAY_BASE}/models");
    match fetch_models_with_session(&deps.client, &session, &url).await {
        Ok(list) => Ok(list),
        Err((status @ (401 | 403), _)) => {
            let refreshed = refresh_session(deps, id, status == 403).await?;
            fetch_models_with_session(&deps.client, &refreshed, &url)
                .await
                .map_err(|(_, msg)| msg)
        }
        Err((_, msg)) => Err(msg),
    }
}

/// 仅对流式请求补 `stream_options.include_usage: true`，不碰 messages / system / tools。
pub(crate) fn ensure_stream_usage(body: &[u8]) -> Bytes {
    let Ok(mut val) = serde_json::from_slice::<serde_json::Value>(body) else {
        return Bytes::copy_from_slice(body);
    };
    if val.get("stream").and_then(|v| v.as_bool()) != Some(true) {
        return Bytes::copy_from_slice(body);
    }
    let already = val
        .pointer("/stream_options/include_usage")
        .and_then(|v| v.as_bool())
        == Some(true);
    if already {
        return Bytes::copy_from_slice(body);
    }
    let Some(obj) = val.as_object_mut() else {
        return Bytes::copy_from_slice(body);
    };
    let opts = obj
        .entry("stream_options")
        .or_insert_with(|| serde_json::json!({}));
    if let Some(map) = opts.as_object_mut() {
        map.insert("include_usage".into(), serde_json::Value::Bool(true));
    }
    serde_json::to_vec(&val)
        .map(Bytes::from)
        .unwrap_or_else(|_| Bytes::copy_from_slice(body))
}

/// 在最终发送字节确定后，为 Croli 上游请求附加 `croli/<ver>` UA 与 P-256 `x-croli-device-*` 签名头。
pub(crate) async fn apply_signed_headers(
    deps: &Arc<ProxyDeps>,
    entry: &PoolEntry,
    method: &Method,
    url: &str,
    wire_body: &[u8],
    secret: &str,
    headers: &mut HeaderMap,
) {
    let ua = croli_device::client_user_agent_async(&deps.client).await;
    if let Ok(v) = axum::http::HeaderValue::from_str(&ua) {
        headers.insert("user-agent", v);
    }
    let device_pair: Option<(String, String)> = deps
        .db
        .lock()
        .ok()
        .and_then(|conn| bound(&conn, &entry.connection_id).ok())
        .and_then(|(_, s)| s.device_id.zip(s.device_pkcs8))
        .or_else(|| {
            croli_device::load_any_registered().map(|d| (d.device_id, d.pkcs8_b64))
        });
    if let Some((dev_id, pkcs8)) = device_pair {
        if let Ok(signed) =
            croli_device::sign_request(&dev_id, &pkcs8, secret, method.as_str(), url, wire_body)
        {
            croli_device::apply_to_header_map(headers, &signed, &ua);
        }
    }
}

/// 转发 OpenAI Chat 请求到 `https://ds.croli.net/v1/chat/completions`（Anthropic/Responses 已由 registry 双向转换）。
pub(crate) async fn forward(
    deps: Arc<ProxyDeps>,
    entry: &PoolEntry,
    protocol: CallerProtocol,
    body: Bytes,
) -> Response {
    if protocol != CallerProtocol::Chat {
        return error_response(StatusCode::BAD_REQUEST, "Croli 网关仅接受 OpenAI Chat 负载");
    }
    let mut session = {
        let conn = match deps.db.lock() {
            Ok(c) => c,
            Err(_) => return error_response(StatusCode::SERVICE_UNAVAILABLE, "网关数据库暂不可用"),
        };
        match bound(&conn, &entry.connection_id) {
            Ok((_, s)) => s,
            Err(reason) => return error_response(StatusCode::UNAUTHORIZED, &reason),
        }
    };
    if session.device_id.is_none() || session.device_pkcs8.is_none() {
        match refresh_session(&deps, &entry.connection_id, false).await {
            Ok(upgraded) => session = upgraded,
            Err(reason) => return error_response(StatusCode::UNAUTHORIZED, &reason),
        }
    }
    let value: serde_json::Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => return error_response(StatusCode::BAD_REQUEST, "请求格式无效"),
    };
    let Some(raw_model) = value["model"].as_str() else {
        return error_response(StatusCode::BAD_REQUEST, "请求缺少模型");
    };
    let model = crate::gateway::model_name::strip_source_prefix(raw_model, entry, &deps.db);
    if model.is_empty() {
        return error_response(StatusCode::BAD_REQUEST, "请选择来源和模型");
    }
    let body = ensure_stream_usage(&body);
    let mut target = entry.clone();
    target.base_url = Some(GATEWAY_BASE.into());
    target.secret = Some(session.gateway_key);
    target.protocol = "openai".into();

    let mut headers = HeaderMap::new();
    headers.insert(
        "content-type",
        axum::http::HeaderValue::from_static("application/json"),
    );
    headers.insert(
        "accept",
        axum::http::HeaderValue::from_static("application/json"),
    );

    let response = super::direct::forward(
        deps.clone(),
        &target,
        model.to_string(),
        Method::POST,
        "/chat/completions",
        &headers,
        body.clone(),
    )
    .await;
    let status = response.status().as_u16();
    if matches!(status, 401 | 403) {
        if let Ok(refreshed) = refresh_session(&deps, &entry.connection_id, status == 403).await {
            target.secret = Some(refreshed.gateway_key);
            let retried = super::direct::forward(
                deps.clone(),
                &target,
                model.to_string(),
                Method::POST,
                "/chat/completions",
                &headers,
                body,
            )
            .await;
            if retried.status().is_success() {
                if let Ok(conn) = deps.db.lock() {
                    let _ = conn.execute(
                        "UPDATE connections SET status = 'connected' WHERE id = ?1 AND status = 'invalid'",
                        [&entry.connection_id],
                    );
                }
            }
            return retried;
        }
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ensure_stream_usage_only_touches_streaming_requests() {
        let non_stream = json!({"model": "DeepSeek-V4.1-Flash", "stream": false, "messages": [{"role": "user", "content": "hi"}]});
        let raw = non_stream.to_string();
        let out = ensure_stream_usage(raw.as_bytes());
        assert_eq!(out.as_ref(), raw.as_bytes());

        let stream = json!({"model": "DeepSeek-V4.1-Flash", "stream": true, "messages": [{"role": "user", "content": "hi"}], "tools": [{"type": "function"}]});
        let out2 = ensure_stream_usage(stream.to_string().as_bytes());
        let parsed: serde_json::Value = serde_json::from_slice(&out2).unwrap();
        assert_eq!(parsed["stream_options"]["include_usage"], true);
        assert_eq!(parsed["messages"], stream["messages"]);
        assert_eq!(parsed["tools"], stream["tools"]);
    }
}
