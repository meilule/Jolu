//! MiniMax Code（国内版 `cn` / 国际版 `global`）OAuth 2.0 设备码 + PKCE 登录与签名账号客户端。
//!
//! 协议参考 MIT 开源插件 `magpie-community/plugins`（`packages/minimax/index.mjs`）：
//! - 使用 OAuth2 Device Flow + PKCE（`client_id = "mcode-public"`, `scope = "agent.default"`, `audience = "agent-backend"`）；
//! - 国内站：`account.minimax.cn` / `agent.minimax.cn` / `agent.minimaxi.com` / `www.minimaxi.com`；
//! - 国际站：`account.minimax.io` / `agent.minimax.io` / `platform.minimax.io`；
//! - 所有对站点主机的请求均禁止跨主机重定向（Akamai 会把内地访问 `.io` 307 跳转到国内站导致伪 401）；
//! - 账号 API 携带 MiniMax Code 签名头（`yy`、`x-timestamp`、`x-signature`），中国站 `agent.minimaxi.com`
//!   网络不可达时自动回落同协议 `agent.minimax.cn`；
//! - Refresh Token 为一次性轮换，进程内按 `(edition, refresh_token)` 串行化并缓存最新令牌，防止并发互踢。

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use md5::Md5;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use url::Url;

const CLIENT_ID: &str = "mcode-public";
const SCOPE: &str = "agent.default";
const AUDIENCE: &str = "agent-backend";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const SIGN_SECRET: &str = "I*7Cf%WZ#S&%1RlZJ&C2";
const SIGN_IN_LIFE: Duration = Duration::from_secs(600);
pub(crate) const EARLY_REFRESH_MS: i64 = 120_000;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Site {
    pub(crate) edition: &'static str,
    pub(crate) name: &'static str,
    pub(crate) region: &'static str,
    pub(crate) lang: &'static str,
    pub(crate) account: &'static str,
    pub(crate) llm: &'static str,
    pub(crate) agent: &'static str,
    pub(crate) agent_fallback: Option<&'static str>,
    pub(crate) platform: &'static str,
}

pub(crate) const SITE_CN: Site = Site {
    edition: "cn",
    name: "MiniMax Code 国内版",
    region: "cn",
    lang: "zh",
    account: "https://account.minimax.cn",
    llm: "https://agent.minimax.cn",
    agent: "https://agent.minimaxi.com",
    agent_fallback: Some("https://agent.minimax.cn"),
    platform: "https://www.minimaxi.com",
};

pub(crate) const SITE_GLOBAL: Site = Site {
    edition: "global",
    name: "MiniMax Code 国际版",
    region: "en",
    lang: "en",
    account: "https://account.minimax.io",
    llm: "https://agent.minimax.io",
    agent: "https://agent.minimax.io",
    agent_fallback: None,
    platform: "https://platform.minimax.io",
};

pub(crate) fn site_for(edition: &str) -> &'static Site {
    if edition.eq_ignore_ascii_case("global") {
        &SITE_GLOBAL
    } else {
        &SITE_CN
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Session {
    pub(crate) edition: String,
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    pub(crate) expires_at_ms: i64,
    pub(crate) user_id: String,
    #[serde(default)]
    pub(crate) account: Option<String>,
}

pub(crate) struct Pending {
    pub(crate) edition: String,
    pub(crate) login_url: String,
    pub(crate) user_code: String,
    verifier: String,
    poll_key: String,
    poll_value: String,
    interval_ms: u64,
    next_poll: Instant,
    deadline: Instant,
}

#[derive(Clone)]
struct RenewedToken {
    access: String,
    refresh: String,
    expires_at_ms: i64,
}

static REFRESH_LOCK: LazyLock<Mutex<HashMap<String, RenewedToken>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn md5_hex(input: &str) -> String {
    let mut hasher = Md5::new();
    md5::Digest::update(&mut hasher, input.as_bytes());
    format!("{:x}", md5::Digest::finalize(hasher))
}

fn percent_encode_uri_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => {
                out.push(byte as char)
            }
            _ => {
                use std::fmt::Write as _;
                let _ = write!(&mut out, "%{byte:02X}");
            }
        }
    }
    out
}

fn no_redirect_client(timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    crate::net::blocking_builder()
        .timeout(Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "无法初始化 MiniMax 网络客户端".to_string())
}

fn check_cross_host_redirect(site: &Site, req_url: &str, resp: &reqwest::blocking::Response) -> Result<(), String> {
    if !resp.status().is_redirection() {
        return Ok(());
    }
    let Some(loc) = resp.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()) else {
        return Ok(());
    };
    let Ok(from) = Url::parse(req_url) else { return Ok(()) };
    let Ok(to) = from.join(loc) else { return Ok(()) };
    if from.host_str() != to.host_str() {
        let hint = if site.region == "en" {
            "MiniMax 国际站在中国内地网络会被重定向到国内站，请配置境外代理后重试"
        } else {
            "MiniMax 将请求重定向到其他区域站点，请检查代理区域设置"
        };
        return Err(format!(
            "{} 被重定向到 {}（HTTP {}），令牌不可跨区使用；{hint}",
            site.name,
            to.host_str().unwrap_or("其他主机"),
            resp.status().as_u16()
        ));
    }
    Ok(())
}

fn post_form(site: &Site, url: &str, pairs: &[(&str, &str)], timeout_secs: u64) -> Result<(u16, Value), String> {
    let client = no_redirect_client(timeout_secs)?;
    let resp = client
        .post(url)
        .header("Accept", "application/json")
        .form(pairs)
        .send()
        .map_err(|_| format!("无法连接 {} 授权服务，请检查网络或代理", site.name))?;
    check_cross_host_redirect(site, url, &resp)?;
    let status = resp.status().as_u16();
    let text = resp.text().unwrap_or_default();
    let body: Value = serde_json::from_str(&text)
        .map_err(|_| format!("{} 授权服务响应无法解析（HTTP {status}）", site.name))?;
    Ok((status, body))
}

fn decode_jwt_claims(token: &str) -> Option<Value> {
    let part = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(part.trim_end_matches('=')).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn str_field(obj: &Value, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn pos_i64(obj: &Value, key: &str) -> Option<i64> {
    obj.get(key).and_then(Value::as_i64).filter(|n| *n > 0)
}

fn random_b64url(len: usize) -> Result<String, String> {
    let mut buf = vec![0u8; len];
    getrandom::getrandom(&mut buf).map_err(|_| "无法生成 PKCE 随机数".to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

/// 发起 MiniMax Code OAuth2 设备码 + PKCE 授权。
pub(crate) fn begin(edition: &str) -> Result<Pending, String> {
    if crate::validation::isolated() {
        return Err("隔离验收不创建真实 MiniMax Code 授权".into());
    }
    let site = site_for(edition);
    let verifier = random_b64url(32)?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let url = format!("{}/oauth2/device/code", site.account);
    let (status, body) = post_form(
        site,
        &url,
        &[
            ("client_id", CLIENT_ID),
            ("scope", SCOPE),
            ("audience", AUDIENCE),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ],
        20,
    )?;
    if status >= 400 || str_field(&body, "error").is_some() {
        let code = str_field(&body, "error").unwrap_or_else(|| format!("HTTP {status}"));
        return Err(format!("{} 发起设备授权失败：{code}", site.name));
    }
    let user_code = str_field(&body, "user_code").ok_or("MiniMax 未返回 user_code")?;
    let device_code = str_field(&body, "device_code");
    let expired_in = pos_i64(&body, "expired_in");
    let by_user = device_code.is_none() && expired_in.is_some();
    let uri = str_field(&body, "verification_uri_complete")
        .or_else(|| str_field(&body, "verification_uri"))
        .or_else(|| str_field(&body, "verification_url"))
        .filter(|s| s.starts_with("https://"))
        .ok_or("MiniMax 未返回有效授权页地址")?;
    let (poll_key, poll_value) = if let Some(dc) = device_code {
        ("device_code".to_string(), dc)
    } else if by_user {
        ("user_code".to_string(), user_code.clone())
    } else {
        return Err("MiniMax 设备授权响应缺少 device_code".into());
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let expires_secs = pos_i64(&body, "expires_in")
        .or_else(|| {
            expired_in.map(|v| {
                if v < 1_000_000_000_000 { v } else { ((v - now_ms) / 1000).max(60) }
            })
        })
        .unwrap_or(SIGN_IN_LIFE.as_secs() as i64)
        .clamp(60, SIGN_IN_LIFE.as_secs() as i64) as u64;
    let raw_interval = pos_i64(&body, "interval").unwrap_or(5) as u64;
    let interval_ms = if by_user && body.get("interval").is_some() {
        raw_interval.clamp(1500, 15_000)
    } else {
        (raw_interval * 1000).clamp(2000, 15_000)
    };
    Ok(Pending {
        edition: site.edition.to_string(),
        login_url: uri,
        user_code,
        verifier,
        poll_key,
        poll_value,
        interval_ms,
        next_poll: Instant::now() + Duration::from_millis(interval_ms),
        deadline: Instant::now() + Duration::from_secs(expires_secs),
    })
}

/// 构造 MiniMax Code 账号 API 签名请求头（`yy` + `x-timestamp` + `x-signature`）。
pub(crate) fn build_signed_request(
    site: &Site,
    origin: &str,
    path: &str,
    access: &str,
    user_id: &str,
    extra_query: &[(&str, &str)],
    body: Option<&Value>,
    now_ms: i64,
) -> Result<(String, Vec<(&'static str, String)>, Option<String>), String> {
    let mut url = Url::parse(&format!("{}{path}", origin.trim_end_matches('/')))
        .map_err(|_| "MiniMax 账号接口地址无效".to_string())?;
    let tz_offset = chrono::Local::now().offset().local_minus_utc();
    let uid = if user_id.trim().is_empty() { "0" } else { user_id.trim() };
    let mut pairs: Vec<(&str, String)> = vec![
        ("device_platform", "mcode".into()),
        ("biz_id", "3".into()),
        ("app_id", "3001".into()),
        ("version_code", "22201".into()),
    ];
    for (k, v) in extra_query {
        if let Some(slot) = pairs.iter_mut().find(|(ek, _)| ek == k) {
            slot.1 = (*v).to_string();
        } else {
            pairs.push((*k, (*v).to_string()));
        }
    }
    pairs.extend([
        ("unix", now_ms.to_string()),
        ("timezone_offset", tz_offset.to_string()),
        ("sys_language", site.lang.into()),
        ("lang", site.lang.into()),
        ("device_id", "0".into()),
        ("os_name", if cfg!(windows) { "win32" } else { "darwin" }.into()),
        ("browser_name", "mcode".into()),
        ("user_id", uid.into()),
        ("client", "mcode".into()),
    ]);
    {
        let mut qp = url.query_pairs_mut();
        for (k, v) in &pairs {
            qp.append_pair(k, v);
        }
    }
    let path_and_query = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    };
    let ts = now_ms / 1000;
    let body_json = body.map(|v| v.to_string());
    let now_md5 = md5_hex(&now_ms.to_string());
    let yy_payload = body_json.as_deref().unwrap_or("{}");
    let yy = md5_hex(&format!(
        "{}_{}{}ooui",
        percent_encode_uri_component(&path_and_query),
        yy_payload,
        now_md5
    ));
    let x_sig = match body_json.as_deref() {
        Some(j) => md5_hex(&format!("{ts}{SIGN_SECRET}{j}")),
        None => md5_hex(&format!("{ts}{SIGN_SECRET}")),
    };
    let headers = vec![
        ("Accept", "application/json".to_string()),
        ("Content-Type", "application/json".to_string()),
        ("User-Agent", "MiniMaxCode".to_string()),
        ("Authorization", format!("Bearer {access}")),
        ("yy", yy),
        ("x-timestamp", ts.to_string()),
        ("x-signature", x_sig),
    ];
    Ok((url.into(), headers, body_json))
}

#[derive(Debug)]
pub(crate) enum AccountCallErr {
    Unauthorized(String),
    Failed(String),
    HttpStatus(u16, String),
}

impl AccountCallErr {
    pub(crate) fn has_http_code(&self, expected_status: u16, expected_code: &str) -> bool {
        matches!(self, Self::HttpStatus(status, msg) if *status == expected_status && msg.contains(&format!("code {expected_code}")))
    }
}

pub(crate) fn extract_error_code(text: &str) -> Option<String> {
    let env: Value = serde_json::from_str(text).ok()?;
    for ptr in ["/statusInfo/code", "/base_resp/status_code", "/code"] {
        let Some(v) = env.pointer(ptr) else { continue };
        if let Some(n) = v.as_i64().filter(|n| *n != 0) {
            return Some(n.to_string());
        }
        if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty() && *s != "0") {
            return Some(s.to_string());
        }
    }
    None
}

/// 查询账号是否持有有效付费 Token Plan（对应上游 `hasPaidPlan`：`coding_plan/remains`）。
/// 返回 `Some(true)` 有有效套餐、`Some(false)` 无有效套餐（2062）、`None` 接口无法确认。
pub(crate) fn has_active_paid_plan(site: &Site, access: &str) -> Option<bool> {
    let client = no_redirect_client(15).ok()?;
    let url = format!("{}/v1/api/openplatform/coding_plan/remains", site.platform.trim_end_matches('/'));
    let resp = client
        .get(&url)
        .header("Accept", "application/json")
        .header("Authorization", format!("Bearer {access}"))
        .send()
        .ok()?;
    check_cross_host_redirect(site, &url, &resp).ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().ok()?;
    let code = body.pointer("/base_resp/status_code").and_then(Value::as_i64).unwrap_or(0);
    if code == 2062 {
        return Some(false);
    }
    if code == 0 && body.get("model_remains").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
        return Some(true);
    }
    None
}

/// 发起带签名的 MiniMax 账号 API 请求（中国站自动在 `agent.minimaxi.com` 与 `agent.minimax.cn` 之间传输容错）。
pub(crate) fn signed_account_call(
    site: &Site,
    path: &str,
    access: &str,
    user_id: &str,
    extra_query: &[(&str, &str)],
    body: Option<&Value>,
) -> Result<Value, AccountCallErr> {
    let client = no_redirect_client(15).map_err(AccountCallErr::Failed)?;
    let send_at = |origin: &str| -> Result<Result<reqwest::blocking::Response, String>, AccountCallErr> {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let (url, headers, payload) =
            build_signed_request(site, origin, path, access, user_id, extra_query, body, now_ms)
                .map_err(AccountCallErr::Failed)?;
        let mut req = match &payload {
            Some(_) => client.post(&url),
            None => client.get(&url),
        };
        for (k, v) in headers {
            req = req.header(k, v);
        }
        if let Some(j) = payload {
            req = req.body(j);
        }
        match req.send() {
            Ok(r) => {
                check_cross_host_redirect(site, &url, &r).map_err(AccountCallErr::Failed)?;
                Ok(Ok(r))
            }
            Err(e) if e.is_timeout() => Err(AccountCallErr::Failed(format!("{} 接口请求超时（15 秒）", site.name))),
            Err(e) => Ok(Err(e.without_url().to_string())),
        }
    };

    let resp = match send_at(site.agent)? {
        Ok(r) => r,
        Err(first_err) => {
            if let Some(alt) = site.agent_fallback.filter(|a| *a != site.agent) {
                match send_at(alt)? {
                    Ok(r) => r,
                    Err(_) => return Err(AccountCallErr::Failed(format!("无法连接 {} 账号服务：{first_err}", site.name))),
                }
            } else {
                return Err(AccountCallErr::Failed(format!("无法连接 {} 账号服务：{first_err}", site.name)));
            }
        }
    };
    let status = resp.status().as_u16();
    if status == 401 || status == 403 {
        return Err(AccountCallErr::Unauthorized(format!(
            "{} 登录态被拒绝（HTTP {status}），请重新授权",
            site.name
        )));
    }
    let text = resp.text().unwrap_or_default();
    if status >= 300 {
        let msg = match extract_error_code(&text) {
            Some(code) => format!("{} 接口返回 HTTP {status}（code {code}）", site.name),
            None => format!("{} 接口返回 HTTP {status}", site.name),
        };
        return Err(AccountCallErr::HttpStatus(status, msg));
    }
    let env: Value = serde_json::from_str(&text)
        .map_err(|_| AccountCallErr::Failed(format!("{} 接口返回无法解析", site.name)))?;
    if let Some(si_code) = env.pointer("/statusInfo/code").and_then(Value::as_i64) {
        if si_code != 0 {
            if si_code == 1000048 {
                return Err(AccountCallErr::Unauthorized(format!("{} 登录已失效，请重新授权", site.name)));
            }
            return Err(AccountCallErr::Failed(format!("{} 接口返回状态码 {si_code}", site.name)));
        }
    }
    if let Some(br_code) = env.pointer("/base_resp/status_code").and_then(Value::as_i64) {
        if br_code != 0 {
            return Err(AccountCallErr::Failed(format!("{} 接口返回业务码 {br_code}", site.name)));
        }
    }
    Ok(env)
}

pub(crate) fn fetch_identity(site: &Site, access: &str) -> Result<(String, Option<String>), AccountCallErr> {
    let env = signed_account_call(site, "/v1/api/user/info", access, "", &[], None)?;
    let user = env
        .pointer("/data/userInfo")
        .or_else(|| env.pointer("/data/user_info"))
        .or_else(|| env.get("userInfo"))
        .or_else(|| env.get("user_info"))
        .unwrap_or(&Value::Null);
    let uid = str_field(user, "realUserID")
        .or_else(|| str_field(user, "real_user_id"))
        .ok_or_else(|| AccountCallErr::Failed("MiniMax 用户接口未返回 realUserID".into()))?;
    let display = ["userEmail", "email", "userMail", "user_email", "name", "userName", "user_name"]
        .iter()
        .find_map(|k| str_field(user, k));
    Ok((uid, display))
}

/// 单次轮询 MiniMax 设备码授权状态。
pub(crate) fn poll(pending: &mut Pending) -> Result<Option<Session>, String> {
    if Instant::now() >= pending.deadline {
        return Err("MiniMax 设备码已过期，请重新发起授权".into());
    }
    if Instant::now() < pending.next_poll {
        return Ok(None);
    }
    let site = site_for(&pending.edition);
    let url = format!("{}/oauth2/token", site.account);
    let (status, body) = match post_form(
        site,
        &url,
        &[
            ("grant_type", DEVICE_GRANT),
            (pending.poll_key.as_str(), pending.poll_value.as_str()),
            ("client_id", CLIENT_ID),
            ("code_verifier", pending.verifier.as_str()),
        ],
        15,
    ) {
        Ok(res) => res,
        Err(_) => {
            pending.next_poll = Instant::now() + Duration::from_millis(pending.interval_ms);
            return Ok(None);
        }
    };
    let err_code = str_field(&body, "error");
    let body_status = str_field(&body, "status");
    if err_code.as_deref() == Some("authorization_pending") || body_status.as_deref() == Some("pending") {
        pending.next_poll = Instant::now() + Duration::from_millis(pending.interval_ms);
        return Ok(None);
    }
    if err_code.as_deref() == Some("slow_down") || body_status.as_deref() == Some("slow_down") {
        pending.interval_ms = (pending.interval_ms + 5000).min(20_000);
        pending.next_poll = Instant::now() + Duration::from_millis(pending.interval_ms);
        return Ok(None);
    }
    if matches!(err_code.as_deref(), Some("access_denied"))
        || matches!(body_status.as_deref(), Some("denied" | "access_denied"))
    {
        return Err("MiniMax 授权已被用户拒绝".into());
    }
    if matches!(err_code.as_deref(), Some("expired_token"))
        || matches!(body_status.as_deref(), Some("expired" | "expired_token"))
    {
        return Err("MiniMax 设备码已过期，请重新发起授权".into());
    }
    if status >= 400 || err_code.is_some() {
        let code = err_code.unwrap_or_else(|| format!("HTTP {status}"));
        return Err(format!("{} 授权失败：{code}", site.name));
    }
    let access_token = str_field(&body, "access_token").ok_or("MiniMax 未返回 access_token")?;
    let refresh_token = str_field(&body, "refresh_token").unwrap_or_default();
    let expires_in = pos_i64(&body, "expires_in").unwrap_or(3600);
    let expires_at_ms = chrono::Utc::now().timestamp_millis() + expires_in * 1000;
    let claims = decode_jwt_claims(&access_token).unwrap_or(Value::Null);
    let (user_id, account) = match fetch_identity(site, &access_token) {
        Ok((uid, name)) => (uid, name),
        Err(_) => (
            str_field(&claims, "account_id")
                .or_else(|| str_field(&claims, "sub"))
                .ok_or("无法识别 MiniMax 账号标识")?,
            None,
        ),
    };
    Ok(Some(Session {
        edition: site.edition.to_string(),
        access_token,
        refresh_token,
        expires_at_ms,
        user_id,
        account,
    }))
}

/// 串行化刷新一次性 Refresh Token：同一旧 token 在本进程内绝不发出第二次刷新请求。
pub(crate) fn refresh_session(session: &Session) -> Result<Session, String> {
    if session.refresh_token.trim().is_empty() {
        return Err("MiniMax 会话缺少 Refresh Token，请重新授权".into());
    }
    let site = site_for(&session.edition);
    let key = format!("{}\n{}", site.edition, session.refresh_token);
    let mut guard = REFRESH_LOCK.lock().map_err(|_| "刷新锁不可用".to_string())?;
    if let Some(hit) = guard.get(&key) {
        let mut next = session.clone();
        next.access_token = hit.access.clone();
        next.refresh_token = hit.refresh.clone();
        next.expires_at_ms = hit.expires_at_ms;
        return Ok(next);
    }
    let url = format!("{}/oauth2/token", site.account);
    let (status, body) = post_form(
        site,
        &url,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", session.refresh_token.as_str()),
            ("client_id", CLIENT_ID),
            ("scope", SCOPE),
            ("audience", AUDIENCE),
        ],
        20,
    )?;
    let err_code = str_field(&body, "error");
    if status == 400 && err_code.as_deref() == Some("invalid_grant") {
        return Err(format!("{} 登录已失效（invalid_grant），请重新授权", site.name));
    }
    if status >= 400 || err_code.is_some() {
        let code = err_code.unwrap_or_else(|| format!("HTTP {status}"));
        return Err(format!("{} 刷新令牌失败：{code}", site.name));
    }
    let access = str_field(&body, "access_token").ok_or("MiniMax 刷新未返回 access_token")?;
    let refresh = str_field(&body, "refresh_token").unwrap_or_else(|| session.refresh_token.clone());
    let expires_in = pos_i64(&body, "expires_in").unwrap_or(3600);
    let expires_at_ms = chrono::Utc::now().timestamp_millis() + expires_in * 1000;
    guard.insert(
        key,
        RenewedToken {
            access: access.clone(),
            refresh: refresh.clone(),
            expires_at_ms,
        },
    );
    let mut next = session.clone();
    next.access_token = access;
    next.refresh_token = refresh;
    next.expires_at_ms = expires_at_ms;
    Ok(next)
}

pub(crate) fn verify_session(edition: &str, session: &Session) -> Result<(), String> {
    let site = site_for(edition);
    if session.access_token.trim().is_empty() || session.user_id.trim().is_empty() {
        return Err("MiniMax Code 授权凭据不完整，请重新授权".into());
    }
    fetch_identity(site, &session.access_token)
        .map(|_| ())
        .map_err(|e| match e {
            AccountCallErr::Unauthorized(m) | AccountCallErr::Failed(m) | AccountCallErr::HttpStatus(_, m) => m,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_request_produces_deterministic_md5_yy_and_signature() {
        let (url, headers, body) = build_signed_request(
            &SITE_CN,
            "https://agent.minimaxi.com",
            "/v1/api/user/info",
            "tok-1",
            "10086",
            &[],
            None,
            1_700_000_000_000,
        )
        .unwrap();
        assert!(url.contains("device_platform=mcode"));
        assert!(url.contains("user_id=10086"));
        assert!(body.is_none());
        let map: HashMap<_, _> = headers.into_iter().collect();
        assert_eq!(map["x-timestamp"], "1700000000");
        assert_eq!(map["x-signature"], md5_hex(&format!("1700000000{SIGN_SECRET}")));
        assert_eq!(map["yy"].len(), 32);
    }

    #[test]
    fn extract_error_code_reads_status_info_and_base_resp_codes() {
        assert_eq!(
            extract_error_code(r#"{"statusInfo":{"code":1406011050,"message":"paid only"}}"#).as_deref(),
            Some("1406011050")
        );
        assert_eq!(
            extract_error_code(r#"{"base_resp":{"status_code":"1406011050"}}"#).as_deref(),
            Some("1406011050")
        );
        assert_eq!(extract_error_code(r#"{"statusInfo":{"code":0}}"#), None);
        assert_eq!(extract_error_code("not json"), None);
    }
}
