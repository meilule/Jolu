//! 套餐额度辅助凭据（按连接可选保存、DPAPI 加密落库、绝不出后端）。
//!
//! 覆盖三家「推理用 API Key，但套餐额度需额外控制面或网页会话」的官方套餐：
//! - 火山方舟 Coding Plan / Agent Plan：控制面 `open.volcengineapi.com` 火山 V4 签名（`GetCodingPlanUsage` / `GetAFPUsage`）；
//! - 腾讯云 Token Plan 企业版：`tokenhub.tencentcloudapi.com` `TC3-HMAC-SHA256` 签名（`DescribeTokenPlanList` / `DescribeTokenPlan`）；
//! - StepFun Step Plan：`platform.stepfun.{com,ai}` 网页会话（`Oasis-Token` 书签脚本导入，自动 `RefreshToken` 续期）。
//!
//! 纪律（AGENTS.md §4）：
//! - 所有原始密钥与 Cookie 只在后端使用，前端 DTO 仅返回 `has_quota_extras` 与脱敏提示；
//! - 上游错误正文不回显凭据；不跟随重定向；超时 15 秒；未知值 / 未配置 / 不支持 / 失败分别表达。

use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use ring::hmac;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::quota::{self, stepfun_plan, QuotaState, QuotaWindow};

const PREFIX: &str = "jolu-qextra:v1:";
const VOLC_OPENAPI_HOST: &str = "open.volcengineapi.com";
const VOLC_API_VERSION: &str = "2024-01-01";
const VOLC_SERVICE: &str = "ark";
const VOLC_CONTENT_TYPE: &str = "application/json";

const TC_API_HOST: &str = "tokenhub.tencentcloudapi.com";
const TC_API_VERSION: &str = "2026-03-22";
const TC_API_SERVICE: &str = "tokenhub";
const TC_CONTENT_TYPE: &str = "application/json; charset=utf-8";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExtrasKind {
    Volcengine,
    TencentEnterprise,
    StepFun,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum StoredExtras {
    Volcengine {
        access_key_id: String,
        secret_access_key: String,
    },
    Tencent {
        secret_id: String,
        secret_key: String,
    },
    Stepfun {
        site: String,
        access: String,
        refresh: String,
        web_id: String,
        account: String,
    },
}

fn under(path: &str, prefix: &str) -> bool {
    path == prefix || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'))
}

/// 按连接的 base_url 判定是否支持配置套餐额度辅助凭据。
pub(crate) fn kind_for_base(base_url: &str) -> Option<ExtrasKind> {
    let url = reqwest::Url::parse(base_url.trim()).ok()?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    let path = url.path().trim_end_matches('/');
    if host.starts_with("ark.") && host.ends_with(".volces.com")
        && (under(path, "/api/coding") || under(path, "/api/plan"))
    {
        return Some(ExtrasKind::Volcengine);
    }
    if matches!(
        host.as_str(),
        "tokenhub.tencentmaas.com" | "tokenhub-intl.tencentmaas.com" | "tokenhub-intl.tencentcloudmaas.com"
    ) && under(path, "/plan")
    {
        return Some(ExtrasKind::TencentEnterprise);
    }
    if matches!(host.as_str(), "api.stepfun.com" | "api.stepfun.ai") && under(path, "/step_plan") {
        return Some(ExtrasKind::StepFun);
    }
    None
}

/// 绑定连接 ID 加密封存辅助凭据（Windows DPAPI）。
pub(crate) fn seal(connection_id: &str, extras: &StoredExtras) -> Result<String, String> {
    let plain = serde_json::to_vec(extras).map_err(|_| "无法序列化套餐额度凭据".to_string())?;
    let entropy = format!("jolu-qextra:{connection_id}");
    let protected = crate::auth_snapshot::protect(&plain, entropy.as_bytes(), true)?;
    Ok(format!("{PREFIX}{}", STANDARD.encode(protected)))
}

/// 解封连接保存的辅助凭据。
pub(crate) fn unseal(connection_id: &str, raw: &str) -> Result<StoredExtras, String> {
    let data = raw
        .strip_prefix(PREFIX)
        .filter(|s| s.len() <= 256 * 1024)
        .ok_or_else(|| "套餐额度凭据格式无效，请重新配置".to_string())?;
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| "套餐额度凭据解码失败，请重新配置".to_string())?;
    let entropy = format!("jolu-qextra:{connection_id}");
    let plain = crate::auth_snapshot::protect(&bytes, entropy.as_bytes(), false)
        .map_err(|_| "套餐额度凭据无法解锁，请重新配置".to_string())?;
    serde_json::from_slice(&plain).map_err(|_| "套餐额度凭据解析失败，请重新配置".to_string())
}

/// 生成给前端 DTO 展示的脱敏提示，绝不暴露原始密钥或 Cookie。
pub(crate) fn hint_for(connection_id: &str, sealed: Option<&str>) -> Option<String> {
    let raw = sealed.filter(|s| !s.trim().is_empty())?;
    if crate::validation::isolated() {
        return Some("已配置（隔离模式）".into());
    }
    match unseal(connection_id, raw) {
        Ok(StoredExtras::Volcengine { access_key_id, .. }) => {
            Some(format!("AK {}", crate::connections::mask(&access_key_id)))
        }
        Ok(StoredExtras::Tencent { secret_id, .. }) => {
            Some(format!("SecretId {}", crate::connections::mask(&secret_id)))
        }
        Ok(StoredExtras::Stepfun { site, account, .. }) => {
            let label = if site == "ai" { "国际站" } else { "国内站" };
            let acct = crate::connections::mask(&account);
            Some(format!("StepFun {label}会话（{acct}）"))
        }
        Err(_) => Some("已配置（需重新保存）".into()),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&k, data).as_ref().to_vec()
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub(crate) fn parse_num(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|n| n.is_finite())
}

pub(crate) fn parse_timestamp_iso(value: Option<&Value>) -> Option<String> {
    if let Some(s) = value.and_then(Value::as_str) {
        let trimmed = s.trim();
        if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
            return Some(dt.with_timezone(&Utc).to_rfc3339());
        }
    }
    let n = parse_num(value)?;
    if n <= 0.0 {
        return None;
    }
    let (secs, nanos) = if n > 1e11 {
        let ms = n.round() as i64;
        (ms / 1000, ((ms % 1000).max(0) * 1_000_000) as u32)
    } else {
        (n.round() as i64, 0)
    };
    DateTime::from_timestamp(secs, nanos).map(|dt| dt.to_rfc3339())
}

/* ─────────────────────── 火山方舟 Coding / Agent Plan ─────────────────────── */

fn volc_plan_of(base_url: &str) -> Option<(&'static str, &'static str, String)> {
    let url = reqwest::Url::parse(base_url.trim()).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    if !(host.starts_with("ark.") && host.ends_with(".volces.com")) {
        return None;
    }
    let labels: Vec<&str> = host.split('.').collect();
    let region = if labels.len() == 4 && labels[0] == "ark" && !labels[1].is_empty() {
        labels[1].to_string()
    } else {
        "cn-beijing".to_string()
    };
    let path = url.path().trim_end_matches('/');
    if under(path, "/api/coding") {
        Some(("GetCodingPlanUsage", "Coding Plan", region))
    } else if under(path, "/api/plan") {
        Some(("GetAFPUsage", "Agent Plan", region))
    } else {
        None
    }
}

/// 火山引擎 OpenAPI V4 签名（严格对照 `volc-sdk-golang` 与 Magpie `volcSign`）。
pub(crate) fn volc_sign(
    ak: &str,
    sk: &str,
    region: &str,
    canonical_query: &str,
    body: &[u8],
    now: DateTime<Utc>,
) -> (String, String, String) {
    let x_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date = &x_date[..8];
    let content_sha = sha256_hex(body);
    let signed = "content-type;host;x-content-sha256;x-date";
    let canonical = format!(
        "POST\n/\n{canonical_query}\ncontent-type:{VOLC_CONTENT_TYPE}\nhost:{VOLC_OPENAPI_HOST}\nx-content-sha256:{content_sha}\nx-date:{x_date}\n\n{signed}\n{content_sha}"
    );
    let scope = format!("{date}/{region}/{VOLC_SERVICE}/request");
    let to_sign = format!("HMAC-SHA256\n{x_date}\n{scope}\n{}", sha256_hex(canonical.as_bytes()));
    let k_date = hmac_sha256(sk.as_bytes(), date.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, VOLC_SERVICE.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"request");
    let sig = hex_lower(&hmac_sha256(&k_signing, to_sign.as_bytes()));
    let auth = format!("HMAC-SHA256 Credential={ak}/{scope}, SignedHeaders={signed}, Signature={sig}");
    (auth, x_date, content_sha)
}

fn volc_window_meta(level: &str) -> Option<(&'static str, &'static str)> {
    match level.trim().to_ascii_lowercase().as_str() {
        "session" => Some(("5h", "5 小时额度")),
        "weekly" => Some(("7d", "周额度")),
        "monthly" => Some(("30d", "月额度")),
        _ => None,
    }
}

pub(crate) fn parse_volc_coding_plan(result: &Value) -> Vec<QuotaWindow> {
    let Some(items) = result.get("QuotaUsage").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut windows = Vec::new();
    for item in items {
        let Some((key, name)) = item.get("Level").and_then(Value::as_str).and_then(volc_window_meta) else {
            continue;
        };
        let Some(percent) = parse_num(item.get("Percent")).filter(|v| (0.0..=100.0).contains(v)) else {
            continue;
        };
        windows.push(QuotaWindow {
            key: key.into(),
            window_name: name.into(),
            used_percent: Some(percent),
            amount_text: None,
            remaining_text: None,
            resets_at: parse_timestamp_iso(item.get("ResetTimestamp")),
        });
    }
    windows
}

pub(crate) fn parse_volc_afp(result: &Value) -> (Vec<QuotaWindow>, Option<String>) {
    let mut windows = Vec::new();
    for (field, level) in [
        ("AFPFiveHour", "session"),
        ("AFPWeekly", "weekly"),
        ("AFPMonthly", "monthly"),
    ] {
        let Some(bucket) = result.get(field).filter(|v| v.is_object()) else {
            continue;
        };
        let Some((key, name)) = volc_window_meta(level) else { continue };
        let (used_percent, amount_text) = if let Some(p) = parse_num(bucket.get("Percent")) {
            (Some(p.clamp(0.0, 100.0)), None)
        } else {
            let used = parse_num(bucket.get("Used"));
            let limit = parse_num(bucket.get("Quota")).or_else(|| parse_num(bucket.get("Total")));
            match (used, limit) {
                (Some(u), Some(l)) if l > 0.0 => (
                    Some((u / l * 100.0).clamp(0.0, 100.0)),
                    Some(format!("{u:.0} / {l:.0}")),
                ),
                _ => continue,
            }
        };
        let resets_at = parse_timestamp_iso(bucket.get("ResetTime"))
            .or_else(|| parse_timestamp_iso(bucket.get("ResetTimestamp")));
        windows.push(QuotaWindow {
            key: key.into(),
            window_name: name.into(),
            used_percent,
            amount_text,
            remaining_text: None,
            resets_at,
        });
    }
    let tier = result
        .get("Tier")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    (windows, tier)
}

fn volc_is_auth_code(code: &str) -> bool {
    let lower = code.to_ascii_lowercase();
    ["accesskey", "signature", "accessdenied", "unauthorized", "forbidden", "credential", "authfailure"]
        .iter()
        .any(|needle| lower.contains(needle))
}

fn query_volcengine(base_url: &str, ak: &str, sk: &str) -> QuotaState {
    let Some((action, plan_label, region)) = volc_plan_of(base_url) else {
        return QuotaState::Unsupported { reason: "该地址不是火山方舟 Coding / Agent Plan 套餐入口".into() };
    };
    let client = match quota::client() {
        Ok(c) => c,
        Err(e) => return QuotaState::Failed { reason: e },
    };
    let query = format!("Action={action}&Version={VOLC_API_VERSION}");
    let body = b"{}";
    let (auth, x_date, sha) = volc_sign(ak, sk, &region, &query, body, Utc::now());
    let url = format!("https://{VOLC_OPENAPI_HOST}/?{query}");
    let resp = match client
        .post(&url)
        .header("Content-Type", VOLC_CONTENT_TYPE)
        .header("X-Date", x_date)
        .header("X-Content-Sha256", sha)
        .header("Authorization", auth)
        .header("Accept", "application/json")
        .body(body.as_slice())
        .send()
    {
        Ok(r) => r,
        Err(e) if e.is_timeout() => return QuotaState::Failed { reason: "火山方舟套餐额度查询超时（15 秒）".into() },
        Err(_) => return QuotaState::Failed { reason: "火山方舟套餐额度查询失败，请检查网络后刷新".into() },
    };
    let status = resp.status();
    let raw = match resp.text() {
        Ok(t) => t,
        Err(_) => return QuotaState::Failed { reason: "读取火山方舟额度响应失败".into() },
    };
    let parsed: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => {
            if matches!(status.as_u16(), 401 | 403) {
                return QuotaState::Unauthorized { reason: "火山方舟 AccessKey 鉴权失败，请检查只读 IAM 密钥".into() };
            }
            return QuotaState::Failed { reason: format!("火山方舟套餐接口返回 HTTP {}", status.as_u16()) };
        }
    };
    if let Some(err) = parsed.pointer("/ResponseMetadata/Error") {
        let code = err.get("Code").and_then(Value::as_str).unwrap_or("");
        if !code.is_empty() {
            if volc_is_auth_code(code) || matches!(status.as_u16(), 401 | 403) {
                return QuotaState::Unauthorized {
                    reason: format!("火山方舟 AccessKey 鉴权失败（{code}），请确认密钥有效且有 Ark 只读权限"),
                };
            }
            return QuotaState::Failed { reason: format!("火山方舟套餐查询失败（{code}）") };
        }
    }
    if !status.is_success() {
        return QuotaState::Failed { reason: format!("火山方舟套餐接口返回 HTTP {}", status.as_u16()) };
    }
    let result = parsed.get("Result").unwrap_or(&Value::Null);
    let (windows, plan) = if action == "GetAFPUsage" {
        let (ws, tier) = parse_volc_afp(result);
        let label = match tier {
            Some(t) => format!("{plan_label} {t}"),
            None => plan_label.to_string(),
        };
        (ws, Some(label))
    } else {
        (parse_volc_coding_plan(result), Some(plan_label.to_string()))
    };
    if windows.is_empty() {
        return QuotaState::Unsupported {
            reason: format!("该火山引擎账号下未检测到生效中的 {plan_label} 额度窗口"),
        };
    }
    QuotaState::Ok { windows, plan, account: None }
}

/* ─────────────────────── 腾讯云 Token Plan 企业版 ─────────────────────── */

fn tencent_enterprise_region(base_url: &str) -> Option<&'static str> {
    let url = reqwest::Url::parse(base_url.trim()).ok()?;
    let path = url.path().trim_end_matches('/');
    if !under(path, "/plan") {
        return None;
    }
    match url.host_str()?.to_ascii_lowercase().as_str() {
        "tokenhub.tencentmaas.com" => Some("ap-guangzhou"),
        "tokenhub-intl.tencentmaas.com" => Some("ap-singapore"),
        _ => None,
    }
}

/// 腾讯云 `TC3-HMAC-SHA256` 签名（对照官方签名文档与 Magpie `tc3Sign`）。
pub(crate) fn tc3_sign(
    secret_id: &str,
    secret_key: &str,
    service: &str,
    host: &str,
    action: &str,
    payload: &[u8],
    ts: DateTime<Utc>,
) -> String {
    let date = ts.format("%Y-%m-%d").to_string();
    let signed = "content-type;host;x-tc-action";
    let action_lower = action.to_ascii_lowercase();
    let canonical = format!(
        "POST\n/\n\ncontent-type:{TC_CONTENT_TYPE}\nhost:{host}\nx-tc-action:{action_lower}\n\n{signed}\n{}",
        sha256_hex(payload)
    );
    let scope = format!("{date}/{service}/tc3_request");
    let to_sign = format!(
        "TC3-HMAC-SHA256\n{}\n{scope}\n{}",
        ts.timestamp(),
        sha256_hex(canonical.as_bytes())
    );
    let k_date = hmac_sha256(format!("TC3{secret_key}").as_bytes(), date.as_bytes());
    let k_service = hmac_sha256(&k_date, service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"tc3_request");
    let sig = hex_lower(&hmac_sha256(&k_signing, to_sign.as_bytes()));
    format!("TC3-HMAC-SHA256 Credential={secret_id}/{scope}, SignedHeaders={signed}, Signature={sig}")
}

fn add_months_utc(dt: DateTime<Utc>, months: u32) -> Option<DateTime<Utc>> {
    let total = (dt.year() as i64) * 12 + (dt.month0() as i64) + (months as i64);
    let year = (total / 12) as i32;
    let month = (total % 12) as u32 + 1;
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 { 29 } else { 28 },
        _ => 28,
    };
    let day = dt.day().min(max_day);
    let date = NaiveDate::from_ymd_opt(year, month, day)?;
    Utc.from_local_datetime(&date.and_time(dt.time())).single()
}

pub(crate) fn parse_tencent_plan_window(plan: &Value, now: DateTime<Utc>) -> Option<QuotaWindow> {
    let pk = plan.get("PackageInfo")?.as_object()?;
    let limit = parse_num(pk.get("CycleQuota"))
        .filter(|v| *v > 0.0)
        .or_else(|| parse_num(pk.get("TotalQuota")).filter(|v| *v > 0.0))?;
    let used = parse_num(pk.get("TotalUsed"))?;
    let is_tokens = plan
        .get("ProductType")
        .and_then(Value::as_str)
        .is_some_and(|s| s.eq_ignore_ascii_case("enterprise-auto"));
    let unit = if is_tokens { "tokens" } else { "credits" };
    let team_name = plan
        .get("Name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let window_name = match team_name {
        Some(n) => format!("{n} · 月周期额度"),
        None => "月周期额度".to_string(),
    };
    let mut resets_at = plan
        .pointer("/TokenSummary/CycleEndTime")
        .and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s.trim()).ok())
        .map(|dt| dt.with_timezone(&Utc));
    if resets_at.is_none() {
        let cycle_unit = pk.get("CycleUnit").and_then(Value::as_str).unwrap_or("month");
        if cycle_unit.is_empty() || cycle_unit.eq_ignore_ascii_case("month") {
            if let Some(start) = pk
                .get("StartTime")
                .and_then(Value::as_str)
                .and_then(|s| DateTime::parse_from_rfc3339(s.trim()).ok())
                .map(|dt| dt.with_timezone(&Utc))
            {
                let mut n = parse_num(pk.get("CurrentCycle")).unwrap_or(1.0).max(1.0) as u32;
                let mut end = add_months_utc(start, n);
                while let Some(candidate) = end {
                    if candidate > now || n >= 1200 {
                        break;
                    }
                    n += 1;
                    end = add_months_utc(start, n);
                }
                if let (Some(candidate), Some(exp)) = (
                    end,
                    pk.get("ExpireTime")
                        .and_then(Value::as_str)
                        .and_then(|s| DateTime::parse_from_rfc3339(s.trim()).ok())
                        .map(|dt| dt.with_timezone(&Utc)),
                ) {
                    resets_at = Some(if exp < candidate { exp } else { candidate });
                } else {
                    resets_at = end;
                }
            }
        }
    }
    let remaining = (limit - used).max(0.0);
    Some(QuotaWindow {
        key: "30d".into(),
        window_name,
        used_percent: Some((used / limit * 100.0).clamp(0.0, 100.0)),
        amount_text: Some(format!("{used:.0} / {limit:.0} {unit}")),
        remaining_text: Some(format!("剩 {remaining:.0} {unit}")),
        resets_at: resets_at.map(|dt| dt.to_rfc3339()),
    })
}

fn tencent_api_call(
    client: &reqwest::blocking::Client,
    secret_id: &str,
    secret_key: &str,
    region: &str,
    action: &str,
    params: &Value,
) -> Result<Value, QuotaState> {
    let payload = serde_json::to_vec(params).map_err(|_| QuotaState::Failed { reason: "构造腾讯云请求失败".into() })?;
    let now = Utc::now();
    let auth = tc3_sign(secret_id, secret_key, TC_API_SERVICE, TC_API_HOST, action, &payload, now);
    let resp = client
        .post(format!("https://{TC_API_HOST}/"))
        .header("Content-Type", TC_CONTENT_TYPE)
        .header("X-TC-Action", action)
        .header("X-TC-Version", TC_API_VERSION)
        .header("X-TC-Region", region)
        .header("X-TC-Timestamp", now.timestamp().to_string())
        .header("Authorization", auth)
        .body(payload)
        .send()
        .map_err(|e| {
            if e.is_timeout() {
                QuotaState::Failed { reason: "腾讯云 Token Plan 查询超时（15 秒）".into() }
            } else {
                QuotaState::Failed { reason: "腾讯云 Token Plan 查询失败，请检查网络后刷新".into() }
            }
        })?;
    let status = resp.status();
    let raw = resp.text().map_err(|_| QuotaState::Failed { reason: "读取腾讯云响应失败".into() })?;
    let parsed: Value = serde_json::from_str(&raw).map_err(|_| QuotaState::Failed {
        reason: format!("腾讯云接口返回无法解析（HTTP {}）", status.as_u16()),
    })?;
    if let Some(err) = parsed.pointer("/Response/Error") {
        let code = err.get("Code").and_then(Value::as_str).unwrap_or("");
        if !code.is_empty() {
            let lower = code.to_ascii_lowercase();
            if lower.starts_with("authfailure") || lower.contains("unauthorized") {
                return Err(QuotaState::Unauthorized {
                    reason: format!("腾讯云密钥鉴权失败（{code}），请确认 SecretId / SecretKey 与 TokenHub 只读权限"),
                });
            }
            return Err(QuotaState::Failed { reason: format!("腾讯云套餐查询失败（{code}）") });
        }
    }
    if !status.is_success() {
        return Err(QuotaState::Failed { reason: format!("腾讯云接口返回 HTTP {}", status.as_u16()) });
    }
    Ok(parsed)
}

fn query_tencent_enterprise(base_url: &str, secret_id: &str, secret_key: &str) -> QuotaState {
    let Some(region) = tencent_enterprise_region(base_url) else {
        return QuotaState::Unsupported {
            reason: "腾讯云个人版 Token Plan 暂未提供额度查询 API，请在控制台查看".into(),
        };
    };
    let client = match quota::client() {
        Ok(c) => c,
        Err(e) => return QuotaState::Failed { reason: e },
    };
    let list_body = match tencent_api_call(
        &client,
        secret_id,
        secret_key,
        region,
        "DescribeTokenPlanList",
        &serde_json::json!({ "Offset": 0, "Limit": 100 }),
    ) {
        Ok(v) => v,
        Err(state) => return state,
    };
    let Some(set) = list_body.pointer("/Response/TokenPlanSet").and_then(Value::as_array) else {
        return QuotaState::Failed { reason: "腾讯云套餐列表响应缺少 TokenPlanSet".into() };
    };
    let now = Utc::now();
    let mut windows = Vec::new();
    for item in set {
        let Some(team_id) = item.get("TeamId").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        let mut merged = item.clone();
        if let Ok(detail) = tencent_api_call(
            &client,
            secret_id,
            secret_key,
            region,
            "DescribeTokenPlan",
            &serde_json::json!({ "TeamId": team_id }),
        ) {
            if let Some(resp) = detail.get("Response").filter(|v| v.is_object()) {
                if let Some(pkg) = resp.get("PackageInfo").filter(|v| !v.is_null()) {
                    merged["PackageInfo"] = pkg.clone();
                }
                if let Some(summary) = resp.get("TokenSummary").filter(|v| !v.is_null()) {
                    merged["TokenSummary"] = summary.clone();
                }
                if let Some(pt) = resp.get("ProductType").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    merged["ProductType"] = Value::String(pt.to_string());
                }
            }
        }
        if let Some(mut w) = parse_tencent_plan_window(&merged, now) {
            if set.len() > 1 {
                w.key = format!("30d:{team_id}");
            }
            windows.push(w);
        }
    }
    if windows.is_empty() {
        return QuotaState::Unsupported {
            reason: format!("该腾讯云账号在 {region} 区域未查到可见的企业 Token Plan"),
        };
    }
    QuotaState::Ok {
        windows,
        plan: Some("Token Plan 企业版".into()),
        account: None,
    }
}

/* ─────────────────────── 统一调度入口 ─────────────────────── */

pub(crate) fn stepfun_bookmarklet() -> String {
    stepfun_plan::bookmarklet()
}

pub(crate) fn parse_stepfun_paste(expected_site: &str, raw: &str) -> Result<StoredExtras, String> {
    stepfun_plan::parse_paste(expected_site, raw)
}

pub(crate) fn verify_stepfun_session(extras: &StoredExtras) -> Result<(), String> {
    stepfun_plan::verify_session(extras)
}

/// 携带连接辅助凭据执行套餐额度查询；若会话在查询中轮换，通过第二返回值通知调用方写回。
pub(crate) fn query_with_extras(
    connection_id: &str,
    base_url: &str,
    sealed_extras: Option<&str>,
) -> Option<(QuotaState, Option<StoredExtras>)> {
    let kind = kind_for_base(base_url)?;
    let Some(raw) = sealed_extras.filter(|s| !s.trim().is_empty()) else {
        let reason = match kind {
            ExtrasKind::Volcengine => {
                "火山方舟 Coding / Agent Plan 额度需配置只读控制面 AccessKey ID 与 Secret（在「编辑连接 → 套餐额度凭据」填写）"
            }
            ExtrasKind::TencentEnterprise => {
                "腾讯云 Token Plan 企业版额度需配置只读 SecretId 与 SecretKey（在「编辑连接 → 套餐额度凭据」填写）"
            }
            ExtrasKind::StepFun => {
                "StepFun Step Plan 额度需绑定官网登录会话（在「编辑连接 → 套餐额度凭据」粘贴书签结果）"
            }
        };
        return Some((QuotaState::Unsupported { reason: reason.into() }, None));
    };
    let extras = match unseal(connection_id, raw) {
        Ok(v) => v,
        Err(reason) => return Some((QuotaState::Failed { reason }, None)),
    };
    match (kind, extras) {
        (ExtrasKind::Volcengine, StoredExtras::Volcengine { access_key_id, secret_access_key }) => {
            Some((query_volcengine(base_url, &access_key_id, &secret_access_key), None))
        }
        (ExtrasKind::TencentEnterprise, StoredExtras::Tencent { secret_id, secret_key }) => {
            Some((query_tencent_enterprise(base_url, &secret_id, &secret_key), None))
        }
        (ExtrasKind::StepFun, StoredExtras::Stepfun { access, refresh, web_id, account, .. }) => {
            Some(stepfun_plan::query(base_url, access, refresh, web_id, account))
        }
        _ => Some((
            QuotaState::Failed { reason: "已保存的套餐额度凭据与当前服务地址类型不匹配，请在编辑连接中重新配置".into() },
            None,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use serde_json::json;

    #[test]
    fn volc_sign_matches_official_sdk_vectors() {
        let now = Utc.with_ymd_and_hms(2026, 10, 9, 8, 30, 15).unwrap();
        for (region, action, expected_sig) in [
            ("cn-beijing", "GetCodingPlanUsage", "deb80c0cd8bd77768ca40f6d47c7204621c0994428f6ab77e23b76e15dc4c047"),
            ("cn-shanghai", "GetAFPUsage", "8a241be0996c93de4dfcd9e8b1db37494bf63170804fcaebe8380ff7dca2bb23"),
        ] {
            let query = format!("Action={action}&Version=2024-01-01");
            let (auth, x_date, sha) = volc_sign("AKLTexample", "c2VjcmV0LWV4YW1wbGU=", region, &query, b"{}", now);
            let want = format!(
                "HMAC-SHA256 Credential=AKLTexample/20261009/{region}/ark/request, SignedHeaders=content-type;host;x-content-sha256;x-date, Signature={expected_sig}"
            );
            assert_eq!(auth, want);
            assert_eq!(x_date, "20261009T083015Z");
            assert_eq!(sha, "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a");
        }
    }

    #[test]
    fn tc3_sign_matches_tencent_official_doc_vector() {
        let payload = b"{\"Limit\": 1, \"Filters\": [{\"Values\": [\"\\u672a\\u547d\\u540d\"], \"Name\": \"instance-name\"}]}";
        assert_eq!(sha256_hex(payload), "35e9c5b0e3ae67532d3c9f17ead6c90222632e5b1ff7f6e89887f1398934f064");
        let id = format!("AKID{}", "*".repeat(32));
        let key = "*".repeat(32);
        let ts = DateTime::from_timestamp(1551113065, 0).unwrap();
        let got = tc3_sign(&id, &key, "cvm", "cvm.tencentcloudapi.com", "DescribeInstances", payload, ts);
        let want = format!(
            "TC3-HMAC-SHA256 Credential={id}/2019-02-25/cvm/tc3_request, SignedHeaders=content-type;host;x-tc-action, Signature=10b1a37a7301a02ca19a647ad722d5e43b4b3cff309d421d85b46093f6ab6c4f"
        );
        assert_eq!(got, want);
    }

    #[test]
    fn volc_coding_and_afp_parsers_map_windows_and_tier() {
        let ws = parse_volc_coding_plan(&json!({
            "QuotaUsage": [
                {"Level": "session", "Percent": 10.5, "ResetTimestamp": 1758100000},
                {"Level": "weekly", "Percent": 20.25, "ResetTimestamp": 1758200000},
                {"Level": "monthly", "Percent": "30.75", "ResetTimestamp": 1758300000},
                {"Level": "daily", "Percent": 1}
            ]
        }));
        assert_eq!(ws.len(), 3);
        assert_eq!(ws[0].key, "5h");
        assert_eq!(ws[0].used_percent, Some(10.5));
        assert_eq!(ws[2].key, "30d");
        assert_eq!(ws[2].used_percent, Some(30.75));

        let (afp, tier) = parse_volc_afp(&json!({
            "Tier": "Pro",
            "AFPFiveHour": {"Quota": 100, "Used": 42, "ResetTime": 1790000000000i64},
            "AFPWeekly": {"Quota": 0, "Used": 5},
            "AFPMonthly": {"Percent": 25.0, "ResetTimestamp": 1791000000}
        }));
        assert_eq!(tier.as_deref(), Some("Pro"));
        assert_eq!(afp.len(), 2);
        assert_eq!(afp[0].used_percent, Some(42.0));
        assert_eq!(afp[0].amount_text.as_deref(), Some("42 / 100"));
        assert_eq!(afp[1].key, "30d");
        assert_eq!(afp[1].used_percent, Some(25.0));
    }

    #[test]
    fn tencent_enterprise_window_parses_credits_tokens_and_cycle_end() {
        let now = Utc.with_ymd_and_hms(2026, 4, 10, 0, 0, 0).unwrap();
        let w = parse_tencent_plan_window(&json!({
            "TeamId": "team-1",
            "Name": "研发组",
            "ProductType": "enterprise",
            "PackageInfo": {"TotalQuota": "1000000", "TotalUsed": "100000", "CycleQuota": "1000000", "CycleUnit": "month"},
            "TokenSummary": {"CycleEndTime": "2026-05-01T00:00:00+08:00"}
        }), now).unwrap();
        assert_eq!(w.used_percent, Some(10.0));
        assert_eq!(w.amount_text.as_deref(), Some("100000 / 1000000 credits"));
        assert_eq!(w.resets_at.as_deref(), Some("2026-04-30T16:00:00+00:00"));
    }

    #[test]
    fn kind_for_base_matches_only_exact_plan_endpoints() {
        assert_eq!(kind_for_base("https://ark.cn-beijing.volces.com/api/coding/v3"), Some(ExtrasKind::Volcengine));
        assert_eq!(kind_for_base("https://ark.cn-beijing.volces.com/api/plan"), Some(ExtrasKind::Volcengine));
        assert_eq!(kind_for_base("https://ark.cn-beijing.volces.com/api/v3"), None);
        assert_eq!(kind_for_base("https://tokenhub.tencentmaas.com/plan/v3"), Some(ExtrasKind::TencentEnterprise));
        assert_eq!(kind_for_base("https://api.lkeap.cloud.tencent.com/plan/v3"), None);
        assert_eq!(kind_for_base("https://api.stepfun.com/step_plan/v1"), Some(ExtrasKind::StepFun));
        assert_eq!(kind_for_base("https://api.stepfun.com/v1"), None);
    }
}
