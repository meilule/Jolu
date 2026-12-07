//! 小米 MiMo 订阅账号额度与开放平台 Token Plan 联动查询。
//!
//! 协议参考 MIT 开源插件 `magpie-community/plugins`（`packages/mimo/index.mjs`）：
//! - `/user/xiaomi/subscription/self`：App 会员套餐档位（Starter / Plus / Pro / Ultra / Free）与到期时间；
//! - `/user/usage`：周额度剩余百分比与重置日（北京时间 +08:00）；
//! - `platform.xiaomimimo.com/api/v1/tokenPlan/{detail,usage,apiKey,apiKey/raw}`：同一小米账号下若开通了
//!   Token Plan，自动补充套餐积分窗口并在 App 返回 `membership_required` 时取出 `tp-` 密钥回退推理。

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;
use url::Url;

use crate::auth::browser::mimo::{
    self, cookie_header, is_account_url, seed_xiaomi_jar, CookieJar, Session, SignOnErr,
    ACCOUNT_ORIGIN, APP_VERSION, PLATFORM_ORIGIN, USER_AGENT,
};
use crate::quota::{AccountMetadata, QuotaState, QuotaWindow};

fn tier_name(tier: i64) -> Option<&'static str> {
    match tier {
        1 => Some("Starter"),
        2 => Some("Plus"),
        3 => Some("Pro"),
        4 => Some("Ultra"),
        _ => None,
    }
}

/// 解析 MiMo 服务器时间：无时区时间戳按东八区（北京/新加坡）解释，转为 RFC3339 UTC。
pub(crate) fn parse_mimo_server_time(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc).to_rfc3339());
    }
    let tz8 = FixedOffset::east_opt(8 * 3600)?;
    for fmt in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S%.f"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(s, fmt) {
            if let Some(local) = tz8.from_local_datetime(&naive).single() {
                return Some(local.with_timezone(&Utc).to_rfc3339());
            }
        }
    }
    if let Ok(date) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        let naive = date.and_hms_opt(0, 0, 0)?;
        if let Some(local) = tz8.from_local_datetime(&naive).single() {
            return Some(local.with_timezone(&Utc).to_rfc3339());
        }
    }
    None
}

fn format_short_credits(n: f64) -> String {
    for (div, unit) in [(1e9, "B"), (1e6, "M"), (1e3, "K")] {
        if n >= div {
            let num = format!("{:.2}", n / div);
            return format!("{}{unit}", num.trim_end_matches('0').trim_end_matches('.'));
        }
    }
    format!("{n:.0}")
}

fn fetch_mimo_page(
    client: &reqwest::blocking::Client,
    session: &Session,
    path: &str,
) -> Result<Value, QuotaState> {
    let mut current = Url::parse(&format!("{}{path}", session.base.trim_end_matches('/')))
        .map_err(|_| QuotaState::Failed { reason: "小米 MiMo 接口地址无效".into() })?;
    let home = current.host_str().unwrap_or_default().to_ascii_lowercase();
    let cookie = cookie_header(&session.cookies);

    let (status, text) = (|| -> Result<(reqwest::StatusCode, String), QuotaState> {
        for hop in 0..=10 {
            if hop == 10 {
                return Err(QuotaState::Failed { reason: "小米 MiMo 重定向次数过多".into() });
            }
            let mut req = client
                .get(current.clone())
                .header("User-Agent", USER_AGENT)
                .header("X-Client-Version", APP_VERSION);
            if current.host_str().is_some_and(|h| h.eq_ignore_ascii_case(&home)) {
                req = req.header("Cookie", &cookie);
            }
            let resp = req.send().map_err(|e| {
                if e.is_timeout() {
                    QuotaState::Failed { reason: "小米 MiMo 查询超时（15 秒）".into() }
                } else {
                    QuotaState::Failed { reason: "连接小米 MiMo 失败，请检查网络或代理".into() }
                }
            })?;
            let status = resp.status();
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            if status.is_redirection() {
                if let Some(location) = loc {
                    let next = current
                        .join(&location)
                        .map_err(|_| QuotaState::Failed { reason: "小米 MiMo 重定向地址无效".into() })?;
                    // 对齐 mimo 0.1.13 (#2071)：只有明确重定向回小米登录页才判定会话过期
                    if is_account_url(&next) {
                        return Err(QuotaState::Unauthorized {
                            reason: "小米 MiMo 会话已失效，正在尝试续期或请重新授权".into(),
                        });
                    }
                    current = next;
                    continue;
                }
            }
            let text = resp
                .text()
                .map_err(|_| QuotaState::Failed { reason: "读取小米 MiMo 响应失败，请稍后重试".into() })?;
            return Ok((status, text));
        }
        Err(QuotaState::Failed { reason: "小米 MiMo 重定向次数过多".into() })
    })()?;

    if status.as_u16() == 401 {
        return Err(QuotaState::Unauthorized {
            reason: "小米 MiMo 会话已失效，正在尝试续期或请重新授权".into(),
        });
    }
    if !status.is_success() {
        return Err(QuotaState::Failed { reason: format!("小米 MiMo 返回 HTTP {}", status.as_u16()) });
    }
    // 对齐 mimo 0.1.13 (#2071)：截断或非 JSON 对象响应属于临时异常，保留登录态不误踢出
    let env: Value = serde_json::from_str(&text)
        .ok()
        .filter(|v: &Value| v.is_object())
        .ok_or_else(|| QuotaState::Failed { reason: "小米 MiMo 响应不是有效 JSON，请稍后重试".into() })?;
    let code = env.get("code").and_then(Value::as_i64).unwrap_or(0);
    if code == 401 {
        return Err(QuotaState::Unauthorized {
            reason: "小米 MiMo 会话已失效，正在尝试续期或请重新授权".into(),
        });
    }
    if code != 0 {
        return Err(QuotaState::Failed { reason: format!("小米 MiMo 接口返回业务码 {code}") });
    }
    Ok(env.get("data").cloned().unwrap_or(Value::Null))
}

fn platform_page(
    session: &Session,
    path: &str,
    existing_cookies: Option<&HashMap<String, String>>,
) -> Option<(HashMap<String, String>, Value)> {
    let client = crate::net::blocking_builder()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    let target = format!("{PLATFORM_ORIGIN}/api/v1{path}");
    if let Some(cookies) = existing_cookies {
        if let Ok(resp) = client.get(&target).header("Cookie", cookie_header(cookies)).send() {
            if resp.status().is_success() {
                if let Ok(v) = resp.json::<Value>() {
                    if v.get("code").and_then(Value::as_i64) == Some(0) {
                        return Some((cookies.clone(), v.get("data").cloned().unwrap_or(Value::Null)));
                    }
                }
            }
        }
    }
    let first = client.get(&target).send().ok()?;
    if first.status().as_u16() != 401 {
        return None;
    }
    let login_url = first
        .json::<Value>()
        .ok()?
        .get("loginUrl")
        .and_then(Value::as_str)?
        .to_string();
    if !login_url.starts_with(&format!("{ACCOUNT_ORIGIN}/")) {
        return None;
    }
    let platform_url = Url::parse(&format!("{PLATFORM_ORIGIN}/")).ok()?;
    let mut jar = CookieJar::default();
    seed_xiaomi_jar(&mut jar, &session.user_id, &session.pass_token, &session.c_user_id, &session.device_id);
    let mut current = Url::parse(&login_url).ok()?;
    for _ in 0..10 {
        let mut req = client.get(current.clone());
        let ck = jar.header_for(&current);
        if !ck.is_empty() {
            req = req.header("Cookie", ck);
        }
        let resp = req.send().ok()?;
        jar.take(resp.headers(), &current);
        if resp.status().is_redirection() {
            let loc = resp.headers().get(reqwest::header::LOCATION)?.to_str().ok()?;
            let mut next = current.join(loc).ok()?;
            if next.scheme() == "http" && next.host_str() == platform_url.host_str() {
                let _ = next.set_scheme("https");
            }
            current = next;
            continue;
        }
        if !resp.status().is_success() {
            return None;
        }
        let v: Value = resp.json().ok()?;
        if v.get("code").and_then(Value::as_i64) != Some(0) {
            return None;
        }
        return Some((jar.cookies_for(&platform_url), v.get("data").cloned().unwrap_or(Value::Null)));
    }
    None
}

/// 当 MiMo App 返回 `membership_required` 时，读取同一小米账号在开放平台的 Token Plan `tp-` Key 与地址。
pub(crate) fn fetch_token_plan_key(session: &Session) -> Option<(String, String)> {
    let (c1, detail) = platform_page(session, "/tokenPlan/detail", None)?;
    if detail.get("expired").and_then(Value::as_bool) != Some(false) {
        return None;
    }
    let (c2, api_key_info) = platform_page(session, "/tokenPlan/apiKey", Some(&c1))?;
    let base = api_key_info
        .get("openaiBaseUrl")
        .and_then(Value::as_str)
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| s.starts_with("https://") && s.contains(".xiaomimimo.com/"))?;
    let (_, raw_val) = platform_page(session, "/tokenPlan/apiKey/raw", Some(&c2))?;
    let key = raw_val.as_str()?.trim().to_string();
    key.starts_with("tp-").then_some((key, base))
}

pub(crate) fn parse_mimo_usage_window(usage_data: &Value) -> Option<QuotaWindow> {
    let remaining_pct = usage_data.get("percent").and_then(Value::as_f64).filter(|v| v.is_finite())?;
    let reset_raw = usage_data.get("resetDate").and_then(Value::as_str)?;
    Some(QuotaWindow {
        key: "7d".into(),
        window_name: "周额度".into(),
        used_percent: Some((100.0 - remaining_pct).clamp(0.0, 100.0)),
        amount_text: None,
        remaining_text: None,
        resets_at: parse_mimo_server_time(reset_raw),
    })
}

pub(crate) fn parse_mimo_subscription(self_data: &Value) -> (Option<String>, Option<String>) {
    let Some(cur) = self_data.get("current").filter(|v| v.is_object()) else {
        return (None, None);
    };
    let plan = cur
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| cur.get("planTier").and_then(Value::as_i64).and_then(tier_name).map(str::to_string))
        .or_else(|| {
            cur.get("planCode")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .or_else(|| Some("MiMo".to_string()));
    let ends_at = cur.get("endTime").and_then(Value::as_str).and_then(parse_mimo_server_time);
    (plan, ends_at)
}

fn fetch_token_plan_window(session: &Session) -> Option<(String, Option<String>, Option<QuotaWindow>)> {
    let (cookies, detail) = platform_page(session, "/tokenPlan/detail", None)?;
    let name = detail.get("planName").and_then(Value::as_str)?.trim();
    if name.is_empty() || detail.get("expired").and_then(Value::as_bool) != Some(false) {
        return None;
    }
    let until = detail
        .get("currentPeriodEnd")
        .and_then(Value::as_str)
        .and_then(|s| chrono::NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M:%S").ok())
        .map(|naive| naive.and_utc().to_rfc3339());
    let mut window = None;
    if let Some((_, usage)) = platform_page(session, "/tokenPlan/usage", Some(&cookies)) {
        let mut items = Vec::new();
        if let Some(arr) = usage.pointer("/monthUsage/items").and_then(Value::as_array) {
            items.extend(arr.iter());
        }
        if let Some(arr) = usage.pointer("/usage/items").and_then(Value::as_array) {
            items.extend(arr.iter());
        }
        let target = items
            .iter()
            .find(|x| x.get("name").and_then(Value::as_str) == Some("month_total_token"))
            .or_else(|| items.iter().find(|x| x.get("name").and_then(Value::as_str) == Some("plan_total_token")));
        if let Some(it) = target {
            if let (Some(used), Some(limit)) = (
                it.get("used").and_then(Value::as_f64),
                it.get("limit").and_then(Value::as_f64).filter(|l| *l > 0.0),
            ) {
                window = Some(QuotaWindow {
                    key: "credits".into(),
                    window_name: "Token Plan 额度".into(),
                    used_percent: Some((used / limit * 100.0).clamp(0.0, 100.0)),
                    amount_text: Some(format!(
                        "{} / {} credits",
                        format_short_credits(used),
                        format_short_credits(limit)
                    )),
                    remaining_text: None,
                    resets_at: until.clone(),
                });
            }
        }
    }
    Some((format!("Token Plan {name}"), until, window))
}

/// 查询小米 MiMo 订阅账号额度（若会话临期或 401，自动用 passToken 续期并返回新会话供调用方落库）。
pub(crate) fn authorized_quota_with_refresh(session: &Session) -> (QuotaState, Option<Session>) {
    let client = match crate::net::blocking_builder()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(c) => c,
        Err(e) => return (QuotaState::Failed { reason: e.to_string() }, None),
    };
    let map_refresh_err = |err: SignOnErr| match err {
        SignOnErr::Lapsed(reason) => QuotaState::Unauthorized { reason },
        SignOnErr::Other(reason) => QuotaState::Failed { reason },
    };
    let mut current = session.clone();
    let mut renewed: Option<Session> = None;
    let now_ms = Utc::now().timestamp_millis();
    if current.cookies.is_empty() || now_ms >= current.expires_at_ms - 600_000 {
        match mimo::refresh_session_typed(&current) {
            Ok(next) => {
                current = next.clone();
                renewed = Some(next);
            }
            Err(err) if current.cookies.is_empty() => {
                return (map_refresh_err(err), None);
            }
            Err(_) => {}
        }
    }
    let self_data = match fetch_mimo_page(&client, &current, "/user/xiaomi/subscription/self") {
        Ok(v) => v,
        Err(QuotaState::Unauthorized { .. }) => match mimo::refresh_session_typed(&current) {
            Ok(next) => {
                current = next.clone();
                renewed = Some(next);
                match fetch_mimo_page(&client, &current, "/user/xiaomi/subscription/self") {
                    Ok(v) => v,
                    Err(state) => return (state, renewed),
                }
            }
            Err(err) => return (map_refresh_err(err), None),
        },
        Err(state) => return (state, renewed),
    };

    let (app_plan, app_until) = parse_mimo_subscription(&self_data);
    let tp = fetch_token_plan_window(&current);
    let mut windows = Vec::new();
    if let Ok(usage_data) = fetch_mimo_page(&client, &current, "/user/usage") {
        if let Some(w) = parse_mimo_usage_window(&usage_data) {
            windows.push(w);
        }
    }
    let (plan, until) = if let Some(p) = app_plan {
        if let Some((_, _, Some(tp_win))) = tp {
            windows.push(tp_win);
        }
        (Some(p), app_until)
    } else if let Some((tp_plan, tp_until, tp_win)) = tp {
        if let Some(w) = tp_win {
            windows.push(w);
        }
        (Some(tp_plan), tp_until)
    } else {
        (Some("Free".into()), None)
    };
    let account = Some(AccountMetadata {
        subscription_status: if plan.as_deref() == Some("Free") { "free" } else { "active" },
        expires_at: until,
        subscription_source: "official_api",
        email: current.account.clone(),
        ..AccountMetadata::default()
    });
    (QuotaState::Ok { windows, plan, account }, renewed)
}

pub(crate) fn authorized_quota(session: &Session) -> QuotaState {
    authorized_quota_with_refresh(session).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mimo_server_time_interprets_naive_as_utc8() {
        assert_eq!(parse_mimo_server_time("2026-10-01").as_deref(), Some("2026-09-30T16:00:00+00:00"));
        assert_eq!(
            parse_mimo_server_time("2026-10-01T08:00:00").as_deref(),
            Some("2026-10-01T00:00:00+00:00")
        );
        assert_eq!(
            parse_mimo_server_time("2026-10-01T00:00:00Z").as_deref(),
            Some("2026-10-01T00:00:00+00:00")
        );
    }

    #[test]
    fn mimo_usage_and_subscription_parse_correctly() {
        let w = parse_mimo_usage_window(&json!({"percent": 65.0, "resetDate": "2026-10-08"})).unwrap();
        assert_eq!(w.key, "7d");
        assert_eq!(w.used_percent, Some(35.0));
        assert_eq!(w.resets_at.as_deref(), Some("2026-10-07T16:00:00+00:00"));
        assert!(parse_mimo_usage_window(&json!({"percent": 100})).is_none());

        let (plan, until) = parse_mimo_subscription(&json!({
            "current": {"planTier": 3, "endTime": "2026-11-01T00:00:00"}
        }));
        assert_eq!(plan.as_deref(), Some("Pro"));
        assert_eq!(until.as_deref(), Some("2026-10-31T16:00:00+00:00"));

        assert_eq!(format_short_credits(1_500_000.0), "1.5M");
        assert_eq!(format_short_credits(2_000.0), "2K");
        assert_eq!(format_short_credits(950.0), "950");
    }
}
