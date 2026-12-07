//! MiniMax Code 订阅账号额度与积分账本查询（国内版 & 国际版）。
//!
//! 协议参考 MIT 开源插件 `magpie-community/plugins`（`packages/minimax/index.mjs`）：
//! - `/matrix/api/v1/user/get_user_extra_info` & `/matrix/api/v1/commerce/get_membership_info`：
//!   读取个人工作区会员状态（M Plan / Token Plan 档位、到期时间、积分余额、op_group_id）；
//! - `/backend/account/token_plan/remains_percent`（回落 `/v1/api/openplatform/coding_plan/remains`）：
//!   读取 5h 与周套餐额度窗口；
//! - `/minimax-cloud/api/v1/credit/details`：分页读取有效积分批次，汇总为积分窗口。

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::auth::browser::minimax::{
    self, signed_account_call, site_for, AccountCallErr, Session, Site, EARLY_REFRESH_MS,
};
use crate::quota::{self, AccountMetadata, QuotaState, QuotaWindow, ResetCredits};

const CHECKIN_QUERY: &[(&str, &str)] = &[
    ("device_platform", "web"),
    ("is_desktop", "1"),
    ("desktop_version", "0.6.12"),
];

#[derive(Default)]
struct Membership {
    has_token_plan: Option<bool>,
    op_group_id: Option<String>,
    tier: Option<String>,
    expires_at: Option<i64>,
    balance: Option<String>,
    unknown: bool,
}

fn pick_str(root: &Value, key: &str) -> Option<String> {
    root.get(key)
        .or_else(|| root.get("data").and_then(|d| d.get(key)))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_f64(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.replace(',', "").trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|n| n.is_finite())
}

fn ms_to_iso(n: i64) -> Option<String> {
    if n <= 0 {
        return None;
    }
    let ms = if n < 1_000_000_000_000 { n * 1000 } else { n };
    DateTime::from_timestamp(ms / 1000, ((ms % 1000).max(0) * 1_000_000) as u32).map(|dt| dt.to_rfc3339())
}

fn membership_of(v: &Value) -> Membership {
    let data = v.get("data").filter(|d| d.is_object());
    let pick = |k: &str| v.get(k).or_else(|| data.and_then(|d| d.get(k)));
    let has_token_plan = pick("has_token_plan").and_then(Value::as_bool);
    let expires_at = parse_f64(pick("token_plan_expires_at")).filter(|n| *n > 0.0).map(|n| n as i64);
    let balance = v
        .pointer("/op_credit_summary/total_remaining_amount")
        .or_else(|| v.pointer("/data/op_credit_summary/total_remaining_amount"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            pick("opcredit_balance").and_then(|val| match val {
                Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
        });
    Membership {
        has_token_plan,
        op_group_id: pick_str(v, "op_group_id"),
        tier: pick_str(v, "token_plan_tier"),
        expires_at,
        balance,
        unknown: false,
    }
}

fn fetch_membership(site: &Site, access: &str, user_id: &str) -> Result<Membership, AccountCallErr> {
    let extra = signed_account_call(
        site,
        "/matrix/api/v1/user/get_user_extra_info",
        access,
        user_id,
        &[],
        Some(&serde_json::json!({})),
    );
    match extra {
        Ok(env) => {
            let list = env
                .get("workspaces")
                .or_else(|| env.pointer("/data/workspaces"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let ws = list
                .into_iter()
                .find(|w| parse_f64(w.get("workspace_type")).is_some_and(|n| (n - 0.0).abs() < 1e-6));
            let Some(ws) = ws else {
                return Ok(Membership::default());
            };
            let base_m = membership_of(&ws);
            let Some(ws_id) = ws.get("workspace_id").cloned() else {
                return Ok(base_m);
            };
            match signed_account_call(
                site,
                "/matrix/api/v1/commerce/get_membership_info",
                access,
                user_id,
                &[],
                Some(&serde_json::json!({ "workspace_id": ws_id })),
            ) {
                Ok(m_env) => {
                    let m = membership_of(&m_env);
                    Ok(Membership {
                        has_token_plan: match (base_m.has_token_plan, m.has_token_plan) {
                            (Some(true), _) | (_, Some(true)) => Some(true),
                            (Some(false), _) | (_, Some(false)) => Some(false),
                            _ => None,
                        },
                        op_group_id: base_m.op_group_id.or(m.op_group_id),
                        tier: m.tier.or(base_m.tier),
                        expires_at: m.expires_at.or(base_m.expires_at),
                        balance: m.balance.or(base_m.balance),
                        unknown: false,
                    })
                }
                Err(AccountCallErr::Unauthorized(msg)) => Err(AccountCallErr::Unauthorized(msg)),
                Err(_) => Ok(base_m),
            }
        }
        Err(AccountCallErr::Unauthorized(msg)) => Err(AccountCallErr::Unauthorized(msg)),
        Err(first_err) => {
            let first_404 = matches!(first_err, AccountCallErr::HttpStatus(404, _));
            match signed_account_call(
                site,
                "/matrix/api/v1/commerce/get_membership_info",
                access,
                user_id,
                &[],
                Some(&serde_json::json!({})),
            ) {
                Ok(m_env) => Ok(membership_of(&m_env)),
                Err(AccountCallErr::HttpStatus(404, _)) if first_404 => {
                    Ok(Membership { unknown: true, ..Default::default() })
                }
                Err(e) => Err(e),
            }
        }
    }
}

pub(crate) fn parse_mplan_windows(body: &Value) -> Vec<QuotaWindow> {
    let Some(items) = body.get("model_remains").and_then(Value::as_array) else {
        return Vec::new();
    };
    let Some(general) = items
        .iter()
        .find(|i| i.get("model_name").and_then(Value::as_str).is_some_and(|s| s.eq_ignore_ascii_case("general")))
    else {
        return Vec::new();
    };
    let mut windows = Vec::new();
    let parse_pct = |v: Option<&Value>| {
        v.and_then(|x| x.as_f64().or_else(|| x.as_str()?.trim().trim_end_matches('%').parse::<f64>().ok()))
            .filter(|n| n.is_finite())
    };
    let mut push_bucket = |key: &str, name: &str, status_k: &str, left_k: &str, used_k: &str, total_k: &str, end_k: &str| {
        let status = general.get(status_k).and_then(Value::as_i64).unwrap_or(0);
        if status == 3 {
            return;
        }
        let total = parse_pct(general.get(total_k)).filter(|t| *t > 0.0).unwrap_or(100.0);
        let used = if status == 2 {
            Some(100.0)
        } else if let Some(u) = parse_pct(general.get(used_k)) {
            Some((u / total * 100.0).clamp(0.0, 100.0))
        } else {
            parse_pct(general.get(left_k)).map(|left| (100.0 - left).clamp(0.0, 100.0))
        };
        let Some(used_pct) = used else { return };
        windows.push(QuotaWindow {
            key: key.into(),
            window_name: name.into(),
            used_percent: Some(used_pct),
            amount_text: if (total - 100.0).abs() > 1e-6 {
                Some(format!("{:.0} / {total:.0}%", used_pct * total / 100.0))
            } else {
                None
            },
            remaining_text: None,
            resets_at: general.get(end_k).and_then(Value::as_i64).and_then(ms_to_iso),
        });
    };
    push_bucket(
        "5h",
        "5 小时额度",
        "current_interval_status",
        "current_interval_remaining_percent",
        "current_interval_used_percent",
        "current_interval_total_percent",
        "end_time",
    );
    push_bucket(
        "7d",
        "周额度",
        "current_weekly_status",
        "current_weekly_remaining_percent",
        "current_weekly_used_percent",
        "current_weekly_total_percent",
        "weekly_end_time",
    );
    windows
}

fn fetch_mplan_windows(site: &Site, access: &str, group_id: &str) -> Vec<QuotaWindow> {
    let Ok(client) = quota::client() else { return Vec::new() };
    for path in [
        "/backend/account/token_plan/remains_percent",
        "/v1/api/openplatform/coding_plan/remains",
    ] {
        let mut req = client
            .get(format!("{}{path}", site.platform))
            .header("Accept", "application/json")
            .header("Authorization", format!("Bearer {access}"));
        if !group_id.is_empty() {
            req = req.header("X-Group-Id", group_id);
        }
        if let Ok(resp) = req.send() {
            if resp.status().is_success() {
                if let Ok(body) = resp.json::<Value>() {
                    if body.pointer("/base_resp/status_code").and_then(Value::as_i64).unwrap_or(0) == 0 {
                        let ws = parse_mplan_windows(&body);
                        if !ws.is_empty() {
                            return ws;
                        }
                    }
                }
            }
        }
    }
    Vec::new()
}

/// 解析有效未过期的 M Plan 重置卡数量（对齐 minimax 0.2.13）。
pub(crate) fn count_live_reset_cards(cards: &[Value], now_ms: i64) -> u64 {
    cards
        .iter()
        .filter(|c| {
            c.is_object()
                && c.get("source_type").is_some_and(|v| !v.is_null())
                && c.get("out_biz_no").is_some_and(|v| !v.is_null())
                && parse_f64(c.get("expire_time")).is_some_and(|t| (t as i64) > now_ms)
        })
        .count() as u64
}

fn fetch_reset_cards(site: &Site, access: &str, group_id: &str) -> Option<ResetCredits> {
    let client = quota::client().ok()?;
    let mut all = Vec::new();
    for page in 1..=5u32 {
        let mut req = client
            .get(format!("{}/backend/account/reset_card/list?page={page}&size=20", site.platform))
            .header("Accept", "application/json")
            .header("Authorization", format!("Bearer {access}"));
        if !group_id.is_empty() {
            req = req.header("X-Group-Id", group_id);
        }
        let resp = req.send().ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body: Value = resp.json().ok()?;
        if body.pointer("/base_resp/status_code").and_then(Value::as_i64) != Some(0) {
            return None;
        }
        let cards = body.get("cards").and_then(Value::as_array)?;
        all.extend(cards.iter().cloned());
        let total = body.get("total").and_then(Value::as_u64).unwrap_or(0) as usize;
        if cards.is_empty() || all.len() >= total {
            break;
        }
    }
    let count = count_live_reset_cards(&all, Utc::now().timestamp_millis());
    Some(ResetCredits {
        available_count: Some(count),
        applicable_available_count: Some(count),
    })
}

pub(crate) fn parse_credits_ledger(batches: &[Value], now_ms: i64) -> Option<QuotaWindow> {
    let mut total = 0.0;
    let mut left = 0.0;
    let mut soonest_exp: Option<i64> = None;
    for b in batches {
        let ct = b.get("credit_type").and_then(Value::as_i64);
        if !matches!(ct, Some(1 | 2)) {
            continue;
        }
        let granted = parse_f64(b.get("granted_amount"))?;
        let rest = parse_f64(b.get("remaining_amount"))?.max(0.0);
        let exp = parse_f64(b.get("expire_at_ms"))? as i64;
        if exp <= now_ms {
            continue;
        }
        total += granted;
        left += rest.min(granted);
        if rest > 0.0 && soonest_exp.is_none_or(|cur| exp < cur) {
            soonest_exp = Some(exp);
        }
    }
    if total <= 0.0 {
        return None;
    }
    let used = (total - left).max(0.0);
    Some(QuotaWindow {
        key: "credits".into(),
        window_name: "MiniMax 积分".into(),
        used_percent: Some((used / total * 100.0).clamp(0.0, 100.0)),
        amount_text: Some(format!("{used:.0} / {total:.0} credits")),
        remaining_text: Some(format!("剩 {left:.0} credits")),
        resets_at: soonest_exp.and_then(ms_to_iso),
    })
}

fn fetch_credits_window(site: &Site, access: &str, user_id: &str) -> Option<QuotaWindow> {
    let mut all = Vec::new();
    for page in 1..=10u32 {
        let page_str = page.to_string();
        let mut query: Vec<(&str, &str)> = CHECKIN_QUERY.to_vec();
        query.extend([
            ("page_number", page_str.as_str()),
            ("page_size", "20"),
            ("include_expired", "true"),
        ]);
        let env = signed_account_call(site, "/minimax-cloud/api/v1/credit/details", access, user_id, &query, None).ok()?;
        let root = if env.get("details").is_some() { &env } else { env.get("data")? };
        let details = root.get("details").and_then(Value::as_array)?;
        let total_count = root.get("total_count").and_then(Value::as_u64)? as usize;
        all.extend(details.iter().cloned());
        if all.len() >= total_count || details.is_empty() {
            return (all.len() >= total_count).then(|| parse_credits_ledger(&all, Utc::now().timestamp_millis())).flatten();
        }
    }
    None
}

/// 查询 MiniMax Code 订阅额度；若令牌临期或被拒自动刷新并返回新会话供落库。
pub(crate) fn authorized_quota_with_refresh(edition: &str, session: &Session) -> (QuotaState, Option<Session>) {
    let site = site_for(edition);
    let mut current = session.clone();
    let mut renewed: Option<Session> = None;
    let now_ms = Utc::now().timestamp_millis();
    if now_ms >= current.expires_at_ms - EARLY_REFRESH_MS && !current.refresh_token.is_empty() {
        match minimax::refresh_session(&current) {
            Ok(next) => {
                current = next.clone();
                renewed = Some(next);
            }
            Err(reason) if now_ms >= current.expires_at_ms => {
                return (QuotaState::Unauthorized { reason }, None);
            }
            Err(_) => {}
        }
    }

    let membership = match fetch_membership(site, &current.access_token, &current.user_id) {
        Ok(m) => m,
        Err(AccountCallErr::Unauthorized(_)) if !current.refresh_token.is_empty() => {
            match minimax::refresh_session(&current) {
                Ok(next) => {
                    current = next.clone();
                    renewed = Some(next);
                    match fetch_membership(site, &current.access_token, &current.user_id) {
                        Ok(m) => m,
                        Err(AccountCallErr::Unauthorized(reason)) => return (QuotaState::Unauthorized { reason }, renewed),
                        Err(AccountCallErr::Failed(reason) | AccountCallErr::HttpStatus(_, reason)) => {
                            return (QuotaState::Failed { reason }, renewed);
                        }
                    }
                }
                Err(reason) => return (QuotaState::Unauthorized { reason }, None),
            }
        }
        Err(AccountCallErr::Unauthorized(reason)) => return (QuotaState::Unauthorized { reason }, renewed),
        Err(AccountCallErr::Failed(reason) | AccountCallErr::HttpStatus(_, reason)) => {
            return (QuotaState::Failed { reason }, renewed);
        }
    };

    let mut windows = Vec::new();
    let mut reset_credits = None;
    if membership.has_token_plan == Some(true) {
        if let Some(group) = membership.op_group_id.as_deref() {
            windows.extend(fetch_mplan_windows(site, &current.access_token, group));
            reset_credits = fetch_reset_cards(site, &current.access_token, group);
        }
    }
    if let Some(cw) = fetch_credits_window(site, &current.access_token, &current.user_id) {
        windows.push(cw);
    } else if let Some(bal) = membership.balance.as_deref() {
        windows.push(QuotaWindow {
            key: "credits".into(),
            window_name: "MiniMax 积分".into(),
            used_percent: None,
            amount_text: None,
            remaining_text: Some(format!("剩 {bal} credits")),
            resets_at: None,
        });
    }

    let plan = if membership.has_token_plan == Some(true) {
        let label = match membership.tier.as_deref() {
            Some(t) if matches!(t.to_ascii_lowercase().as_str(), "plus" | "max" | "ultra") => format!("Token Plan {t}"),
            Some(t) => format!("M Plan {t}"),
            None => "M Plan".into(),
        };
        Some(label)
    } else if membership.unknown {
        None
    } else {
        Some("Free".into())
    };
    let account = Some(AccountMetadata {
        subscription_status: if membership.has_token_plan == Some(true) {
            "active"
        } else if membership.unknown {
            "unknown"
        } else {
            "free"
        },
        expires_at: if membership.has_token_plan == Some(true) {
            membership.expires_at.and_then(ms_to_iso)
        } else {
            None
        },
        subscription_source: "official_api",
        reset_credits,
        email: current.account.clone(),
        ..AccountMetadata::default()
    });
    (QuotaState::Ok { windows, plan, account }, renewed)
}

pub(crate) fn authorized_quota(edition: &str, session: &Session) -> QuotaState {
    authorized_quota_with_refresh(edition, session).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn live_reset_cards_count_ignores_expired_and_incomplete_entries() {
        let now = 1_750_000_000_000i64;
        let cards = vec![
            json!({"card_id": "1", "source_type": 1, "out_biz_no": "a", "expire_time": now + 60_000}),
            json!({"card_id": "2", "source_type": 2, "out_biz_no": "b", "expire_time": now - 1}),
            json!({"card_id": "3", "source_type": null, "out_biz_no": "c", "expire_time": now + 60_000}),
            json!({"card_id": "4", "source_type": 1, "out_biz_no": "d", "expire_time": now + 120_000}),
        ];
        assert_eq!(count_live_reset_cards(&cards, now), 2);
    }

    #[test]
    fn credits_ledger_aggregates_live_batches_and_ignores_expired() {
        let now = 1_750_000_000_000i64;
        let batches = vec![
            json!({"credit_type": 1, "granted_amount": "1,000", "remaining_amount": "400", "expire_at_ms": now + 86_400_000}),
            json!({"credit_type": 2, "granted_amount": "200", "remaining_amount": "200", "expire_at_ms": now + 3_600_000}),
            json!({"credit_type": 2, "granted_amount": "500", "remaining_amount": "500", "expire_at_ms": now - 1000}),
        ];
        let w = parse_credits_ledger(&batches, now).unwrap();
        assert_eq!(w.key, "credits");
        assert!((w.used_percent.unwrap() - 50.0).abs() < 1e-6);
        assert_eq!(w.amount_text.as_deref(), Some("600 / 1200 credits"));
        assert_eq!(w.remaining_text.as_deref(), Some("剩 600 credits"));
        assert!(w.resets_at.is_some());
    }

    #[test]
    fn mplan_windows_reads_percent_and_skips_unlimited() {
        let ws = parse_mplan_windows(&json!({
            "model_remains": [{
                "model_name": "general",
                "current_interval_status": 1,
                "current_interval_used_percent": "24%",
                "current_interval_total_percent": "150%",
                "end_time": 1_800_000_000_000i64,
                "current_weekly_status": 3
            }]
        }));
        assert_eq!(ws.len(), 1);
        assert_eq!(ws[0].key, "5h");
        assert!((ws[0].used_percent.unwrap() - 16.0).abs() < 1e-6);
        assert_eq!(ws[0].amount_text.as_deref(), Some("24 / 150%"));
    }
}
