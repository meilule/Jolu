//! 华为云码道（CodeArts Agent，国内站 & 国际站）实时模型拉取与额度查询。
//!
//! 协议参考 MIT 开源插件 `magpie-community/plugins`（`packages/codearts/index.mjs`）：
//! - 模型清单：
//!   1. 国内站 `opengw /api/v1/gateway/config`（免费每日池模型，领取今日免费权益 `/api/v1/benefit/claim` 后生效）；
//!   2. `snap-access /v1/model/builtin`（内置套餐模型）；
//!   3. `snap-access /v1/agent-center/agents/useragents` + `agents/detail`（补全主 Agent 模型清单并剔除 `-vl` 视觉模型）。
//! - 额度查询：
//!   1. `snap-access /snap-manager/v1/statistics/plugin`（总积分 / 基础 / 按需 / 赠送积分包，及国际站 Token 套餐）；
//!   2. `snap-access /snap-manager/v1/package/credit/page` + `/v1/ops/credit/overview`（补全周期重置与批次到期时间）；
//!   3. 国内站 `opengw /api/v1/user/tokens/balance`（每日免费 Token 池）。

use chrono::{DateTime, FixedOffset, Utc};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use crate::auth::browser::codearts::{
    self, random_hex, sign_for_station, station_for, RefreshErr, Session, EARLY_REFRESH_MS,
};
use crate::quota::{AccountMetadata, QuotaState, QuotaWindow};

const MAIN_AGENT_FALLBACK_ID: &str = "a8bcb36232554267a5142361cc25a393";
const BUILTIN_CATALOG: &[&str] = &[
    "GLM-5.2",
    "GLM-5.1",
    "glm-5.3-flash",
    "openpangu-2.0-flash",
    "openpangu-2.0-pro",
    "deepseek-v4-flash-0731",
    "deepseek-v4-pro-0813",
    "deepseek-v4.1-flash",
];
pub(crate) const BENEFIT_MODEL_FALLBACK: &[&str] = &[
    "glm-5.3-flash",
    "deepseek-v4.1-flash",
    "deepseek-v4-flash-0731",
    "deepseek-v4-pro-0813",
];

static BENEFIT_CLAIM_CACHE: LazyLock<Mutex<HashMap<String, (String, bool, i64)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn builtin_model_ids() -> Vec<String> {
    BUILTIN_CATALOG.iter().map(|s| (*s).to_string()).collect()
}

pub(crate) fn beijing_day(now_ms: i64) -> String {
    let offset = FixedOffset::east_opt(8 * 3600).unwrap();
    DateTime::from_timestamp_millis(now_ms)
        .unwrap_or_else(Utc::now)
        .with_timezone(&offset)
        .format("%Y-%m-%d")
        .to_string()
}

pub(crate) fn next_beijing_midnight_ms(now_ms: i64) -> i64 {
    let day = beijing_day(now_ms);
    let iso = format!("{day}T00:00:00+08:00");
    chrono::DateTime::parse_from_rfc3339(&iso)
        .map(|dt| dt.timestamp_millis() + 86_400_000)
        .unwrap_or(now_ms + 86_400_000)
}

fn vendor_date_ms(v: Option<&Value>) -> Option<i64> {
    let v = v?;
    if let Some(n) = v.as_i64().filter(|x| *x > 0) {
        return Some(if n < 100_000_000_000 { n * 1000 } else { n });
    }
    if let Some(f) = v.as_f64().filter(|x| x.is_finite() && *x > 0.0) {
        let n = f as i64;
        return Some(if n < 100_000_000_000 { n * 1000 } else { n });
    }
    let s = v.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(n) = s.parse::<i64>() {
        if n > 0 {
            return Some(if n < 100_000_000_000 { n * 1000 } else { n });
        }
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(dt.timestamp_millis());
    }
    let normalized = s.replace(' ', "T");
    let with_sec = if normalized.len() == 10 {
        format!("{normalized}T00:00:00+08:00")
    } else if normalized.len() == 16 {
        format!("{normalized}:00+08:00")
    } else if normalized.len() == 19 {
        format!("{normalized}+08:00")
    } else {
        normalized
    };
    chrono::DateTime::parse_from_rfc3339(&with_sec)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

fn ms_to_iso(ms: i64) -> Option<String> {
    DateTime::from_timestamp_millis(ms).map(|dt| dt.to_rfc3339())
}

fn num_f64(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().filter(|x| x.is_finite()).unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok().filter(|x| x.is_finite()).unwrap_or(0.0),
        _ => 0.0,
    }
}

fn format_credit(n: f64) -> String {
    let v = n.max(0.0);
    if v >= 1e8 {
        format!("{:.1}亿", v / 1e8)
    } else if v >= 1e4 {
        format!("{:.1}万", v / 1e4)
    } else {
        format!("{}", v.round() as i64)
    }
}

fn format_count(n: f64) -> String {
    let v = n.max(0.0);
    if v >= 1e9 {
        format!("{:.1}B", v / 1e9)
    } else if v >= 1e6 {
        format!("{:.1}M", v / 1e6)
    } else if v >= 1e4 {
        format!("{:.1}K", v / 1e3)
    } else {
        format!("{}", v.round() as i64)
    }
}

fn normalize_model_base(id: &str) -> &str {
    if id.len() > 5 {
        let suffix = &id[id.len() - 5..];
        if suffix.starts_with('-') && suffix[1..].bytes().all(|b| b.is_ascii_digit()) {
            return &id[..id.len() - 5];
        }
    }
    id
}

fn is_vision_only(id: &str) -> bool {
    let lower = normalize_model_base(id).to_ascii_lowercase();
    lower.ends_with("-vl") || lower.contains("-vl-")
}

fn http_client(timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    crate::net::blocking_builder()
        .timeout(Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "无法初始化华为云码道查询客户端".to_string())
}

pub(crate) fn signed_call(
    session: &Session,
    method: &str,
    url: &str,
    body: Option<&Value>,
    extra_unsigned: &[(&str, &str)],
) -> Result<(u16, String), String> {
    let payload = match body {
        Some(v) => serde_json::to_vec(v).map_err(|_| "序列化请求体失败".to_string())?,
        None => Vec::new(),
    };
    let signed = sign_for_station(session, method, url, &payload, &[])?;
    let client = http_client(25)?;
    let req_method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| "无效 HTTP 方法")?;
    let mut req = client.request(req_method, url);
    for (k, v) in signed {
        req = req.header(&k, &v);
    }
    for (k, v) in extra_unsigned {
        req = req.header(*k, *v);
    }
    if !payload.is_empty() {
        req = req.body(payload);
    }
    let resp = req
        .send()
        .map_err(|_| "连接华为云码道接口失败，请检查网络或代理".to_string())?;
    let status = resp.status().as_u16();
    let text = resp.text().unwrap_or_default();
    Ok((status, text))
}

fn is_stale_body(status: u16, text: &str) -> bool {
    if status == 401 {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    lower.contains("apig.0301")
        || lower.contains("apig.0307")
        || lower.contains("apig.0602")
        || lower.contains("security token has expired")
        || lower.contains("verify ak sk signature fail")
}

/// 领取今日免费模型权益（`POST opengw /api/v1/benefit/claim`），按账号每天北京日缓存一次。
pub(crate) fn ensure_benefit_claimed(session: &Session) -> bool {
    let Some(opengw) = station_for(&session.edition).opengw else {
        return false;
    };
    let now = Utc::now().timestamp_millis();
    let day = beijing_day(now);
    let key = session.account_id.clone();
    if let Ok(guard) = BENEFIT_CLAIM_CACHE.lock() {
        if let Some((cached_day, ok, at)) = guard.get(&key) {
            if cached_day == &day && (*ok || now - *at < 3_600_000) {
                return *ok;
            }
        }
    }
    let url = format!("{opengw}/api/v1/benefit/claim");
    let trace = random_hex(16).unwrap_or_else(|_| "0000000000000000".into());
    let ok = match signed_call(session, "POST", &url, Some(&json!({})), &[("x-snap-traceid", &trace)]) {
        Ok((status, text)) => {
            let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let code = parsed
                .get("error_code")
                .and_then(Value::as_str)
                .unwrap_or("");
            code == "0000" || ((200..300).contains(&status) && code.is_empty())
        }
        Err(_) => return false,
    };
    if let Ok(mut guard) = BENEFIT_CLAIM_CACHE.lock() {
        if guard.len() > 64 {
            guard.clear();
        }
        guard.insert(key, (day, ok, now));
    }
    ok
}

fn fetch_agent_model_ids(session: &Session) -> Vec<String> {
    let station = station_for(&session.edition);
    let list_url = format!("{}/v1/agent-center/agents/useragents?offset=0&limit=100", station.snap);
    let headers = [
        ("Content-Type", "application/json"),
        ("Agent-Type", "AgentCenter"),
        ("X-Language", "zh-cn"),
    ];
    let mut candidates: Vec<String> = Vec::new();
    if let Ok((200..=299, text)) = signed_call(session, "GET", &list_url, None, &headers) {
        if let Ok(root) = serde_json::from_str::<Value>(&text) {
            let agents = root
                .get("agents")
                .or_else(|| root.pointer("/data/agents"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut ranked: Vec<(usize, String)> = agents
                .into_iter()
                .filter_map(|a| {
                    let aid = a.get("agent_id").and_then(Value::as_str)?.trim().to_string();
                    if aid.is_empty() {
                        return None;
                    }
                    let orig = a.get("original_id").and_then(Value::as_str).unwrap_or(&aid);
                    let rank = match orig {
                        "build" => 0,
                        "CodeAgent" => 1,
                        _ => 2,
                    };
                    Some((rank, aid))
                })
                .collect();
            ranked.sort_by_key(|(r, _)| *r);
            for (_, id) in ranked {
                if !candidates.contains(&id) {
                    candidates.push(id);
                }
            }
        }
    }
    if !candidates.iter().any(|id| id == MAIN_AGENT_FALLBACK_ID) {
        candidates.push(MAIN_AGENT_FALLBACK_ID.to_string());
    }
    for agent_id in candidates.into_iter().take(3) {
        let detail_url = format!("{}/v1/agent-center/agents/detail?agent_id={agent_id}", station.snap);
        if let Ok((200..=299, text)) = signed_call(session, "GET", &detail_url, None, &headers) {
            if let Ok(root) = serde_json::from_str::<Value>(&text) {
                let models = root
                    .pointer("/gpts/models")
                    .or_else(|| root.pointer("/data/gpts/models"))
                    .and_then(Value::as_array);
                if let Some(list) = models {
                    let out: Vec<String> = list
                        .iter()
                        .filter_map(|m| {
                            let mt = m.get("model_type").and_then(Value::as_str).unwrap_or("");
                            if mt == "third" || mt == "custom" || m.get("is_custom_model").and_then(Value::as_bool) == Some(true) {
                                return None;
                            }
                            if m.get("display_enabled").and_then(Value::as_bool) == Some(false)
                                || m.pointer("/model_parameters/display_enabled").and_then(Value::as_bool) == Some(false)
                            {
                                return None;
                            }
                            let id = m
                                .pointer("/model_parameters/model_id")
                                .or_else(|| m.get("model_id"))
                                .and_then(Value::as_str)?
                                .trim();
                            if id.is_empty() || is_vision_only(id) {
                                return None;
                            }
                            Some(id.to_string())
                        })
                        .collect();
                    if !out.is_empty() {
                        return out;
                    }
                }
            }
        }
    }
    Vec::new()
}

/// 拉取账号的实时模型列表，同时返回属于每日免费池（需携带 `maas_type: benefit`）的模型 ID 集合。
pub(crate) fn fetch_models_for_session(session: &Session) -> Result<(Vec<String>, Vec<String>), String> {
    let station = station_for(&session.edition);
    let mut models: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut benefit_ids: Vec<String> = Vec::new();

    if let Some(opengw) = station.opengw {
        let gw_url = format!("{opengw}/api/v1/gateway/config");
        if let Ok((200..=299, text)) = signed_call(session, "GET", &gw_url, None, &[]) {
            if let Ok(root) = serde_json::from_str::<Value>(&text) {
                let no_channel = root.get("error_code").and_then(Value::as_str) == Some("4000");
                let list = if no_channel {
                    None
                } else {
                    root.pointer("/result/models").and_then(Value::as_array)
                };
                if let Some(items) = list.filter(|l| !l.is_empty()) {
                    if ensure_benefit_claimed(session) {
                        for item in items {
                            if let Some(id) = item.get("model_id").and_then(Value::as_str).map(str::trim) {
                                if !id.is_empty() && !is_vision_only(id) && seen.insert(id.to_string()) {
                                    benefit_ids.push(id.to_string());
                                    models.push(id.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let builtin_url = format!("{}/v1/model/builtin", station.snap);
    let snap_headers = [
        ("Content-Type", "application/json"),
        ("Agent-Type", "PromptCenter"),
        ("X-Language", "zh-cn"),
    ];
    if let Ok((200..=299, text)) = signed_call(session, "GET", &builtin_url, None, &snap_headers) {
        if let Ok(root) = serde_json::from_str::<Value>(&text) {
            if let Some(list) = root.get("builtinModels").and_then(Value::as_array) {
                for item in list {
                    if let Some(id) = item.get("model_id").and_then(Value::as_str).map(str::trim) {
                        if !id.is_empty() && !is_vision_only(id) && seen.insert(id.to_string()) {
                            models.push(id.to_string());
                        }
                    }
                }
            }
        }
    }

    for id in fetch_agent_model_ids(session) {
        if seen.insert(id.clone()) {
            models.push(id);
        }
    }

    if models.is_empty() {
        models = builtin_model_ids();
    }
    Ok((models, benefit_ids))
}

fn fetch_basic_reset_ms(session: &Session, now_ms: i64) -> Option<i64> {
    let station = station_for(&session.edition);
    let url = format!("{}/snap-manager/v1/package/credit/page", station.snap);
    let body = json!({
        "pageNum": 1,
        "pageSize": 100,
        "sortField": "created_time",
        "sortOrder": "desc",
        "packageTypes": ["basic"]
    });
    let headers = [("Agent-Type", "PromptCenter"), ("X-Language", "zh-cn")];
    let (status, text) = signed_call(session, "POST", &url, Some(&body), &headers).ok()?;
    if !(200..300).contains(&status) {
        return None;
    }
    let root: Value = serde_json::from_str(&text).ok()?;
    let list = root.pointer("/data/list").and_then(Value::as_array)?;
    list.iter()
        .filter(|p| p.get("packageType").and_then(Value::as_str) == Some("basic"))
        .filter_map(|p| vendor_date_ms(p.get("expiredTime")))
        .filter(|&ms| ms > now_ms)
        .min()
}

pub(crate) fn parse_statistics(
    raw: &Value,
    benefit_raw: Option<&Value>,
    basic_reset_ms: Option<i64>,
    edition: &str,
    account_label: Option<String>,
    now_ms: i64,
) -> QuotaState {
    let data = if let Some(code) = raw.get("code").and_then(Value::as_i64) {
        if code != 0 {
            let msg = raw
                .get("message")
                .or_else(|| raw.get("msg"))
                .and_then(Value::as_str)
                .unwrap_or("华为云码道额度接口返回错误");
            return QuotaState::Failed { reason: format!("{msg}（code={code}）") };
        }
        raw.get("data").unwrap_or(raw)
    } else {
        raw
    };

    let pkg = data.get("package").unwrap_or(&Value::Null);
    let is_cn = edition != "global";
    let plan = if is_cn {
        pkg.get("package_name_cn")
            .or_else(|| pkg.get("package_name_en"))
            .or_else(|| pkg.get("spec_code"))
    } else {
        pkg.get("package_name_en")
            .or_else(|| pkg.get("package_name_cn"))
            .or_else(|| pkg.get("spec_code"))
    }
    .and_then(Value::as_str)
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(str::to_string);

    let reset_ms = basic_reset_ms.or_else(|| vendor_date_ms(data.get("end_date")));
    let resets_at = reset_ms.and_then(ms_to_iso);
    let metrics = data
        .get("metrics")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut windows: Vec<QuotaWindow> = Vec::new();
    let specs: &[(&str, &str, &str, bool)] = &[
        ("usageTotalPackageCredit", "credits", "总积分", true),
        ("usageBasicPackageCredit", "basic_credits", "基础积分包", true),
        ("usageOnDemandPackageCredit", "ondemand_credits", "按需积分包", false),
        ("usageBonusPackageCredit", "bonus_credits", "赠送积分包", false),
    ];
    for (metric_name, key, label, has_monthly_reset) in specs {
        let Some(rec) = metrics
            .iter()
            .find(|m| m.get("name").and_then(Value::as_str) == Some(*metric_name))
        else {
            continue;
        };
        let limit = num_f64(rec.get("package_credit_amount"));
        let remain = num_f64(rec.get("package_credit_remain"));
        if limit <= 0.0 && remain <= 0.0 {
            continue;
        }
        let used = (limit - remain).max(0.0);
        let pct = if limit > 0.0 {
            (used / limit * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let expiring = num_f64(rec.get("package_credit_expiring_amount"));
        let amount_text = if expiring > 0.0 {
            format!(
                "{} / {} · {} 即将过期",
                format_credit(used),
                format_credit(limit),
                format_credit(expiring)
            )
        } else {
            format!("{} / {}", format_credit(used), format_credit(limit))
        };
        windows.push(QuotaWindow {
            key: (*key).into(),
            window_name: (*label).into(),
            used_percent: Some(pct),
            amount_text: Some(amount_text),
            remaining_text: Some(format!("剩余 {} 积分", format_credit(remain))),
            resets_at: if *has_monthly_reset { resets_at.clone() } else { None },
        });
    }

    if pkg.get("is_token_package").and_then(Value::as_bool) == Some(true) {
        let fmt = if is_cn { format_credit } else { format_count };
        for rec in &metrics {
            let limit = num_f64(rec.get("package_token_amount"));
            if limit <= 0.0 {
                continue;
            }
            let used = num_f64(rec.get("usage_token_num")).max(0.0);
            let remain = (limit - used).max(0.0);
            let pct = (used / limit * 100.0).clamp(0.0, 100.0);
            windows.push(QuotaWindow {
                key: "tokens".into(),
                window_name: "Token 套餐额度".into(),
                used_percent: Some(pct),
                amount_text: Some(format!("{} / {}", fmt(used), fmt(limit))),
                remaining_text: Some(format!("剩余 {}", fmt(remain))),
                resets_at: resets_at.clone(),
            });
        }
    }

    if let Some(b_raw) = benefit_raw {
        let rec = b_raw
            .get("result")
            .or_else(|| b_raw.get("data"))
            .unwrap_or(b_raw);
        let limit = num_f64(rec.get("daily_token_limit"));
        if limit > 0.0 {
            let used = num_f64(rec.get("daily_tokens_used")).clamp(0.0, limit);
            let remain = (limit - used).max(0.0);
            let pct = (used / limit * 100.0).clamp(0.0, 100.0);
            windows.push(QuotaWindow {
                key: "1d".into(),
                window_name: "每日免费额度".into(),
                used_percent: Some(pct),
                amount_text: Some(format!("{} / {}", format_credit(used), format_credit(limit))),
                remaining_text: Some(format!("剩余 {}", format_credit(remain))),
                resets_at: ms_to_iso(next_beijing_midnight_ms(now_ms)),
            });
        }
    }

    QuotaState::Ok {
        windows,
        plan,
        account: Some(AccountMetadata {
            email: account_label,
            expires_at: resets_at.clone(),
            subscription_status: if resets_at.is_some() { "active" } else { "unknown" },
            subscription_source: if resets_at.is_some() { "official" } else { "unavailable" },
            ..Default::default()
        }),
    }
}

fn query_once(session: &Session) -> Result<QuotaState, (bool, QuotaState)> {
    let station = station_for(&session.edition);
    let url = format!("{}/snap-manager/v1/statistics/plugin", station.snap);
    let headers = [("Agent-Type", "PromptCenter"), ("X-Language", "zh-cn")];
    let (status, text) = signed_call(session, "GET", &url, None, &headers)
        .map_err(|reason| (false, QuotaState::Failed { reason }))?;
    if is_stale_body(status, &text) || status == 403 {
        return Err((
            true,
            QuotaState::Unauthorized { reason: "华为云码道登录已过期，请重新授权".into() },
        ));
    }
    if status == 429 {
        return Err((
            false,
            QuotaState::RateLimited { reason: "华为云码道额度查询触发限流，请稍后重试".into() },
        ));
    }
    if !(200..300).contains(&status) {
        return Err((
            false,
            QuotaState::Failed { reason: format!("华为云码道额度查询失败（HTTP {status}）") },
        ));
    }
    let raw: Value = serde_json::from_str(&text)
        .map_err(|_| (false, QuotaState::Failed { reason: "华为云码道额度响应格式无效".into() }))?;
    let now_ms = Utc::now().timestamp_millis();
    let basic_reset = fetch_basic_reset_ms(session, now_ms);
    let benefit_raw = station.opengw.and_then(|opengw| {
        let b_url = format!("{opengw}/api/v1/user/tokens/balance");
        let (bs, btext) = signed_call(session, "GET", &b_url, None, &[]).ok()?;
        (200..300).contains(&bs).then(|| serde_json::from_str::<Value>(&btext).ok()).flatten()
    });
    Ok(parse_statistics(
        &raw,
        benefit_raw.as_ref(),
        basic_reset,
        &session.edition,
        session.account.clone(),
        now_ms,
    ))
}

pub(crate) fn authorized_quota_with_refresh(
    _edition: &str,
    session: &Session,
) -> (QuotaState, Option<Session>) {
    let now_ms = Utc::now().timestamp_millis();
    let mut active = session.clone();
    let mut rotated: Option<Session> = None;

    if active.expires_at_ms > 0 && now_ms >= active.expires_at_ms - EARLY_REFRESH_MS {
        if let Ok(next) = codearts::refresh_session(&active) {
            active = next.clone();
            rotated = Some(next);
        }
    }

    match query_once(&active) {
        Ok(state) => (state, rotated),
        Err((true, _fallback)) => match codearts::refresh_session(&active) {
            Ok(next) => match query_once(&next) {
                Ok(state) => (state, Some(next)),
                Err((_, st)) => (st, Some(next)),
            },
            Err(RefreshErr::Permanent(reason)) => (QuotaState::Unauthorized { reason }, rotated),
            Err(RefreshErr::Transient(reason)) => (
                QuotaState::Failed {
                    reason: format!("临时凭据续期暂未成功：{reason}"),
                },
                rotated,
            ),
        },
        Err((false, state)) => (state, rotated),
    }
}

pub(crate) fn authorized_quota(edition: &str, session: &Session) -> QuotaState {
    authorized_quota_with_refresh(edition, session).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_credit_buckets_and_benefit_pool() {
        let stats = json!({
            "code": 0,
            "data": {
                "end_date": "2026-12-31 00:00:00",
                "package": { "package_name_cn": "个人专业版" },
                "metrics": [
                    { "name": "usageTotalPackageCredit", "package_credit_amount": 30000, "package_credit_remain": 18000, "package_credit_expiring_amount": 500 },
                    { "name": "usageBasicPackageCredit", "package_credit_amount": 20000, "package_credit_remain": 10000 },
                    { "name": "usageBonusPackageCredit", "package_credit_amount": 10000, "package_credit_remain": 8000 }
                ]
            }
        });
        let benefit = json!({
            "result": { "daily_token_limit": 1000000, "daily_tokens_used": 250000 }
        });
        let st = parse_statistics(&stats, Some(&benefit), None, "cn", Some("138****8000".into()), 1_796_460_000_000);
        let QuotaState::Ok { windows, plan, account } = st else { panic!("expected ok") };
        assert_eq!(plan.as_deref(), Some("个人专业版"));
        assert_eq!(account.unwrap().email.as_deref(), Some("138****8000"));
        assert_eq!(windows.len(), 4);
        assert_eq!(windows[0].key, "credits");
        assert!((windows[0].used_percent.unwrap() - 40.0).abs() < 0.01);
        assert!(windows[0].amount_text.as_deref().unwrap().contains("即将过期"));
        assert_eq!(windows[3].key, "1d");
        assert!((windows[3].used_percent.unwrap() - 25.0).abs() < 0.01);
    }

    #[test]
    fn parse_international_token_package() {
        let stats = json!({
            "code": 0,
            "data": {
                "end_date": "2026-12-31T00:00:00Z",
                "package": { "package_name_en": "Free Trial", "is_token_package": true },
                "metrics": [
                    { "name": "usageTokenChatMessages", "package_token_amount": 5000000, "usage_token_num": 1000000 }
                ]
            }
        });
        let st = parse_statistics(&stats, None, None, "global", None, 1_796_460_000_000);
        let QuotaState::Ok { windows, plan, .. } = st else { panic!("expected ok") };
        assert_eq!(plan.as_deref(), Some("Free Trial"));
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].key, "tokens");
        assert_eq!(windows[0].amount_text.as_deref(), Some("1.0M / 5.0M"));
    }
}
