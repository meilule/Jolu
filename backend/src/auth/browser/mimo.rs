//! 小米 MiMo 订阅账号登录（小米账号长轮询扫码/网页授权 + 会话 Cookie 签发）。
//!
//! 协议参考 MIT 开源插件 `magpie-community/plugins`（`packages/mimo/index.mjs`）：
//! 1. 向 `mimo-server-sgp.xiaomimimo.com/api/user/xiaomi/me` 探测 `sid` 与 `callback`；
//! 2. 调用 `account.xiaomi.com/longPolling/loginUrl` 获取登录页地址与长轮询 `lp` 地址；
//! 3. 打开系统默认浏览器供用户扫码或密码登录，后台轮询 `lp` 拿到 `passToken`；
//! 4. 携 `passToken` 沿 MiMo 服务器 `/user/xiaomi/me → serviceLogin → /sts` 重定向链换取 24h 会话 Cookie，
//!    并按服务端返回的 `region`（SGP / RU / IN）自动切换到对应区域主机。
//!
//! 凭据仅在 Rust 后端保存与 DPAPI 加密，绝不传给前端或写入日志。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use url::Url;

pub(crate) const ACCOUNT_ORIGIN: &str = "https://account.xiaomi.com";
pub(crate) const PLATFORM_ORIGIN: &str = "https://platform.xiaomimimo.com";
pub(crate) const DEFAULT_REGION: &str = "SGP";
pub(crate) const APP_VERSION: &str = "26.929.292248";
pub(crate) const SOURCE_HEADER: &str = "mimocode-cli-free";
pub(crate) const USER_AGENT: &str =
    "miNative PC/Normal Windows_NT/10.0.26100 SDKV/1.0.0 DEVT/PC DEVS/Windows APP/miaccount_desktop APPV/0.1.0";
pub(crate) const RENEW_AFTER_MS: i64 = 24 * 60 * 60 * 1000;
const SIGN_IN_LIFE: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Session {
    pub(crate) user_id: String,
    #[serde(default)]
    pub(crate) c_user_id: String,
    pub(crate) pass_token: String,
    pub(crate) device_id: String,
    pub(crate) region: String,
    pub(crate) base: String,
    #[serde(default)]
    pub(crate) cookies: HashMap<String, String>,
    #[serde(default)]
    pub(crate) expires_at_ms: i64,
    #[serde(default)]
    pub(crate) account: Option<String>,
}

pub(crate) struct Pending {
    pub(crate) login_url: String,
    lp_url: String,
    device_id: String,
    deadline: Instant,
}

pub(crate) fn base_of_region(region: &str) -> Option<&'static str> {
    match region.trim().to_ascii_uppercase().as_str() {
        "SGP" => Some("https://mimo-server-sgp.xiaomimimo.com/api"),
        "RU" => Some("https://mimo-server-ru.xiaomimimo.com/api"),
        "IN" => Some("https://mimo-server-in.xiaomimimo.com/api"),
        _ => None,
    }
}

fn new_device_id() -> Result<String, String> {
    let mut buf = [0u8; 16];
    getrandom::getrandom(&mut buf).map_err(|_| "无法生成 MiMo 设备标识".to_string())?;
    let mut out = String::from("pc_");
    for b in buf {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

/// 剥离小米账号接口的 `&&&START&&&` 防劫持前缀后解析 JSON。
pub(crate) fn parse_account_json(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    let body = trimmed.strip_prefix("&&&START&&&").unwrap_or(trimmed);
    serde_json::from_str(body).ok()
}

/// 按固定顺序拼接 Cookie 请求头（serviceToken / userId / cUserId 优先）。
pub(crate) fn cookie_header(cookies: &HashMap<String, String>) -> String {
    let priority = ["serviceToken", "userId", "cUserId"];
    let mut parts = Vec::with_capacity(cookies.len());
    for key in priority {
        if let Some(val) = cookies.get(key) {
            parts.push(format!("{key}={val}"));
        }
    }
    let mut rest: Vec<(&String, &String)> = cookies
        .iter()
        .filter(|(k, _)| !priority.contains(&k.as_str()))
        .collect();
    rest.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in rest {
        parts.push(format!("{k}={v}"));
    }
    parts.join("; ")
}

/// 轻量内存 CookieJar，用于跟踪小米账号重定向换票链。
#[derive(Default)]
pub(crate) struct CookieJar {
    items: Vec<JarCookie>,
}

struct JarCookie {
    name: String,
    value: String,
    domain: String,
    host_only: bool,
    path: String,
    secure: bool,
}

impl CookieJar {
    pub(crate) fn seed(&mut self, origin_url: &str, name: &str, value: &str) {
        if value.trim().is_empty() {
            return;
        }
        let Ok(u) = Url::parse(origin_url) else { return };
        let Some(host) = u.host_str() else { return };
        self.put(
            JarCookie {
                name: name.to_string(),
                value: value.to_string(),
                domain: host.to_ascii_lowercase(),
                host_only: false,
                path: "/".to_string(),
                secure: false,
            },
            false,
        );
    }

    fn put(&mut self, c: JarCookie, gone: bool) {
        self.items
            .retain(|o| !(o.name == c.name && o.domain == c.domain && o.path == c.path));
        if !gone {
            self.items.push(c);
        }
    }

    pub(crate) fn take(&mut self, headers: &reqwest::header::HeaderMap, req_url: &Url) {
        let Some(req_host) = req_url.host_str().map(str::to_ascii_lowercase) else {
            return;
        };
        let default_path = match req_url.path().rfind('/') {
            Some(idx) if idx > 0 => req_url.path()[..idx].to_string(),
            _ => "/".to_string(),
        };
        for raw in headers.get_all(reqwest::header::SET_COOKIE) {
            let Ok(line) = raw.to_str() else { continue };
            let mut parts = line.split(';');
            let Some(pair) = parts.next() else { continue };
            let Some((name, value)) = pair.split_once('=') else { continue };
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            let mut cookie = JarCookie {
                name: name.to_string(),
                value: value.trim().to_string(),
                domain: req_host.clone(),
                host_only: true,
                path: default_path.clone(),
                secure: false,
            };
            let mut gone = false;
            for attr in parts {
                let (k, v) = attr.split_once('=').unwrap_or((attr, ""));
                let k = k.trim().to_ascii_lowercase();
                let v = v.trim();
                match k.as_str() {
                    "domain" if !v.is_empty() => {
                        let d = v.trim_start_matches('.').to_ascii_lowercase();
                        if req_host == d || req_host.ends_with(&format!(".{d}")) {
                            cookie.domain = d;
                            cookie.host_only = false;
                        }
                    }
                    "path" if v.starts_with('/') => cookie.path = v.to_string(),
                    "secure" => cookie.secure = true,
                    "max-age" if v.parse::<i64>().is_ok_and(|n| n <= 0) => gone = true,
                    _ => {}
                }
            }
            self.put(cookie, gone);
        }
    }

    pub(crate) fn cookies_for(&self, url: &Url) -> HashMap<String, String> {
        let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
            return HashMap::new();
        };
        let is_https = url.scheme() == "https";
        let path = url.path();
        let mut out = HashMap::new();
        for c in &self.items {
            if c.secure && !is_https {
                continue;
            }
            let host_ok = if c.host_only {
                host == c.domain
            } else {
                host == c.domain || host.ends_with(&format!(".{}", c.domain))
            };
            if !host_ok {
                continue;
            }
            let path_ok = c.path == "/"
                || path == c.path
                || path.starts_with(&format!("{}/", c.path.trim_end_matches('/')));
            if path_ok {
                out.insert(c.name.clone(), c.value.clone());
            }
        }
        out
    }

    pub(crate) fn header_for(&self, url: &Url) -> String {
        cookie_header(&self.cookies_for(url))
    }
}

pub(crate) fn seed_xiaomi_jar(
    jar: &mut CookieJar,
    user_id: &str,
    pass_token: &str,
    c_user_id: &str,
    device_id: &str,
) {
    jar.seed(ACCOUNT_ORIGIN, "userId", user_id);
    jar.seed(ACCOUNT_ORIGIN, "passToken", pass_token);
    jar.seed(ACCOUNT_ORIGIN, "cUserId", c_user_id);
    jar.seed(ACCOUNT_ORIGIN, "deviceId", device_id);
    jar.seed(ACCOUNT_ORIGIN, "pass_ua", "pc");
    jar.seed(ACCOUNT_ORIGIN, "uLocale", "zh_CN");
}

fn no_redirect_client(timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    crate::net::blocking_builder()
        .timeout(Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "无法初始化 MiMo 网络客户端".to_string())
}

fn service_of(base: &str) -> (String, String) {
    let mut sid = "mimosgp".to_string();
    let mut callback = format!("{}/sts", base.trim_end_matches('/'));
    let Ok(client) = no_redirect_client(12) else {
        return (sid, callback);
    };
    let target = format!("{}/user/xiaomi/me", base.trim_end_matches('/'));
    if let Ok(resp) = client
        .get(&target)
        .header("User-Agent", USER_AGENT)
        .header("X-Client-Version", APP_VERSION)
        .send()
    {
        if let Some(loc) = resp.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()) {
            if let Ok(base_url) = Url::parse(base) {
                if let Ok(u) = base_url.join(loc) {
                    for (k, v) in u.query_pairs() {
                        if k == "sid" && !v.trim().is_empty() {
                            sid = v.into_owned();
                        } else if k == "callback" && !v.trim().is_empty() {
                            callback = v.into_owned();
                        }
                    }
                }
            }
        }
    }
    (sid, callback)
}

/// 发起小米账号登录，返回待在默认浏览器打开的登录页与后台轮询句柄。
pub(crate) fn begin() -> Result<Pending, String> {
    if crate::validation::isolated() {
        return Err("隔离验收不创建真实小米 MiMo 登录".into());
    }
    let base = base_of_region(DEFAULT_REGION).unwrap();
    let device_id = new_device_id()?;
    let (sid, callback) = service_of(base);
    let mut url = Url::parse(&format!("{ACCOUNT_ORIGIN}/longPolling/loginUrl"))
        .map_err(|_| "构造小米登录地址失败".to_string())?;
    let qs = format!("%3Fsid%3D{sid}%26_json%3Dtrue");
    url.query_pairs_mut().extend_pairs([
        ("_group", "DEFAULT"),
        ("_qrsize", "240"),
        ("qs", qs.as_str()),
        ("callback", callback.as_str()),
        ("_hasLogo", "false"),
        ("sid", sid.as_str()),
        ("serviceParam", ""),
        ("_locale", "en_US"),
    ]);
    let client = no_redirect_client(20)?;
    let resp = client
        .get(url)
        .header("User-Agent", USER_AGENT)
        .header("Cookie", format!("deviceId={device_id}; pass_ua=pc; uLocale=zh_CN"))
        .send()
        .map_err(|_| "无法连接小米账号服务，请检查网络或代理设置".to_string())?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    let Some(lp) = parse_account_json(&text) else {
        return Err(format!("小米账号服务返回异常（HTTP {}）", status.as_u16()));
    };
    if lp.get("code").and_then(Value::as_i64) != Some(0) {
        return Err(format!("小米登录初始化失败（HTTP {}）", status.as_u16()));
    }
    let login_url = lp
        .get("loginUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.starts_with("https://"))
        .ok_or("小米登录页地址缺失")?
        .to_string();
    let lp_url = lp
        .get("lp")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.starts_with("https://"))
        .ok_or("小米登录轮询地址缺失")?
        .to_string();
    let life_secs = lp
        .get("timeout")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
        .map(|n| n.min(SIGN_IN_LIFE.as_secs()))
        .unwrap_or(SIGN_IN_LIFE.as_secs());
    Ok(Pending {
        login_url,
        lp_url,
        device_id,
        deadline: Instant::now() + Duration::from_secs(life_secs),
    })
}

pub(crate) enum SignOnErr {
    Lapsed(String),
    Other(String),
}

impl SignOnErr {
    pub(crate) fn into_message(self) -> String {
        match self {
            Self::Lapsed(m) | Self::Other(m) => m,
        }
    }
}

pub(crate) fn is_account_url(url: &Url) -> bool {
    url.host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("account.xiaomi.com"))
}

/// 使用 `passToken` 沿 MiMo `/user/xiaomi/me → serviceLogin → /sts` 换取 24 小时会话 Cookie。
pub(crate) fn sign_on_at_typed(
    user_id: &str,
    c_user_id: &str,
    pass_token: &str,
    device_id: &str,
    base: &str,
) -> Result<(HashMap<String, String>, Value), SignOnErr> {
    let base_url = Url::parse(base).map_err(|_| SignOnErr::Other("MiMo 服务地址无效".into()))?;
    let client = no_redirect_client(25).map_err(SignOnErr::Other)?;
    let mut jar = CookieJar::default();
    seed_xiaomi_jar(&mut jar, user_id, pass_token, c_user_id, device_id);

    let mut current = Url::parse(&format!("{}/user/xiaomi/me", base.trim_end_matches('/')))
        .map_err(|_| SignOnErr::Other("MiMo 身份地址无效".into()))?;
    let mut last_status = reqwest::StatusCode::OK;
    let mut last_body = String::new();

    for hop in 0..=10 {
        if hop == 10 {
            return Err(SignOnErr::Other("小米 MiMo 登录重定向次数过多".into()));
        }
        let mut req = client
            .get(current.clone())
            .header("User-Agent", USER_AGENT)
            .header("X-Client-Version", APP_VERSION);
        let ck = jar.header_for(&current);
        if !ck.is_empty() {
            req = req.header("Cookie", ck);
        }
        let resp = req
            .send()
            .map_err(|_| SignOnErr::Other("连接小米 MiMo 服务失败，请检查网络或代理".into()))?;
        last_status = resp.status();
        jar.take(resp.headers(), &current);
        let loc = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        if last_status.is_redirection() {
            if let Some(location) = loc {
                let mut next = current
                    .join(&location)
                    .map_err(|_| SignOnErr::Other("小米 MiMo 重定向地址无效".into()))?;
                if next.scheme() == "http"
                    && base_url.scheme() == "https"
                    && next
                        .host_str()
                        .zip(base_url.host_str())
                        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
                {
                    let _ = next.set_scheme("https");
                }
                current = next;
                continue;
            }
        }
        last_body = resp.text().map_err(|_| SignOnErr::Other("读取小米 MiMo 响应失败，请稍后重试".into()))?;
        break;
    }

    // 对齐 mimo 0.1.13 (#2071)：仅小米账号页明确拦回或服务端返回 401 时判登录失效；
    // 5xx 页面或截断响应保留登录态，按临时失败处理。
    if is_account_url(&current) {
        let code = last_status.as_u16();
        if code < 300 || code == 401 || code == 403 {
            return Err(SignOnErr::Lapsed(
                "小米账号登录态已失效，请在供应商页重新使用小米账号授权".into(),
            ));
        }
        return Err(SignOnErr::Other(format!(
            "小米账号服务返回 HTTP {code}，请稍后重试"
        )));
    }
    let me: Option<Value> = serde_json::from_str(&last_body).ok();
    let code = me.as_ref().and_then(|v| v.get("code")).and_then(Value::as_i64);
    if last_status.as_u16() == 403 || code == Some(403) || code == Some(46109) {
        return Err(SignOnErr::Other("小米 MiMo 暂未向该小米账号所在区域开放服务".into()));
    }
    if last_status.as_u16() == 401 || code == Some(401) {
        return Err(SignOnErr::Lapsed("小米账号登录态已失效，请重新授权".into()));
    }
    let data = me
        .as_ref()
        .and_then(|v| v.get("data"))
        .cloned()
        .unwrap_or(Value::Null);
    let resolved_uid = data
        .get("userId")
        .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string())))
        .unwrap_or_default();
    if !last_status.is_success() || code != Some(0) || resolved_uid.is_empty() {
        return Err(SignOnErr::Other(format!(
            "小米 MiMo 服务响应异常（HTTP {}），请稍后重试",
            last_status.as_u16()
        )));
    }
    let cookies = jar.cookies_for(&base_url);
    if cookies.is_empty() {
        return Err(SignOnErr::Other("小米 MiMo 未返回有效会话 Cookie".into()));
    }
    Ok((cookies, data))
}

pub(crate) fn sign_on_at(
    user_id: &str,
    c_user_id: &str,
    pass_token: &str,
    device_id: &str,
    base: &str,
) -> Result<(HashMap<String, String>, Value), String> {
    sign_on_at_typed(user_id, c_user_id, pass_token, device_id, base).map_err(SignOnErr::into_message)
}

fn id_from_val(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// 单次轮询小米长轮询接口（限时 8 秒，便于取消），登录完成后自动换取区域会话 Cookie。
pub(crate) fn poll(pending: &mut Pending) -> Result<Option<Session>, String> {
    if Instant::now() >= pending.deadline {
        return Err("小米扫码登录已超时，请重新发起授权".into());
    }
    let client = no_redirect_client(8)?;
    let resp = match client
        .get(&pending.lp_url)
        .header("User-Agent", USER_AGENT)
        .header("Cookie", format!("deviceId={}; pass_ua=pc; uLocale=zh_CN", pending.device_id))
        .send()
    {
        Ok(r) => r,
        Err(e) if e.is_timeout() => return Ok(None),
        Err(_) => return Ok(None),
    };
    if !resp.status().is_success() {
        return Ok(None);
    }
    let text = resp.text().unwrap_or_default();
    let Some(p) = parse_account_json(&text) else {
        return Ok(None);
    };
    let pass_token = p
        .get("passToken")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let user_id = id_from_val(p.get("userId"));
    if pass_token.is_empty() || user_id.is_empty() {
        return Ok(None);
    }
    let c_user_id = id_from_val(p.get("cUserId"));
    let mut region = DEFAULT_REGION.to_string();
    let mut base = base_of_region(DEFAULT_REGION).unwrap().to_string();
    let (mut cookies, mut me) = sign_on_at(&user_id, &c_user_id, &pass_token, &pending.device_id, &base)?;

    if let Some(me_region) = me.get("region").and_then(Value::as_str).map(|s| s.trim().to_ascii_uppercase()) {
        if !me_region.is_empty() && me_region != region {
            if let Some(next_base) = base_of_region(&me_region) {
                if let Ok((next_cookies, next_me)) =
                    sign_on_at(&user_id, &c_user_id, &pass_token, &pending.device_id, next_base)
                {
                    cookies = next_cookies;
                    me = next_me;
                    region = me_region;
                    base = next_base.to_string();
                }
            }
        }
    }
    let final_uid = {
        let from_me = id_from_val(me.get("userId"));
        if from_me.is_empty() { user_id } else { from_me }
    };
    let account = ["email", "nickName", "nickname", "userName", "name"]
        .iter()
        .find_map(|k| me.get(*k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()))
        .map(str::to_string)
        .or_else(|| Some(format!("小米账号 {final_uid}")));
    let now_ms = chrono::Utc::now().timestamp_millis();
    Ok(Some(Session {
        user_id: final_uid,
        c_user_id,
        pass_token,
        device_id: pending.device_id.clone(),
        region,
        base,
        cookies,
        expires_at_ms: now_ms + RENEW_AFTER_MS,
        account,
    }))
}

pub(crate) fn refresh_session_typed(session: &Session) -> Result<Session, SignOnErr> {
    let base = if session.base.trim().is_empty() {
        base_of_region(&session.region).unwrap_or_else(|| base_of_region(DEFAULT_REGION).unwrap())
    } else {
        session.base.as_str()
    };
    let (cookies, _me) = sign_on_at_typed(
        &session.user_id,
        &session.c_user_id,
        &session.pass_token,
        &session.device_id,
        base,
    )?;
    let mut next = session.clone();
    next.base = base.to_string();
    next.cookies = cookies;
    next.expires_at_ms = chrono::Utc::now().timestamp_millis() + RENEW_AFTER_MS;
    Ok(next)
}

pub(crate) fn refresh_session(session: &Session) -> Result<Session, String> {
    refresh_session_typed(session).map_err(SignOnErr::into_message)
}

pub(crate) fn verify_session(session: &Session) -> Result<(), String> {
    if session.user_id.trim().is_empty() || session.pass_token.trim().is_empty() {
        return Err("小米 MiMo 登录凭据不完整，请重新授权".into());
    }
    if session.cookies.is_empty() {
        let _ = refresh_session(session)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_json_strips_xiaomi_guard_prefix() {
        let parsed = parse_account_json("&&&START&&&{\"code\":0,\"userId\":12345}").unwrap();
        assert_eq!(parsed["code"], 0);
        assert_eq!(parsed["userId"], 12345);
        assert!(parse_account_json("not-json").is_none());
    }

    #[test]
    fn cookie_header_orders_priority_keys_first() {
        let mut map = HashMap::new();
        map.insert("zeta".into(), "1".into());
        map.insert("userId".into(), "42".into());
        map.insert("serviceToken".into(), "tok".into());
        map.insert("alpha".into(), "2".into());
        assert_eq!(cookie_header(&map), "serviceToken=tok; userId=42; alpha=2; zeta=1");
    }

    #[test]
    fn cookie_jar_matches_domain_and_path_rules() {
        let mut jar = CookieJar::default();
        jar.seed("https://account.xiaomi.com", "passToken", "pt-1");
        let target = Url::parse("https://account.xiaomi.com/pass/serviceLogin").unwrap();
        assert!(jar.header_for(&target).contains("passToken=pt-1"));
        let other = Url::parse("https://evil.example.com/").unwrap();
        assert!(jar.header_for(&other).is_empty());
    }
}
