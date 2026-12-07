//! 华为云码道（CodeArts Agent，国内站 `cn` / 国际站 `global`）OAuth 2.0（PKCE + ES256 DPoP）、
//! 本机回环回调登录与华为云 SDK-HMAC-SHA256 请求签名。
//!
//! 协议参考 MIT 开源插件 `magpie-community/plugins`（`packages/codearts/index.mjs`）：
//! - 国内站：`snap-access.cn-north-4.myhuaweicloud.com` / `opengw.developer.huaweicloud.com` /
//!   `codearts.huaweicloud.com/portal`；
//! - 国际站：`snap-access.ap-southeast-1.myhuaweicloud.com` /
//!   `codearts.ap-southeast-1.huaweicloud.com/portal`（无 opengw 免费通道）；
//! - 授权流程：PKCE S256 + P-256 DPoP（ES256 raw `r||s`）+ `127.0.0.1:<port>=10000/oauth/callback`；
//! - STS Refresh Token 为一次性轮换，进程内按 `refresh_token` 串行去重并缓存新会话，避免并发互踢；
//! - 签名仅发往当前站点白名单主机且禁止自动跟随重定向，防止临时安全令牌泄露。

use base64::{engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD}, Engine};
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use url::Url;

pub(crate) const STS_TOKEN_ENDPOINT: &str = "https://sts.cn-north-4.myhuaweicloud.com/v1/oauth2/tokens";
pub(crate) const IAM_HOST: &str = "https://iam.cn-north-4.myhuaweicloud.com";
pub(crate) const CLIENT_ID: &str = "codearts-agent";
pub(crate) const REDIRECT_PATH: &str = "/oauth/callback";
pub(crate) const LOGIN_PLUGIN_NAME: &str = "snap_AIIDE";
pub(crate) const LOGIN_PLUGIN_VERSION: &str = "5.2.0";
pub(crate) const OAUTH_THEME: &str = "2";
pub(crate) const CHAT_USER_AGENT: &str = "ai-sdk/provider-utils/4.0.21 runtime/bun/1.4.4";
pub(crate) const SOURCE_OAUTH: &str = "oauth";
pub(crate) const SOURCE_IDE: &str = "codearts-agent-ide";
pub(crate) const SOURCE_DESKTOP: &str = "codearts-desktop";
pub(crate) const EARLY_REFRESH_MS: i64 = 30 * 60 * 1000;
pub(crate) const INBAND_REFRESH_MS: i64 = 2 * 60 * 1000;

const MIN_CALLBACK_PORT: u16 = 10_000;
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(600);
const MAX_CALLBACK_BYTES: usize = 32 * 1024;
const ERROR_GENERIC: &str = "华为云码道授权未通过，请重新发起授权";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Station {
    pub(crate) edition: &'static str,
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) snap: &'static str,
    pub(crate) opengw: Option<&'static str>,
    pub(crate) portal: &'static str,
    pub(crate) locale: &'static str,
    pub(crate) login: Option<&'static str>,
}

pub(crate) const STATION_CN: Station = Station {
    edition: "cn",
    id: "mainland",
    name: "华为云码道 国内版",
    snap: "https://snap-access.cn-north-4.myhuaweicloud.com",
    opengw: Some("https://opengw.developer.huaweicloud.com"),
    portal: "https://codearts.huaweicloud.com/portal",
    locale: "zh-cn",
    login: None,
};

pub(crate) const STATION_GLOBAL: Station = Station {
    edition: "global",
    id: "international",
    name: "华为云码道 国际版",
    snap: "https://snap-access.ap-southeast-1.myhuaweicloud.com",
    opengw: None,
    portal: "https://codearts.ap-southeast-1.huaweicloud.com/portal",
    locale: "en-us",
    login: Some("https://auth.huaweicloud.com/authui/login?site=intl"),
};

pub(crate) fn station_for(edition: &str) -> &'static Station {
    if matches!(edition.trim().to_ascii_lowercase().as_str(), "global" | "international" | "intl") {
        &STATION_GLOBAL
    } else {
        &STATION_CN
    }
}

pub(crate) fn edition_from_station_str(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "mainland" | "china" | "cn" | "domestic" | "hc" => Some("cn"),
        "international" | "global" | "intl" => Some("global"),
        _ => None,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Session {
    pub(crate) edition: String,
    pub(crate) access_key_id: String,
    pub(crate) secret_access_key: String,
    pub(crate) security_token: String,
    #[serde(default)]
    pub(crate) expires_at_ms: i64,
    #[serde(default)]
    pub(crate) refresh_token: Option<String>,
    #[serde(default)]
    pub(crate) code_verifier: Option<String>,
    #[serde(default)]
    pub(crate) dpop_pkcs8_b64: Option<String>,
    #[serde(default)]
    pub(crate) session_id: String,
    /// 账号稳定身份（OAuth 为 IAM `principal_urn`，本机 IDE/Desktop 导入为 `domain_id`）。
    pub(crate) account_id: String,
    #[serde(default)]
    pub(crate) domain_id: Option<String>,
    #[serde(default)]
    pub(crate) user_id: Option<String>,
    /// 展示名（脱敏手机号或可读用户名；绝不放 IAM URN / hw ID / 32 位哈希）。
    #[serde(default)]
    pub(crate) account: Option<String>,
    /// 凭据来源：`oauth` / `codearts-agent-ide` / `codearts-desktop`。
    #[serde(default = "default_source")]
    pub(crate) source: String,
}

fn default_source() -> String {
    SOURCE_OAUTH.to_string()
}

pub(crate) struct Pending {
    pub(crate) edition: String,
    pub(crate) login_url: String,
    listener: TcpListener,
    port: u16,
    verifier: String,
    dpop_pkcs8_b64: String,
    started: Instant,
    consumed: bool,
}

#[derive(Debug)]
pub(crate) enum RefreshErr {
    Permanent(String),
    Transient(String),
}

impl RefreshErr {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Permanent(m) | Self::Transient(m) => m,
        }
    }
}

static REFRESH_LOCK: LazyLock<Mutex<HashMap<String, Session>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn random_bytes(len: usize) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; len];
    SystemRandom::new()
        .fill(&mut buf)
        .map_err(|_| "无法生成华为云授权随机数".to_string())?;
    Ok(buf)
}

pub(crate) fn random_hex(len: usize) -> Result<String, String> {
    let bytes = random_bytes(len)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn hmac_sha256_hex(key: &[u8], data: &[u8]) -> String {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key);
    let tag = hmac::sign(&k, data);
    tag.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn generate_dpop_pkcs8_b64() -> Result<String, String> {
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
        .map_err(|_| "无法生成 DPoP P-256 密钥".to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(pkcs8.as_ref()))
}

/// 将 Magpie 保存的 ES256 JWK `{kty:"EC", crv:"P-256", x, y, d}` 转为 ring 可读的 PKCS#8 v1 DER（base64url）。
pub(crate) fn jwk_to_pkcs8_b64(jwk: &Value) -> Result<String, String> {
    let decode32 = |field: &str| -> Result<[u8; 32], String> {
        let s = jwk.get(field).and_then(Value::as_str).ok_or("DPoP JWK 缺少字段")?;
        let raw = URL_SAFE_NO_PAD
            .decode(s.trim().trim_end_matches('='))
            .map_err(|_| "DPoP JWK Base64URL 解码失败")?;
        if raw.len() != 32 {
            return Err("DPoP JWK 坐标长度无效".into());
        }
        let mut out = [0u8; 32];
        out.copy_from_slice(&raw);
        Ok(out)
    };
    let d = decode32("d")?;
    let x = decode32("x")?;
    let y = decode32("y")?;
    let mut der = Vec::with_capacity(138);
    // SEQUENCE (135) { INTEGER 0, AlgorithmIdentifier(ecPublicKey + prime256v1), OCTET STRING(109) {
    //   SEQUENCE (107) { INTEGER 1, OCTET STRING(32) d, [1] BIT STRING(66) 04||x||y } } }
    der.extend_from_slice(&[
        0x30, 0x81, 0x87, 0x02, 0x01, 0x00, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d,
        0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x04, 0x6d, 0x30,
        0x6b, 0x02, 0x01, 0x01, 0x04, 0x20,
    ]);
    der.extend_from_slice(&d);
    der.extend_from_slice(&[0xa1, 0x44, 0x03, 0x42, 0x00, 0x04]);
    der.extend_from_slice(&x);
    der.extend_from_slice(&y);
    let rng = SystemRandom::new();
    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &der, &rng)
        .map_err(|_| "DPoP P-256 密钥转换失败".to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(&der))
}

pub(crate) fn sign_dpop_jws(pkcs8_b64: &str, htm: &str, htu: &str) -> Result<String, String> {
    let der = URL_SAFE_NO_PAD
        .decode(pkcs8_b64.trim().trim_end_matches('='))
        .or_else(|_| STANDARD.decode(pkcs8_b64.trim()))
        .map_err(|_| "DPoP 私钥解码失败".to_string())?;
    let rng = SystemRandom::new();
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &der, &rng)
        .map_err(|_| "DPoP 私钥无效".to_string())?;
    let pub_bytes = pair.public_key().as_ref();
    if pub_bytes.len() != 65 || pub_bytes[0] != 0x04 {
        return Err("DPoP 公钥格式无效".into());
    }
    let x = URL_SAFE_NO_PAD.encode(&pub_bytes[1..33]);
    let y = URL_SAFE_NO_PAD.encode(&pub_bytes[33..65]);
    let header = json!({
        "alg": "ES256",
        "typ": "dpop+jwt",
        "jwk": { "kty": "EC", "crv": "P-256", "x": x, "y": y }
    });
    let payload = json!({
        "htm": htm,
        "htu": htu,
        "iat": chrono::Utc::now().timestamp(),
        "jti": random_hex(32)?,
    });
    let h_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header).map_err(|_| "序列化 DPoP 头失败")?);
    let p_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).map_err(|_| "序列化 DPoP 载荷失败")?);
    let signing_input = format!("{h_b64}.{p_b64}");
    let sig = pair
        .sign(&rng, signing_input.as_bytes())
        .map_err(|_| "DPoP 签名失败".to_string())?;
    Ok(format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(sig.as_ref())))
}

fn rfc3986_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => {
                use std::fmt::Write as _;
                let _ = write!(&mut out, "%{byte:02X}");
            }
        }
    }
    out
}

fn canonical_query(url: &Url) -> String {
    let mut pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    pairs.sort();
    pairs
        .into_iter()
        .map(|(k, v)| format!("{}={}", rfc3986_encode(&k), rfc3986_encode(&v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// 校验目标 URL 必须属于该凭据所属站点的官方 HTTPS 主机，防止凭证发往其他域名。
pub(crate) fn is_allowed_signed_url(url_str: &str, edition: &str) -> bool {
    let Ok(url) = Url::parse(url_str) else { return false };
    if url.scheme() != "https" || url.port().is_some_and(|p| p != 443) {
        return false;
    }
    let Some(host) = url.host_str() else { return false };
    let station = station_for(edition);
    let snap_host = Url::parse(station.snap).ok().and_then(|u| u.host_str().map(str::to_string));
    let opengw_host = station
        .opengw
        .and_then(|s| Url::parse(s).ok())
        .and_then(|u| u.host_str().map(str::to_string));
    snap_host.as_deref() == Some(host) || opengw_host.as_deref() == Some(host)
}

/// 生成华为云 SDK-HMAC-SHA256 请求头（返回不含 `host` 的 Header 键值列表）。
pub(crate) fn sign_request_huawei(
    ak: &str,
    sk: &str,
    security_token: &str,
    method: &str,
    url_str: &str,
    body: &[u8],
    extra_signed: &[(&str, &str)],
    date_override: Option<&str>,
) -> Result<Vec<(String, String)>, String> {
    let url = Url::parse(url_str).map_err(|_| "CodeArts 请求地址无效".to_string())?;
    let host = url.host_str().ok_or("CodeArts 请求缺少主机名")?;
    let host_hdr = match url.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    };
    let mut uri = url.path().to_string();
    if !uri.ends_with('/') {
        uri.push('/');
    }
    let query = canonical_query(&url);
    let date_stamp = date_override
        .map(str::to_string)
        .unwrap_or_else(|| chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string());
    let payload_hash = sha256_hex(body);
    let method_upper = method.to_ascii_uppercase();

    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    headers.insert("host".into(), host_hdr);
    headers.insert("x-sdk-date".into(), date_stamp.clone());
    headers.insert("x-sdk-content-sha256".into(), payload_hash.clone());
    headers.insert("x-security-token".into(), security_token.to_string());
    for (k, v) in extra_signed {
        headers.insert(k.to_ascii_lowercase(), (*v).to_string());
    }
    if method_upper != "GET" {
        headers.insert("content-type".into(), "application/json".into());
    }

    let signed_names: Vec<&str> = headers.keys().map(String::as_str).collect();
    let header_lines: Vec<String> = headers.iter().map(|(k, v)| format!("{k}:{v}")).collect();
    let canonical = format!(
        "{method_upper}\n{uri}\n{query}\n{}\n\n{}\n{payload_hash}",
        header_lines.join("\n"),
        signed_names.join(";")
    );
    let canonical_hash = sha256_hex(canonical.as_bytes());
    let string_to_sign = format!("SDK-HMAC-SHA256\n{date_stamp}\n{canonical_hash}");
    let signature = hmac_sha256_hex(sk.as_bytes(), string_to_sign.as_bytes());
    let auth = format!(
        "SDK-HMAC-SHA256 Access={ak},SignedHeaders={},Signature={signature}",
        signed_names.join(";")
    );

    let mut out = Vec::with_capacity(headers.len());
    for (k, v) in headers {
        if k != "host" {
            out.push((k, v));
        }
    }
    out.push(("Authorization".into(), auth));
    Ok(out)
}

/// 仅面向当前站点白名单主机签名，拒绝向外部或跨站地址发送临时凭据。
pub(crate) fn sign_for_station(
    session: &Session,
    method: &str,
    url_str: &str,
    body: &[u8],
    extra_signed: &[(&str, &str)],
) -> Result<Vec<(String, String)>, String> {
    if !is_allowed_signed_url(url_str, &session.edition) {
        return Err("拒绝向非华为云码道官方主机签名发送凭据".into());
    }
    sign_request_huawei(
        &session.access_key_id,
        &session.secret_access_key,
        &session.security_token,
        method,
        url_str,
        body,
        extra_signed,
        None,
    )
}

/// 派生该账号跨进程稳定的 `session_id` 与 `chat_id`（防止每请求开新会话触发 3 并发上限）。
pub(crate) fn account_session_ids(session: &Session) -> (String, String) {
    let seed = if !session.session_id.trim().is_empty() {
        session.session_id.trim()
    } else if !session.account_id.trim().is_empty() {
        session.account_id.trim()
    } else {
        session.access_key_id.trim()
    };
    let digest = sha256_hex(format!("codearts-session:{seed}").as_bytes());
    (digest[..32].to_string(), digest[32..64].to_string())
}

pub(crate) fn mask_phone(raw: &str) -> Option<String> {
    let mut digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() > 11 && digits.starts_with("0086") {
        digits = digits[4..].to_string();
    } else if digits.len() > 11 && digits.starts_with("86") {
        digits = digits[2..].to_string();
    }
    if digits.len() < 11 {
        return None;
    }
    Some(format!("{}****{}", &digits[..3], &digits[digits.len() - 4..]))
}

pub(crate) fn looks_like_identifier(value: &str) -> bool {
    let s = value.trim();
    if s.is_empty() {
        return true;
    }
    if s.contains("::") || s.to_ascii_lowercase().starts_with("urn:") {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("hw") && lower.len() >= 8 && lower[2..].chars().all(|c| c.is_ascii_hexdigit()) {
        return true;
    }
    if lower.len() >= 16 && lower.chars().all(|c| c.is_ascii_hexdigit()) {
        return true;
    }
    let parts: Vec<&str> = lower.split('-').collect();
    parts.len() == 5 && parts[0].len() == 8 && parts[1].len() == 4
        && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_hexdigit()))
}

pub(crate) fn display_name_of(candidates: &[Option<&str>]) -> Option<String> {
    for c in candidates.iter().flatten() {
        let s = c.trim();
        if !s.is_empty() && !looks_like_identifier(s) {
            return Some(s.to_string());
        }
    }
    None
}

fn decode_b64_json(raw: &str) -> Option<Value> {
    let cleaned = raw.trim().trim_end_matches('=');
    let bytes = URL_SAFE_NO_PAD
        .decode(cleaned)
        .or_else(|_| STANDARD.decode(raw.trim()))
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn profile_from_refresh_token(refresh_token: &str) -> Option<Value> {
    let mut parts = refresh_token.split('.');
    let (_h, payload, _s) = (parts.next()?, parts.next()?, parts.next()?);
    let claims = decode_b64_json(payload)?;
    match claims.get("user_profile")? {
        Value::String(s) => serde_json::from_str::<Value>(s).ok().or_else(|| decode_b64_json(s)),
        obj @ Value::Object(_) => Some(obj.clone()),
        _ => None,
    }
}

fn str_field(obj: &Value, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub(crate) fn parse_expiry_ms(raw: Option<&str>) -> i64 {
    if let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
            return dt.timestamp_millis();
        }
        if let Ok(n) = s.parse::<i64>() {
            return if n < 100_000_000_000 { n * 1000 } else { n };
        }
    }
    chrono::Utc::now().timestamp_millis() + 86_400_000
}

fn no_redirect_client(timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    crate::net::blocking_builder()
        .timeout(Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "无法创建华为云码道网络客户端".to_string())
}

/// 仅向 IAM 单点读取当前用户手机号（脱敏展示），绝不阻塞登录，失败静默返回 None。
pub(crate) fn fetch_account_phone(session: &Session) -> Option<String> {
    if session.edition != "cn" {
        return None;
    }
    let profile = session
        .refresh_token
        .as_deref()
        .and_then(profile_from_refresh_token)?;
    let iam_uid = str_field(&profile, "principal_id").or_else(|| str_field(&profile, "user_id"))?;
    let url = format!("{IAM_HOST}/v3.0/OS-USER/users/{}", rfc3986_encode(&iam_uid));
    let signed = sign_request_huawei(
        &session.access_key_id,
        &session.secret_access_key,
        &session.security_token,
        "GET",
        &url,
        &[],
        &[],
        None,
    )
    .ok()?;
    let client = no_redirect_client(8).ok()?;
    let mut req = client.get(&url);
    for (k, v) in signed {
        req = req.header(&k, &v);
    }
    let resp = req.send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().ok()?;
    body.pointer("/user/phone")
        .and_then(Value::as_str)
        .and_then(mask_phone)
}

fn is_dead_refresh_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("expiredrefreshtoken")
        || lower.contains("sts5.1806")
        || lower.contains("invalid refresh token")
        || lower.contains("refresh token has been used")
}

fn request_sts_token(pairs: &[(&str, &str)], pkcs8_b64: &str) -> Result<Value, RefreshErr> {
    let dpop = sign_dpop_jws(pkcs8_b64, "POST", STS_TOKEN_ENDPOINT).map_err(RefreshErr::Transient)?;
    let client = no_redirect_client(60).map_err(RefreshErr::Transient)?;
    let resp = client
        .post(STS_TOKEN_ENDPOINT)
        .header("DPoP", dpop)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .form(pairs)
        .send()
        .map_err(|_| RefreshErr::Transient("无法连接华为云 STS 授权服务，请检查网络后重试".into()))?;
    let status = resp.status().as_u16();
    if resp.status().is_redirection() {
        return Err(RefreshErr::Transient("华为云 STS 返回异常重定向".into()));
    }
    let text = resp.text().unwrap_or_default();
    let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !(200..300).contains(&status) || body.get("credentials").is_none() {
        let err = str_field(&body, "error").unwrap_or_default();
        let msg = format!("华为云 STS 授权失败（HTTP {status}）");
        if err == "invalid_grant" || is_dead_refresh_text(&text) {
            return Err(RefreshErr::Permanent(format!("{msg}：登录已失效，请重新授权")));
        }
        return Err(RefreshErr::Transient(msg));
    }
    Ok(body)
}

fn session_from_token_response(
    edition: &str,
    token: &Value,
    verifier: String,
    pkcs8_b64: String,
    prev: Option<&Session>,
) -> Result<Session, String> {
    let creds = token.get("credentials").ok_or("STS 未返回临时凭据")?;
    let ak = str_field(creds, "access_key_id").ok_or("STS 响应缺少 access_key_id")?;
    let sk = str_field(creds, "secret_access_key").ok_or("STS 响应缺少 secret_access_key")?;
    let st = str_field(creds, "security_token").ok_or("STS 响应缺少 security_token")?;
    let expires_at_ms = parse_expiry_ms(creds.get("expiration").and_then(Value::as_str));
    let refresh_token = str_field(token, "refresh_token")
        .or_else(|| prev.and_then(|p| p.refresh_token.clone()));
    let profile = refresh_token.as_deref().and_then(profile_from_refresh_token);

    let account_id = prev
        .map(|p| p.account_id.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            profile.as_ref().and_then(|p| {
                str_field(p, "principal_urn")
                    .or_else(|| str_field(p, "account_name"))
                    .or_else(|| str_field(p, "account_id"))
                    .or_else(|| str_field(p, "user_id"))
            })
        })
        .unwrap_or_else(|| sha256_hex(ak.as_bytes())[..24].to_string());
    let domain_id = prev
        .and_then(|p| p.domain_id.clone())
        .or_else(|| profile.as_ref().and_then(|p| str_field(p, "domain_id").or_else(|| str_field(p, "account_id"))));
    let user_id = prev
        .and_then(|p| p.user_id.clone())
        .or_else(|| profile.as_ref().and_then(|p| str_field(p, "principal_id").or_else(|| str_field(p, "user_id"))));
    let session_id = prev
        .map(|p| p.session_id.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| random_hex(16).unwrap_or_else(|_| sha256_hex(account_id.as_bytes())[..32].to_string()));

    let profile_user = profile.as_ref().and_then(|p| str_field(p, "user_name"));
    let profile_acct = profile.as_ref().and_then(|p| str_field(p, "account_name"));
    let profile_dom = profile.as_ref().and_then(|p| str_field(p, "domain_name"));
    let account = display_name_of(&[
        prev.and_then(|p| p.account.as_deref()),
        profile_user.as_deref(),
        profile_acct.as_deref(),
        profile_dom.as_deref(),
    ]);

    let mut sess = Session {
        edition: station_for(edition).edition.to_string(),
        access_key_id: ak,
        secret_access_key: sk,
        security_token: st,
        expires_at_ms,
        refresh_token,
        code_verifier: Some(verifier),
        dpop_pkcs8_b64: Some(pkcs8_b64),
        session_id,
        account_id,
        domain_id,
        user_id,
        account,
        source: SOURCE_OAUTH.to_string(),
    };
    if sess.account.is_none() && sess.edition == "cn" {
        if let Some(phone) = fetch_account_phone(&sess) {
            sess.account = Some(phone);
        }
    }
    Ok(sess)
}

fn bind_callback_listener() -> Result<(TcpListener, u16), String> {
    if let Ok(l) = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) {
        if let Ok(addr) = l.local_addr() {
            if addr.port() >= MIN_CALLBACK_PORT {
                l.set_nonblocking(true).map_err(|_| ERROR_GENERIC.to_string())?;
                return Ok((l, addr.port()));
            }
        }
    }
    for _ in 0..20 {
        let bytes = random_bytes(2)?;
        let raw = u16::from_be_bytes([bytes[0], bytes[1]]);
        let port = MIN_CALLBACK_PORT + (raw % (u16::MAX - MIN_CALLBACK_PORT));
        if let Ok(l) = TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
            l.set_nonblocking(true).map_err(|_| ERROR_GENERIC.to_string())?;
            return Ok((l, port));
        }
    }
    Err("无法绑定华为云码道本机授权回调端口（127.0.0.1:>=10000）".into())
}

pub(crate) fn build_login_url(edition: &str, port: u16, verifier: &str, ticket_id: &str) -> String {
    let station = station_for(edition);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let authorize = format!(
        "{}/authorize?theme={OAUTH_THEME}&locale={}&uri_scheme={CLIENT_ID}&client_id={CLIENT_ID}&port={port}&code_challenge={challenge}&code_challenge_method=SHA-256&ticket_id={ticket_id}&plugin-name={LOGIN_PLUGIN_NAME}&plugin-version={LOGIN_PLUGIN_VERSION}",
        station.portal, station.locale
    );
    match station.login {
        Some(login) => format!("{login}&locale={}&service={}", station.locale, rfc3986_encode(&authorize)),
        None => authorize,
    }
}

/// 发起华为云码道浏览器 OAuth（PKCE + ES256 DPoP）授权。
pub(crate) fn begin(edition: &str) -> Result<Pending, String> {
    if crate::validation::isolated() {
        return Err("隔离验收不创建真实华为云码道授权".into());
    }
    let station = station_for(edition);
    let (listener, port) = bind_callback_listener()?;
    let verifier = URL_SAFE_NO_PAD.encode(random_bytes(48)?);
    let dpop_pkcs8_b64 = generate_dpop_pkcs8_b64()?;
    let ticket_id = random_hex(32)?;
    let login_url = build_login_url(station.edition, port, &verifier, &ticket_id);
    Ok(Pending {
        edition: station.edition.to_string(),
        login_url,
        listener,
        port,
        verifier,
        dpop_pkcs8_b64,
        started: Instant::now(),
        consumed: false,
    })
}

fn read_callback_target(stream: &mut TcpStream) -> Result<(String, String), String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let mut bytes = Vec::new();
    let until = Instant::now() + Duration::from_secs(3);
    while bytes.len() < MAX_CALLBACK_BYTES && Instant::now() < until {
        let mut chunk = [0u8; 4096];
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                bytes.extend_from_slice(&chunk[..n]);
                if bytes.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| ERROR_GENERIC.to_string())?;
    let first = text.lines().next().ok_or_else(|| ERROR_GENERIC.to_string())?;
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("").to_string();
    Ok((method, target))
}

fn respond_html(stream: &mut TcpStream, status: &str, title: &str, detail: &str) {
    use super::callback_page::{render, Tone, CSP};
    let tone = match status.split(' ').next() {
        Some("200") => Tone::Success,
        Some("404") => Tone::Info,
        _ => Tone::Error,
    };
    let body = render(tone, title, detail);
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: {CSP}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}

/// 轮询一次本机回环回调端口，收到授权码后立即在后端换取 STS 临时凭据。
pub(crate) fn poll(pending: &mut Pending) -> Result<Option<Session>, String> {
    if pending.consumed {
        return Ok(None);
    }
    if pending.started.elapsed() >= CALLBACK_TIMEOUT {
        return Err("华为云码道授权已超时，请重新发起".into());
    }
    let (mut stream, _) = match pending.listener.accept() {
        Ok(pair) => pair,
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(None),
        Err(_) => return Err("华为云码道本机回调监听异常".into()),
    };
    let (method, target) = read_callback_target(&mut stream)?;
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    if path != REDIRECT_PATH {
        respond_html(&mut stream, "404 Not Found", "无效的回调路径", "请回到 Jolu 继续完成华为云码道登录。");
        return Ok(None);
    }
    if method != "GET" {
        respond_html(&mut stream, "405 Method Not Allowed", "不支持的请求方式", "回调仅接受浏览器 GET 重定向。");
        return Ok(None);
    }
    pending.consumed = true;
    let params: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let Some(code) = params.get("code").map(|s| s.trim()).filter(|s| !s.is_empty()) else {
        let said = params
            .get("error_description")
            .or_else(|| params.get("error"))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("回调未返回授权码");
        respond_html(&mut stream, "400 Bad Request", "华为云授权未完成", said);
        return Err(format!("华为云码道授权失败：{said}"));
    };
    let redirect_uri = format!("http://127.0.0.1:{}{REDIRECT_PATH}", pending.port);
    let token = match request_sts_token(
        &[
            ("client_id", CLIENT_ID),
            ("code", code),
            ("code_verifier", &pending.verifier),
            ("grant_type", "authorization_code"),
            ("redirect_uri", &redirect_uri),
        ],
        &pending.dpop_pkcs8_b64,
    ) {
        Ok(t) => t,
        Err(e) => {
            respond_html(&mut stream, "502 Bad Gateway", "换取临时凭据失败", e.message());
            return Err(e.message().to_string());
        }
    };
    let session = match session_from_token_response(
        &pending.edition,
        &token,
        pending.verifier.clone(),
        pending.dpop_pkcs8_b64.clone(),
        None,
    ) {
        Ok(s) => s,
        Err(e) => {
            respond_html(&mut stream, "502 Bad Gateway", "解析授权凭据失败", &e);
            return Err(e);
        }
    };
    respond_html(&mut stream, "200 OK", "华为云码道授权成功", "已安全保存登录信息，可以关闭此页面并返回 Jolu。");
    Ok(Some(session))
}

/// 刷新 CodeArts 会话：OAuth 会话走 STS 串行轮换，本机 IDE/Desktop 导入会话只读重扫对应客户端。
pub(crate) fn refresh_session(session: &Session) -> Result<Session, RefreshErr> {
    if session.source == SOURCE_IDE || session.source == SOURCE_DESKTOP {
        return super::codearts_local::renew_from_local(session)
            .map_err(RefreshErr::Transient);
    }
    let Some(rt) = session.refresh_token.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(RefreshErr::Permanent("华为云码道会话缺少 Refresh Token，请重新授权".into()));
    };
    let Some(verifier) = session.code_verifier.as_deref().filter(|s| !s.is_empty()) else {
        return Err(RefreshErr::Permanent("华为云码道会话缺少 PKCE 参数，请重新授权".into()));
    };
    let Some(pkcs8) = session.dpop_pkcs8_b64.as_deref().filter(|s| !s.is_empty()) else {
        return Err(RefreshErr::Permanent("华为云码道会话缺少 DPoP 密钥，请重新授权".into()));
    };
    let mut guard = REFRESH_LOCK
        .lock()
        .map_err(|_| RefreshErr::Transient("华为云码道刷新锁不可用".into()))?;
    if let Some(cached) = guard.get(rt) {
        return Ok(cached.clone());
    }
    let token = request_sts_token(
        &[
            ("client_id", CLIENT_ID),
            ("code_verifier", verifier),
            ("grant_type", "refresh_token"),
            ("refresh_token", rt),
        ],
        pkcs8,
    )?;
    let next = session_from_token_response(
        &session.edition,
        &token,
        verifier.to_string(),
        pkcs8.to_string(),
        Some(session),
    )
    .map_err(RefreshErr::Transient)?;
    if guard.len() > 64 {
        guard.clear();
    }
    guard.insert(rt.to_string(), next.clone());
    Ok(next)
}

/// 核实 CodeArts 凭据是否仍有效（访问 `snap-manager/v1/current/user`）。
pub(crate) fn verify_session(session: &Session) -> Result<(), String> {
    if session.access_key_id.trim().is_empty()
        || session.secret_access_key.trim().is_empty()
        || session.security_token.trim().is_empty()
    {
        return Err("华为云码道授权凭据不完整，请重新登录".into());
    }
    let station = station_for(&session.edition);
    let url = format!("{}/snap-manager/v1/current/user", station.snap);
    let signed = sign_for_station(session, "GET", &url, &[], &[])?;
    let client = no_redirect_client(20)?;
    let mut req = client
        .get(&url)
        .header("Agent-Type", "PromptCenter")
        .header("X-Language", "zh-cn");
    for (k, v) in signed {
        req = req.header(&k, &v);
    }
    let resp = req
        .send()
        .map_err(|_| format!("无法连接 {}，请检查网络后重试", station.name))?;
    let status = resp.status().as_u16();
    if status == 401 || status == 403 {
        return Err("华为云码道登录已失效，请重新授权".into());
    }
    if !(200..300).contains(&status) {
        return Err(format!("华为云码道账号验证失败（HTTP {status}）"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};

    #[test]
    fn sdk_hmac_sha256_signing_matches_expected_canonical_shape() {
        let headers = sign_request_huawei(
            "AKTEST",
            "SKTEST",
            "STOKEN",
            "POST",
            "https://snap-access.cn-north-4.myhuaweicloud.com/api/v2/chat/completions?b=2&a=1%20x",
            br#"{"model":"GLM-5.2"}"#,
            &[("maas_type", "benefit")],
            Some("20261205T120000Z"),
        )
        .unwrap();
        let auth = headers.iter().find(|(k, _)| k == "Authorization").unwrap().1.clone();
        assert!(auth.starts_with("SDK-HMAC-SHA256 Access=AKTEST,SignedHeaders="));
        assert!(auth.contains("content-type;host;maas_type;x-sdk-content-sha256;x-sdk-date;x-security-token"));
        assert!(headers.iter().all(|(k, _)| k != "host"));
    }

    #[test]
    fn dpop_jws_signs_and_verifies_and_jwk_roundtrips() {
        let pkcs8_b64 = generate_dpop_pkcs8_b64().unwrap();
        let jwt = sign_dpop_jws(&pkcs8_b64, "POST", STS_TOKEN_ENDPOINT).unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();
        assert_eq!(header["alg"], "ES256");
        assert_eq!(header["typ"], "dpop+jwt");
        let x = URL_SAFE_NO_PAD.decode(header["jwk"]["x"].as_str().unwrap()).unwrap();
        let y = URL_SAFE_NO_PAD.decode(header["jwk"]["y"].as_str().unwrap()).unwrap();
        let mut pub_uncompressed = vec![0x04];
        pub_uncompressed.extend_from_slice(&x);
        pub_uncompressed.extend_from_slice(&y);
        let sig = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        assert_eq!(sig.len(), 64);
        let verifier = UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &pub_uncompressed);
        verifier.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig).unwrap();

        // 验证 JWK -> PKCS#8 转换能正确加载并验签（使用固定测试向量 P-256 d=1 与基点 G）
        let g_x = URL_SAFE_NO_PAD.encode(
            [0x6b,0x17,0xd1,0xf2,0xe1,0x2c,0x42,0x47,0xf8,0xbc,0xe6,0xe5,0x63,0xa4,0x40,0xf2,
             0x77,0x03,0x7d,0x81,0x2d,0xeb,0x33,0xa0,0xf4,0xa1,0x39,0x45,0xd8,0x98,0xc2,0x96]
        );
        let g_y = URL_SAFE_NO_PAD.encode(
            [0x4f,0xe3,0x42,0xe2,0xfe,0x1a,0x7f,0x9b,0x8e,0xe7,0xeb,0x4a,0x7c,0x0f,0x9e,0x16,
             0x2b,0xce,0x33,0x57,0x6b,0x31,0x5e,0xce,0xcb,0xb6,0x40,0x68,0x37,0xbf,0x51,0xf5]
        );
        let mut d_one = [0u8; 32];
        d_one[31] = 1;
        let jwk = json!({ "kty": "EC", "crv": "P-256", "x": g_x, "y": g_y, "d": URL_SAFE_NO_PAD.encode(d_one) });
        let converted = jwk_to_pkcs8_b64(&jwk).unwrap();
        let jwt2 = sign_dpop_jws(&converted, "POST", STS_TOKEN_ENDPOINT).unwrap();
        assert_eq!(jwt2.split('.').count(), 3);
    }

    #[test]
    fn phone_masking_and_identifier_detection_behave_like_plugin() {
        assert_eq!(mask_phone("0086-13800138000").as_deref(), Some("138****8000"));
        assert_eq!(mask_phone("+86 13912345678").as_deref(), Some("139****5678"));
        assert_eq!(mask_phone("12345"), None);
        assert!(looks_like_identifier("iam::abc:user:hw123456"));
        assert!(looks_like_identifier("hw1234567890"));
        assert!(looks_like_identifier("0123456789abcdef0123456789abcdef"));
        assert!(!looks_like_identifier("138****8000"));
        assert!(!looks_like_identifier("张三"));
    }

    #[test]
    fn allowed_signed_url_isolates_stations() {
        assert!(is_allowed_signed_url("https://snap-access.cn-north-4.myhuaweicloud.com/api/v2/chat/completions", "cn"));
        assert!(is_allowed_signed_url("https://opengw.developer.huaweicloud.com/api/v1/gateway/config", "cn"));
        assert!(!is_allowed_signed_url("https://snap-access.ap-southeast-1.myhuaweicloud.com/api/v2/chat/completions", "cn"));
        assert!(is_allowed_signed_url("https://snap-access.ap-southeast-1.myhuaweicloud.com/api/v2/chat/completions", "global"));
        assert!(!is_allowed_signed_url("https://opengw.developer.huaweicloud.com/api/v1/gateway/config", "global"));
        assert!(!is_allowed_signed_url("https://iam.cn-north-4.myhuaweicloud.com/v3.0/OS-USER/users/1", "cn"));
    }
}
