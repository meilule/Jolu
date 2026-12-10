//! Croli 原生接入（`csk_` 网关 Key + 本机登录态一次性导入 + 0.0.18+ P-256 设备注册与签名 + Clerk 续期 + 积分额度）。
//!
//! - 网关基址：`https://ds.croli.net/v1`（OpenAI 兼容，0.0.18+ 需带 `croli/<version>` UA 与 `x-croli-device-*` 签名）
//! - 设备挑战与注册：`POST https://api.croli.net/relay/api/device/{challenge,register}`
//! - 换取网关 Key：`GET https://api.croli.net/relay/api/relay/search`（Bearer Clerk JWT）
//! - 账户 JWT 续期：`POST https://clerk.croli.net/oauth/token`（公共客户端 `znV4SkcUsY1AektQ`）
//! - 积分与今日免费额度：`GET https://ds.croli.net/credits/v1/account/balance`（Bearer Clerk JWT）

use crate::{
    croli_browser_auth::Session,
    croli_device,
    login_detect::LoginDetection,
    quota::QuotaState,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde_json::Value;

use super::croli_credits::query_credits_with_jwt;
#[cfg(test)]
use super::croli_credits::{credits_http_outcome, parse_credits_quota, parse_ledger, with_recent_activity};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) const GATEWAY_BASE: &str = "https://ds.croli.net/v1";
pub(crate) const RELAY_SEARCH_URL: &str = "https://api.croli.net/relay/api/relay/search";
pub(crate) const CREDITS_BALANCE_URL: &str = "https://ds.croli.net/credits/v1/account/balance";
pub(crate) const CREDITS_LEDGER_URL: &str = "https://ds.croli.net/credits/v1/account/ledger?limit=5";
pub(crate) const CLERK_TOKEN_URL: &str = "https://clerk.croli.net/oauth/token";
pub(crate) const CLERK_CLIENT_ID: &str = "znV4SkcUsY1AektQ";
const CLERK_USERINFO_URL: &str = "https://clerk.croli.net/oauth/userinfo";

const CORE_MODEL_IDS: [&str; 2] = ["DeepSeek-V4.1-Flash", "claude-opus-5.5"];
const PRIORITY_MODELS: [&str; 8] = [
    "DeepSeek-V4.1-Flash",
    "gpt-6.1-sol",
    "gpt-5.6-sol",
    "gpt-5.6-luna",
    "gpt-6-luna",
    "claude-opus-5.5",
    "claude-sonnet-5",
    "grok-4.6",
];

#[derive(Debug, Clone)]
pub(crate) struct DesktopAuth {
    pub(crate) access_token: Option<String>,
    pub(crate) refresh_token: Option<String>,
    pub(crate) expires_at: Option<i64>,
    pub(crate) user_id: String,
    pub(crate) account: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ImportedDesktop {
    pub(crate) session: Session,
    pub(crate) detection: LoginDetection,
    pub(crate) models: Vec<String>,
}

pub(crate) fn clean_secret(value: Option<&str>) -> Option<String> {
    let text = value?.trim();
    if text.is_empty() || text.len() > 4096 || text.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return None;
    }
    Some(text.to_string())
}

pub(crate) fn looks_like_jwt(token: &str) -> bool {
    let mut parts = token.split('.');
    let (Some(h), Some(p), Some(s), None) = (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    h.starts_with("eyJ") && !p.is_empty() && !s.is_empty()
}

pub(crate) fn assert_gateway_key(raw: &str) -> Result<String, String> {
    let key = clean_secret(Some(raw)).ok_or_else(|| "请填写 Croli 网关 API Key".to_string())?;
    if looks_like_jwt(&key) {
        return Err(
            "这里需要 csk_ 网关 Key，不是 Croli 登录 JWT；如需使用本机登录态请切换到「订阅」导入"
                .into(),
        );
    }
    Ok(key)
}

pub(crate) fn decode_jwt_payload(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let trimmed = payload.trim_end_matches('=');
    let bytes = URL_SAFE_NO_PAD.decode(trimmed).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn jwt_sub(token: &str) -> Option<String> {
    clean_secret(decode_jwt_payload(token)?.get("sub")?.as_str())
}

pub(crate) fn jwt_account(payload: &Value) -> Option<String> {
    for key in ["email", "email_address", "preferred_username", "username"] {
        if let Some(s) = payload
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 320 && !s.chars().any(char::is_control))
        {
            return Some(s.to_string());
        }
    }
    None
}

fn default_auth_files() -> Vec<PathBuf> {
    if let Ok(explicit) = std::env::var("CROLI_AUTH_FILE") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return vec![PathBuf::from(trimmed)];
        }
    }
    let mut out = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        out.push(PathBuf::from(&appdata).join("croli").join("auth.json"));
        let upper = PathBuf::from(&appdata).join("Croli").join("auth.json");
        if !out.contains(&upper) {
            out.push(upper);
        }
    }
    if let Some(home) = crate::creds::home() {
        // macOS 应用数据目录（对应 Windows 的 %APPDATA%），未经真机核实，作为候选之一
        if cfg!(target_os = "macos") {
            let support = home.join("Library").join("Application Support");
            for name in ["croli", "Croli"] {
                let path = support.join(name).join("auth.json");
                if !out.contains(&path) {
                    out.push(path);
                }
            }
        }
        let cfg = home.join(".config").join("croli").join("auth.json");
        if !out.contains(&cfg) {
            out.push(cfg);
        }
    }
    out
}

pub(crate) fn parse_desktop_auth(doc: &Value) -> Option<DesktopAuth> {
    let access_token = clean_secret(doc.get("access_token").and_then(Value::as_str));
    let refresh_token = clean_secret(doc.get("refresh_token").and_then(Value::as_str));
    if access_token.is_none() && refresh_token.is_none() {
        return None;
    }
    let payload = access_token.as_deref().and_then(decode_jwt_payload);
    let user_id = payload
        .as_ref()
        .and_then(|p| clean_secret(p.get("sub").and_then(Value::as_str)))
        .or_else(|| clean_secret(doc.get("user_id").and_then(Value::as_str)))
        .unwrap_or_default();
    let account = payload
        .as_ref()
        .and_then(jwt_account)
        .or_else(|| {
            ["email", "account", "username"]
                .iter()
                .find_map(|k| doc.get(*k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()))
                .map(str::to_string)
        });
    let expires_at = doc
        .get("expires_at")
        .and_then(Value::as_i64)
        .filter(|n| *n > 0)
        .map(|secs| if secs > 10_000_000_000 { secs } else { secs * 1000 })
        .or_else(|| {
            payload
                .as_ref()
                .and_then(|p| p.get("exp").and_then(Value::as_i64))
                .filter(|n| *n > 0)
                .map(|secs| secs * 1000)
        });
    Some(DesktopAuth {
        access_token,
        refresh_token,
        expires_at,
        user_id,
        account,
    })
}

pub(crate) fn read_desktop_auth_from(paths: &[PathBuf]) -> Option<(DesktopAuth, PathBuf)> {
    for path in paths {
        let Ok(raw) = std::fs::read_to_string(path) else {
            continue;
        };
        let Ok(doc) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if let Some(auth) = parse_desktop_auth(&doc) {
            return Some((auth, path.clone()));
        }
    }
    None
}

pub(crate) fn read_desktop_auth() -> Option<(DesktopAuth, PathBuf)> {
    if crate::validation::isolated() {
        return None;
    }
    read_desktop_auth_from(&default_auth_files())
}

pub(crate) fn display_account_for(user_id: &str, account: Option<&str>) -> Option<String> {
    if let Some(acc) = account.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(acc.to_string());
    }
    let uid = user_id.trim();
    if !uid.is_empty() {
        let tail: String = uid.chars().rev().take(8).collect::<String>().chars().rev().collect();
        return Some(format!("Croli ({tail})"));
    }
    None
}

fn display_account(auth: &DesktopAuth) -> Option<String> {
    display_account_for(&auth.user_id, auth.account.as_deref())
}

/// 「检测本机登录」：只读 `%APPDATA%\croli\auth.json`，不发网络请求、不落库。
pub(crate) fn detect() -> LoginDetection {
    let Some((auth, _)) = read_desktop_auth() else {
        return LoginDetection {
            message: Some(
                "未检测到本机 Croli 登录态，请先登录 Croli 客户端，或切换到 API Key 填写 csk_ 网关 Key"
                    .into(),
            ),
            ..Default::default()
        };
    };
    let masked = auth
        .access_token
        .as_deref()
        .or(auth.refresh_token.as_deref())
        .map(crate::connections::mask);
    LoginDetection {
        found: true,
        masked,
        account: display_account(&auth),
        plan: Some("Croli 免费池".into()),
        sources: vec!["本机 Croli 登录态（auth.json）".into()],
        message: None,
    }
}

pub(super) fn blocking_client(timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    crate::net::blocking_builder()
        .timeout(Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "无法创建 Croli HTTP 客户端".into())
}

pub(super) fn upstream_error(body: &Value, status: u16) -> String {
    for ptr in ["/error/message", "/message", "/error_msg", "/error"] {
        if let Some(s) = body
            .pointer(ptr)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let truncated: String = s.chars().take(160).collect();
            return format!("Croli 接口返回 HTTP {status}（{truncated}）");
        }
    }
    match status {
        401 => "Croli 凭证无效或已过期，请重新导入或更换网关 Key".into(),
        403 => "Croli 拒绝访问该资源，请确认账号权限或重试".into(),
        429 => "Croli 接口频率受限，请稍后重试".into(),
        _ => format!("Croli 接口返回 HTTP {status}"),
    }
}

/// 从 `/relay/api/relay/search` 的 JSON 响应里选出指向 `https://ds.croli.net/v1` 的最佳网关 Key。
pub(crate) fn select_relay_key(body: &Value) -> Result<(String, Vec<String>), String> {
    let resources = body
        .get("resources")
        .and_then(Value::as_array)
        .ok_or_else(|| "Croli 资源列表格式无效（缺少 resources）".to_string())?;

    struct Candidate {
        key: String,
        models: Vec<String>,
        core_matches: usize,
        priority_matches: usize,
    }

    let mut all = Vec::new();
    for res in resources {
        let key = clean_secret(
            res.get("sk")
                .and_then(Value::as_str)
                .or_else(|| res.get("apiKey").and_then(Value::as_str)),
        );
        let endpoint = res
            .get("url")
            .and_then(Value::as_str)
            .or_else(|| res.get("endpoint").and_then(Value::as_str))
            .map(|s| s.trim().trim_end_matches('/'))
            .unwrap_or_default();
        let Some(key) = key else { continue };
        if endpoint != GATEWAY_BASE {
            continue;
        }
        let models: Vec<String> = res
            .get("models")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let core_matches = CORE_MODEL_IDS
            .iter()
            .filter(|id| models.iter().any(|m| m == *id))
            .count();
        let priority_matches = PRIORITY_MODELS
            .iter()
            .filter(|id| models.iter().any(|m| m == *id))
            .count();
        all.push(Candidate {
            key,
            models,
            core_matches,
            priority_matches,
        });
    }

    // 优先选覆盖全部核心模型的资源；若上游模型名轮换导致核心模型不全，则退回 ds.croli.net 下模型最多的有效 Key
    all.sort_by(|a, b| {
        let a_full = a.core_matches == CORE_MODEL_IDS.len();
        let b_full = b.core_matches == CORE_MODEL_IDS.len();
        b_full
            .cmp(&a_full)
            .then_with(|| b.core_matches.cmp(&a.core_matches))
            .then_with(|| b.priority_matches.cmp(&a.priority_matches))
            .then_with(|| b.models.len().cmp(&a.models.len()))
    });

    let picked = all
        .into_iter()
        .next()
        .ok_or_else(|| "Croli 免费资源中未找到可用的网关 Key（https://ds.croli.net/v1）".to_string())?;
    Ok((picked.key, order_live_models(&picked.models)))
}

fn is_non_chat_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower.contains("embed")
        || lower.contains("rerank")
        || lower.contains("tts")
        || lower.contains("whisper")
}

/// 按已知核心模型顺序置顶，其余 `/v1/models` 返回的聊天模型保持上游顺序并去重。
pub(crate) fn order_live_models(raw: &[String]) -> Vec<String> {
    let mut cleaned = Vec::new();
    for id in raw {
        let trimmed = id.trim();
        if trimmed.is_empty()
            || trimmed.len() > 256
            || is_non_chat_id(trimmed)
            || cleaned.iter().any(|existing: &String| existing == trimmed)
        {
            continue;
        }
        cleaned.push(trimmed.to_string());
    }
    let mut ordered = Vec::with_capacity(cleaned.len());
    for preferred in PRIORITY_MODELS {
        if let Some(found) = cleaned.iter().find(|id| id.as_str() == preferred) {
            ordered.push(found.clone());
        }
    }
    for id in cleaned {
        if !ordered.contains(&id) {
            ordered.push(id);
        }
    }
    ordered
}

pub(crate) fn extract_live_models(body: &Value) -> Result<Vec<String>, String> {
    let items = body
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "Croli /models 响应缺少 data 数组".to_string())?;
    let raw: Vec<String> = items
        .iter()
        .filter_map(|row| row.get("id").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    let models = order_live_models(&raw);
    if models.is_empty() {
        return Err("Croli /models 未返回可用模型".into());
    }
    Ok(models)
}

pub(crate) fn exchange_relay_key_at(jwt: &str, url: &str) -> Result<(String, Vec<String>), String> {
    let token = clean_secret(Some(jwt)).ok_or("Croli 登录态缺少有效 access_token")?;
    if !looks_like_jwt(&token) {
        return Err("Croli auth.json 中的 access_token 不是有效 JWT".into());
    }
    let ua = croli_device::client_user_agent_blocking();
    let resp = blocking_client(20)?
        .get(url)
        .header("user-agent", &ua)
        .header("accept", "application/json")
        .bearer_auth(&token)
        .send()
        .map_err(|e| format!("连接 Croli 资源接口失败：{}", e.without_url()))?;
    let status = resp.status();
    if status.is_redirection() {
        return Err("Croli 资源接口返回异常重定向，已拒绝发送凭证".into());
    }
    let body: Value = resp.json().unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(upstream_error(&body, status.as_u16()));
    }
    select_relay_key(&body)
}

/// 通过 Clerk 公共客户端续期账户 JWT。
pub(crate) fn refresh_clerk_blocking(
    refresh_token: &str,
    token_url: &str,
) -> Result<(String, Option<String>, i64), (bool, String)> {
    let client = blocking_client(20).map_err(|e| (false, e))?;
    let ua = croli_device::client_user_agent_blocking();
    let resp = client
        .post(token_url)
        .header("user-agent", &ua)
        .header("accept", "application/json")
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", CLERK_CLIENT_ID),
            ("refresh_token", refresh_token),
        ])
        .send()
        .map_err(|e| (false, format!("Clerk 刷新连接失败：{}", e.without_url())))?;
    let status = resp.status();
    if status.is_redirection() {
        return Err((false, "Clerk 刷新返回异常重定向".into()));
    }
    let body: Value = resp.json().unwrap_or(Value::Null);
    if !status.is_success() {
        let invalid_grant = body.get("error").and_then(Value::as_str) == Some("invalid_grant");
        return Err((invalid_grant, upstream_error(&body, status.as_u16())));
    }
    let access = clean_secret(body.get("access_token").and_then(Value::as_str))
        .ok_or_else(|| (false, "Clerk 刷新响应缺少 access_token".to_string()))?;
    let expires_in = body
        .get("expires_in")
        .and_then(Value::as_i64)
        .filter(|n| *n > 0)
        .ok_or_else(|| (false, "Clerk 刷新响应缺少有效 expires_in".to_string()))?;
    let next_refresh = clean_secret(body.get("refresh_token").and_then(Value::as_str));
    let expires_at = chrono::Utc::now().timestamp_millis() + expires_in * 1000;
    Ok((access, next_refresh, expires_at))
}

/// 用 `csk_` 网关 Key 拉取 Croli 实时模型列表（若本机存在已注册设备则自动附带 P-256 签名）。
pub(crate) fn fetch_models_blocking(secret: &str) -> Result<Vec<String>, String> {
    let dev = croli_device::load_any_registered();
    let pair = dev
        .as_ref()
        .map(|d| (d.device_id.as_str(), d.pkcs8_b64.as_str()));
    fetch_models_signed_at(secret, &format!("{GATEWAY_BASE}/models"), pair).map_err(|(_, m)| m)
}

/// 用加密保存的 Croli `Session` 校验并拉取实时模型列表（附带对应账号的设备签名）。
pub(crate) fn fetch_models_for_session(session: &Session) -> Result<Vec<String>, String> {
    let pair = session
        .device_id
        .as_deref()
        .zip(session.device_pkcs8.as_deref());
    let fallback = if pair.is_none() {
        croli_device::load_any_registered()
    } else {
        None
    };
    let effective = pair.or_else(|| {
        fallback
            .as_ref()
            .map(|d| (d.device_id.as_str(), d.pkcs8_b64.as_str()))
    });
    fetch_models_signed_at(&session.gateway_key, &format!("{GATEWAY_BASE}/models"), effective)
        .map_err(|(_, m)| m)
}

pub(crate) fn fetch_models_signed_at(
    secret: &str,
    url: &str,
    device: Option<(&str, &str)>,
) -> Result<Vec<String>, (u16, String)> {
    let key = assert_gateway_key(secret).map_err(|m| (401, m))?;
    let ua = croli_device::client_user_agent_blocking();
    let client = blocking_client(15).map_err(|m| (503, m))?;
    let mut req = client
        .get(url)
        .header("user-agent", &ua)
        .header("accept", "application/json")
        .bearer_auth(&key);
    if let Some((dev_id, pkcs8)) = device {
        let signed = croli_device::sign_request(dev_id, pkcs8, &key, "GET", url, b"")
            .map_err(|m| (500, m))?;
        req = req
            .header("x-croli-device-id", signed.device_id)
            .header("x-croli-timestamp", signed.timestamp)
            .header("x-croli-nonce", signed.nonce)
            .header("x-croli-signature", signed.signature);
    }
    let resp = req
        .send()
        .map_err(|e| (503, format!("无法连接 Croli 网关：{}", e.without_url())))?;
    let status = resp.status();
    if status.is_redirection() {
        return Err((502, "Croli 网关返回异常重定向，已拒绝发送 Key".into()));
    }
    let body: Value = resp.json().unwrap_or(Value::Null);
    if !status.is_success() {
        return Err((status.as_u16(), upstream_error(&body, status.as_u16())));
    }
    extract_live_models(&body).map_err(|m| (502, m))
}

/// 完成已认证 Clerk JWT 的设备注册、网关 Key 换取与实时模型校验（本机导入与浏览器 OAuth 共用）。
pub(crate) fn complete_session(
    jwt_str: &str,
    refresh: Option<String>,
    expires_at: Option<i64>,
    fallback_user_id: Option<&str>,
    fallback_account: Option<String>,
    source_label: &str,
) -> Result<ImportedDesktop, String> {
    let user_id = jwt_sub(jwt_str)
        .or_else(|| fallback_user_id.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
        .ok_or("Croli 登录态缺少可识别的用户身份（sub）")?;
    let client = blocking_client(20)?;
    let mut device = croli_device::ensure_registered_blocking(&client, &user_id, jwt_str, false)?;
    let (gateway_key, relay_models) = exchange_relay_key_at(jwt_str, RELAY_SEARCH_URL)?;
    let models_url = format!("{GATEWAY_BASE}/models");
    let models = match fetch_models_signed_at(
        &gateway_key,
        &models_url,
        Some((&device.device_id, &device.pkcs8_b64)),
    ) {
        Ok(list) => list,
        Err((403, _)) => {
            // 已缓存的设备若在 Croli 侧被撤销，强制重新注册一次再拉模型
            device = croli_device::ensure_registered_blocking(&client, &user_id, jwt_str, true)?;
            fetch_models_signed_at(
                &gateway_key,
                &models_url,
                Some((&device.device_id, &device.pkcs8_b64)),
            )
            .map_err(|(_, m)| m)
            .or_else(|err| if !relay_models.is_empty() { Ok(relay_models) } else { Err(err) })?
        }
        Err(_) if !relay_models.is_empty() => relay_models,
        Err((_, msg)) => return Err(msg),
    };

    let account = fallback_account
        .filter(|s| !s.trim().is_empty())
        .or_else(|| decode_jwt_payload(jwt_str).as_ref().and_then(jwt_account));
    let session = Session {
        gateway_key: gateway_key.clone(),
        access_token: Some(jwt_str.to_string()),
        refresh_token: refresh,
        expires_at,
        user_id: user_id.clone(),
        account: account.clone(),
        device_id: Some(device.device_id),
        device_pkcs8: Some(device.pkcs8_b64),
    };
    let detection = LoginDetection {
        found: true,
        masked: Some(crate::connections::mask(&gateway_key)),
        account: display_account_for(&user_id, account.as_deref()),
        plan: Some("Croli 免费池".into()),
        sources: vec![source_label.to_string()],
        message: None,
    };
    Ok(ImportedDesktop {
        session,
        detection,
        models,
    })
}

/// 一次性导入本机 Croli 登录态：必要时经 Clerk 续期，完成 0.0.18+ P-256 设备注册，换取 `csk_` 网关 Key 并拉取模型列表。
pub(crate) fn import_desktop_session() -> Result<ImportedDesktop, String> {
    let (auth, _) = read_desktop_auth().ok_or_else(|| {
        "未读取到本机 Croli 登录态（auth.json），请先在 Croli 客户端中登录".to_string()
    })?;
    let now = chrono::Utc::now().timestamp_millis();
    let mut jwt = auth.access_token.clone();
    let mut refresh = auth.refresh_token.clone();
    let mut expires_at = auth.expires_at;

    let expired = expires_at.is_some_and(|at| at <= now + 60_000) || jwt.is_none();
    if expired {
        if let Some(rt) = refresh.as_deref() {
            let (new_jwt, new_rt, new_exp) =
                refresh_clerk_blocking(rt, CLERK_TOKEN_URL).map_err(|(_, msg)| msg)?;
            jwt = Some(new_jwt);
            if let Some(nr) = new_rt {
                refresh = Some(nr);
            }
            expires_at = Some(new_exp);
        }
    }

    let jwt_str = jwt.as_deref().ok_or("Croli 登录态缺少 access_token，请在客户端重新登录")?;
    complete_session(
        jwt_str,
        refresh,
        expires_at,
        (!auth.user_id.is_empty()).then_some(auth.user_id.as_str()),
        auth.account.clone(),
        "本机 Croli 登录态（已注册设备并换取网关 Key）",
    )
}

pub(crate) fn try_refresh_clerk_session(session: &Session) -> Option<Session> {
    let mut rt = session
        .refresh_token
        .clone()
        .filter(|s| !s.trim().is_empty())?;
    let mut renewed = refresh_clerk_blocking(&rt, CLERK_TOKEN_URL);
    if let Err((true, _)) = &renewed {
        if let Some(desktop_rt) = desktop_refresh_for_user(&session.user_id, &rt) {
            rt = desktop_rt;
            renewed = refresh_clerk_blocking(&rt, CLERK_TOKEN_URL);
        }
    }
    let (fresh_jwt, next_rt, new_exp) = renewed.ok()?;
    if !session.user_id.is_empty()
        && jwt_sub(&fresh_jwt).as_deref() != Some(session.user_id.as_str())
    {
        return None;
    }
    let mut next = session.clone();
    next.access_token = Some(fresh_jwt);
    next.refresh_token = next_rt.or(Some(rt));
    next.expires_at = Some(new_exp);
    Some(next)
}

/// 保存的会话没有账号展示名（导入本机登录态时 JWT 不带邮箱）时，用 Clerk userinfo 补齐。
/// `sub` 必须与会话的 `user_id` 一致，防止把别人的邮箱写进这个账号。
pub(crate) fn session_with_account(session: &Session) -> Option<Session> {
    if session.account.as_deref().is_some_and(|a| !a.trim().is_empty()) {
        return None;
    }
    let jwt = session.access_token.as_deref().filter(|t| !t.trim().is_empty())?;
    let client = blocking_client(10).ok()?;
    let ua = croli_device::client_user_agent_blocking();
    let resp = client
        .get(CLERK_USERINFO_URL)
        .header("user-agent", &ua)
        .header("accept", "application/json")
        .bearer_auth(jwt)
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().ok()?;
    if !session.user_id.is_empty() && body.get("sub").and_then(Value::as_str) != Some(session.user_id.as_str()) {
        return None;
    }
    let account = jwt_account(&body)?;
    let mut next = session.clone();
    next.account = Some(account);
    Some(next)
}

/// 查积分并在 Clerk 续期时把轮换后的新 `Session` 一并返回，由调用方持久化到数据库，避免单次 refresh_token 丢弃后过期。
pub(crate) fn authorized_quota_with_refresh(session: &Session) -> (QuotaState, Option<Session>) {
    let now = chrono::Utc::now().timestamp_millis();
    let mut current = session.clone();
    let mut updated: Option<Session> = None;
    let mut refreshed = false;
    let expired = current.expires_at.is_some_and(|at| at <= now + 30_000)
        || current.access_token.as_deref().map_or(true, |t| t.trim().is_empty());
    if expired {
        if let Some(next) = try_refresh_clerk_session(&current) {
            current = next.clone();
            updated = Some(next);
            refreshed = true;
        }
    }
    if let Some(next) = session_with_account(&current) {
        current = next.clone();
        updated = Some(next);
    }
    let Some(jwt) = current.access_token.as_deref() else {
        return (
            QuotaState::Unauthorized {
                reason: "Croli 账户会话已过期，请重新浏览器授权或导入登录态".into(),
            },
            updated,
        );
    };
    let state = query_credits_with_jwt(jwt, current.account.clone(), CREDITS_BALANCE_URL);
    if matches!(state, QuotaState::Unauthorized { .. }) && !refreshed {
        if let Some(next) = try_refresh_clerk_session(&current) {
            let retried = query_credits_with_jwt(
                next.access_token.as_deref().unwrap_or_default(),
                next.account.clone(),
                CREDITS_BALANCE_URL,
            );
            return (retried, Some(next));
        }
    }
    (state, updated)
}

/// 供已加密保存的 Croli 订阅账号查询积分与今日免费额度（JWT 过期时自动用 Clerk 续期一次）。
pub(crate) fn authorized_quota(session: &Session) -> QuotaState {
    authorized_quota_with_refresh(session).0
}

/// 本机 Croli 登录态兜底额度查询（未走加密保存路径时）。
pub(crate) fn local_quota() -> QuotaState {
    let Some((auth, _)) = read_desktop_auth() else {
        return QuotaState::Unauthorized {
            reason: "未检测到本机 Croli 登录态，请先在 Croli 客户端登录".into(),
        };
    };
    let Some(jwt) = auth.access_token.as_deref() else {
        return QuotaState::Unauthorized {
            reason: "本机 Croli 登录态缺少 access_token".into(),
        };
    };
    query_credits_with_jwt(jwt, display_account(&auth), CREDITS_BALANCE_URL)
}

/// 检查给定路径下本机 Croli 是否存在同账号且不同的 refresh_token（用于 Clerk `invalid_grant` 单次重试）。
pub(crate) fn desktop_refresh_for_user(expected_user_id: &str, current_refresh: &str) -> Option<String> {
    if expected_user_id.trim().is_empty() {
        return None;
    }
    let (auth, _) = read_desktop_auth()?;
    let sub = auth
        .access_token
        .as_deref()
        .and_then(jwt_sub)
        .unwrap_or(auth.user_id);
    if sub != expected_user_id {
        return None;
    }
    auth.refresh_token
        .filter(|rt| rt != current_refresh && !rt.is_empty())
}

pub(crate) fn is_croli_gateway_base(base: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base.trim()) else {
        return false;
    };
    url.scheme() == "https" && url.host_str() == Some("ds.croli.net")
}

#[allow(dead_code)]
pub(crate) fn is_default_auth_path(path: &Path) -> bool {
    default_auth_files().iter().any(|p| p == path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_jwt(sub: &str, email: &str, exp: i64) -> String {
        let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256","typ":"JWT"}"#);
        let payload = URL_SAFE_NO_PAD.encode(
            json!({"sub": sub, "email": email, "exp": exp}).to_string(),
        );
        format!("{header}.{payload}.signature")
    }

    #[test]
    fn rejects_jwt_when_gateway_key_expected() {
        let jwt = sample_jwt("user_123", "a@example.com", 2_000_000_000);
        assert!(assert_gateway_key(&jwt).is_err());
        assert_eq!(assert_gateway_key("  csk_live_abc123  ").unwrap(), "csk_live_abc123");
    }

    #[test]
    fn selects_best_relay_resource_and_falls_back_when_core_rotates() {
        let body = json!({
            "resources": [
                { "url": "https://other.example/v1", "sk": "csk_other", "models": ["DeepSeek-V4.1-Flash", "claude-opus-5.5"] },
                { "url": "https://ds.croli.net/v1/", "sk": "csk_partial", "models": ["DeepSeek-V4.1-Flash"] },
                { "url": "https://ds.croli.net/v1", "sk": "csk_best", "models": ["DeepSeek-V4.1-Flash", "claude-opus-5.5", "gpt-6.1-sol", "extra-new-model"] }
            ]
        });
        let (key, models) = select_relay_key(&body).unwrap();
        assert_eq!(key, "csk_best");
        assert_eq!(models, vec!["DeepSeek-V4.1-Flash", "gpt-6.1-sol", "claude-opus-5.5", "extra-new-model"]);

        // 核心模型名轮换时也能平滑回退到 ds.croli.net 的有效 Key，不让登录白白失败
        let rotated = json!({
            "resources": [
                { "url": "https://ds.croli.net/v1", "sk": "csk_rotated", "models": ["gpt-6.2-next", "claude-sonnet-5"] }
            ]
        });
        let (key2, models2) = select_relay_key(&rotated).unwrap();
        assert_eq!(key2, "csk_rotated");
        assert_eq!(models2, vec!["claude-sonnet-5", "gpt-6.2-next"]);
    }

    #[test]
    fn extract_live_models_orders_known_first_and_filters_non_chat() {
        let body = json!({
            "data": [
                { "id": "text-embedding-3-large" },
                { "id": "brand-new-model" },
                { "id": "claude-sonnet-5" },
                { "id": "DeepSeek-V4.1-Flash" },
                { "id": "claude-opus-5.5" },
                { "id": "whisper-1" },
                { "id": "claude-opus-5.5" }
            ]
        });
        let list = extract_live_models(&body).unwrap();
        assert_eq!(
            list,
            vec!["DeepSeek-V4.1-Flash", "claude-opus-5.5", "claude-sonnet-5", "brand-new-model"]
        );
    }

    #[test]
    fn wrapped_503_newapi_429_is_classified_as_rate_limited() {
        let body = json!({"error": "newapi unavailable: GET /api/user/2349 returned 429 Too Many Requests"});
        match credits_http_outcome(503, &body, None) {
            QuotaState::RateLimited { reason } => assert!(reason.contains("不影响模型拉取与对话")),
            other => panic!("503 内含 429 应识别为限流退避，实际：{other:?}"),
        }
    }

    #[test]
    fn parse_desktop_auth_decodes_jwt_claims() {
        let jwt = sample_jwt("user_abc987", "dev@croli.test", 1_900_000_000);
        let doc = json!({
            "access_token": jwt,
            "refresh_token": "rt_secret_123",
            "expires_at": 1_900_000_000
        });
        let parsed = parse_desktop_auth(&doc).unwrap();
        assert_eq!(parsed.user_id, "user_abc987");
        assert_eq!(parsed.account.as_deref(), Some("dev@croli.test"));
        assert_eq!(parsed.expires_at, Some(1_900_000_000_000));
    }

    #[test]
    fn parse_credits_quota_builds_trial_and_balance_windows() {
        let body = json!({
            "balance": 2600,
            "trial": {
                "active": true,
                "dailyLimitCredits": 2000,
                "usedCredits": 400,
                "remainingCredits": 1600,
                "nextResetAt": "2026-11-29T00:00:00Z",
                "endsAt": "2026-12-01T00:00:00Z"
            }
        });
        let QuotaState::Ok { windows, plan, account } =
            parse_credits_quota(&body, Some("dev@croli.test".into()))
        else {
            panic!("应解析为 Ok");
        };
        assert_eq!(plan.as_deref(), Some("Croli"));
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].key, "1d");
        assert_eq!(windows[0].used_percent, Some(20.0));
        assert_eq!(windows[1].key, "credits");
        assert_eq!(windows[1].remaining_text.as_deref(), Some("2600 积分"));
        assert_eq!(account.unwrap().email.as_deref(), Some("dev@croli.test"));
    }

    /// 2026-12-10 真实接口只返回 `{"balance": N}`，没有 `trial`：只显示积分余额，不编造今日免费额度。
    #[test]
    fn balance_only_response_shows_just_the_credit_balance() {
        let QuotaState::Ok { windows, account, .. } = parse_credits_quota(&json!({ "balance": 1323 }), None) else {
            panic!("应解析为 Ok");
        };
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].key, "credits");
        assert_eq!(windows[0].remaining_text.as_deref(), Some("1323 积分"));
        let account = account.unwrap();
        assert_eq!(account.amount_ranges.as_ref().map(Vec::len), Some(1));
        assert_eq!(account.expires_at, None);
    }

    #[test]
    fn zero_and_fractional_balances_are_real_values_and_missing_balance_fails() {
        let QuotaState::Ok { windows, .. } = parse_credits_quota(&json!({ "balance": 0 }), None) else {
            panic!("余额为 0 是真实值，不是失败");
        };
        assert_eq!(windows[0].remaining_text.as_deref(), Some("0 积分"));

        let QuotaState::Ok { windows, .. } = parse_credits_quota(&json!({ "balance": 12.5 }), None) else {
            panic!("应解析为 Ok");
        };
        assert_eq!(windows[0].remaining_text.as_deref(), Some("12.50 积分"));

        assert!(matches!(parse_credits_quota(&json!({}), None), QuotaState::Failed { .. }));
        assert!(matches!(parse_credits_quota(&json!({ "balance": "n/a" }), None), QuotaState::Failed { .. }));
    }

    #[test]
    fn ended_or_incomplete_trial_adds_no_free_quota_window() {
        let ended = json!({ "balance": 500, "trial": { "active": false, "dailyLimitCredits": 2000, "usedCredits": 0 } });
        let QuotaState::Ok { windows, account, .. } = parse_credits_quota(&ended, None) else { panic!() };
        assert_eq!(windows.len(), 1);
        assert_eq!(account.unwrap().expires_at, None);

        let no_usage = json!({ "balance": 500, "trial": { "active": true, "dailyLimitCredits": 2000 } });
        let QuotaState::Ok { windows, .. } = parse_credits_quota(&no_usage, None) else { panic!() };
        assert_eq!(windows.len(), 1, "缺少已用量时不猜今日额度");
    }

    #[test]
    fn ledger_keeps_latest_five_entries_with_known_labels_and_real_amounts() {
        let body = json!({
            "items": [
                { "id": 6, "creditsDelta": 100, "reason": "daily_checkin", "label": "{\"en\":\"Daily check-in\",\"zh-CN\":\"每日签到\"}", "createdAt": "2026-12-10T08:13:46Z" },
                { "id": 5, "creditsDelta": -30.5, "reason": "usage", "label": "{\"zh-CN\":\"模型调用\",\"en\":\"Usage\"}", "createdAt": "2026-12-10T07:00:00Z" },
                { "id": 4, "creditsDelta": 2500, "reason": "invite_reward", "createdAt": "2026-11-29T11:06:40Z" },
                { "id": 3, "creditsDelta": 0, "reason": "ops_task_reward", "createdAt": "2026-11-28T00:00:00Z" },
                { "id": 2, "creditsDelta": 50, "reason": "something_new", "createdAt": "2026-11-27T00:00:00Z" },
                { "id": 1, "creditsDelta": 8, "createdAt": "" },
                { "id": 0, "creditsDelta": 200, "reason": "ops_task_reward", "createdAt": "2026-11-26T00:00:00Z" },
                { "id": -1, "creditsDelta": 200, "reason": "ops_task_reward", "createdAt": "2026-11-25T00:00:00Z" }
            ]
        });
        let items = parse_ledger(&body);
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels, ["每日签到", "模型调用", "邀请奖励", "其他入账", "任务奖励"]);
        assert_eq!(items[0].amount, 100.0);
        assert_eq!(items[1].amount, -30.5);
        assert_eq!(items[0].at, "2026-12-10T08:13:46Z");
        assert!(items.iter().all(|i| i.unit == "积分"), "0 金额与缺时间的条目被跳过，最多 5 条");
        assert!(parse_ledger(&json!({})).is_empty());
        assert!(parse_ledger(&json!({ "items": "x" })).is_empty());
    }

    #[test]
    fn ledger_is_attached_only_to_successful_quota_and_never_hides_the_balance() {
        let state = parse_credits_quota(&json!({ "balance": 1423 }), None);
        let QuotaState::Ok { account, .. } = state else { panic!() };
        assert!(account.unwrap().recent_activity.is_none(), "解析本身不带账单，由查询流程另行附加");
        let failed = with_recent_activity(QuotaState::Failed { reason: "x".into() }, "jwt");
        assert!(matches!(failed, QuotaState::Failed { .. }), "非成功状态原样返回，不额外请求账单");
    }

    #[test]
    fn session_with_account_skips_sessions_that_already_have_a_name() {
        let named = Session {
            gateway_key: "csk_x".into(),
            access_token: Some("t".into()),
            refresh_token: None,
            expires_at: None,
            user_id: "user_1".into(),
            account: Some("dev@croli.test".into()),
            device_id: None,
            device_pkcs8: None,
        };
        assert!(session_with_account(&named).is_none(), "已有账号名不再请求 userinfo");
        let no_token = Session { account: None, access_token: None, ..named };
        assert!(session_with_account(&no_token).is_none(), "没有 access_token 不发请求");
    }
}
