//! Croli 积分额度与最近账单：解析 `account/balance` / `account/ledger` 响应并附带账单摘要。
//!
//! 从 `croli.rs` 拆出（单文件生产代码行数门禁），对外仍经 `croli` 模块转出，调用方路径不变。

use super::croli::{blocking_client, upstream_error, CREDITS_LEDGER_URL};
use crate::{
    croli_device,
    quota::{AccountMetadata, QuotaAmountRange, QuotaState, QuotaWindow, RecentActivity},
};
use serde_json::Value;

pub(crate) fn parse_credits_quota(body: &Value, account_email: Option<String>) -> QuotaState {
    let Some(balance) = body.get("balance").and_then(Value::as_f64).filter(|v| v.is_finite())
    else {
        return QuotaState::Failed {
            reason: "Croli 积分接口未返回有效 balance".into(),
        };
    };

    let mut windows = Vec::new();
    let mut ranges = Vec::new();
    let mut expires_at = None;

    if let Some(trial) = body.get("trial").and_then(Value::as_object) {
        if trial.get("active").and_then(Value::as_bool) == Some(true) {
            expires_at = trial
                .get("endsAt")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let limit = trial.get("dailyLimitCredits").and_then(Value::as_f64);
            let used = trial.get("usedCredits").and_then(Value::as_f64);
            let remaining = trial.get("remainingCredits").and_then(Value::as_f64);
            let resets_at = trial
                .get("nextResetAt")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if let (Some(limit), Some(used)) = (limit.filter(|l| *l > 0.0), used) {
                let pct = ((used / limit) * 100.0).clamp(0.0, 100.0);
                let rem = remaining.unwrap_or_else(|| (limit - used).max(0.0));
                windows.push(QuotaWindow {
                    key: "1d".into(),
                    window_name: "今日免费额度".into(),
                    used_percent: Some((pct * 100.0).round() / 100.0),
                    amount_text: Some(format!("{} / {} 积分", fmt_num(used), fmt_num(limit))),
                    remaining_text: Some(format!("剩余 {} 积分", fmt_num(rem))),
                    resets_at: resets_at.clone(),
                });
                ranges.push(QuotaAmountRange {
                    key: "1d".into(),
                    name: "今日免费额度".into(),
                    total: Some(limit),
                    remaining: Some(rem),
                    unit: "积分".into(),
                    used: Some(used),
                    calculated_remaining: None,
                    unlimited: false,
                    ends_kind: resets_at.as_ref().map(|_| crate::quota::RangeEnd::Cycle),
                    ends_at: resets_at,
                });
            }
        }
    }

    windows.push(QuotaWindow {
        key: "credits".into(),
        window_name: "积分余额".into(),
        used_percent: None,
        amount_text: Some(format!("{} 积分", fmt_num(balance))),
        remaining_text: Some(format!("{} 积分", fmt_num(balance))),
        resets_at: None,
    });
    ranges.push(QuotaAmountRange {
        key: "credits".into(),
        name: "积分余额".into(),
        total: None,
        remaining: Some(balance),
        unit: "积分".into(),
        used: None,
        calculated_remaining: None,
        unlimited: false,
        ends_at: None,
        ends_kind: None,
    });

    QuotaState::Ok {
        windows,
        plan: Some("Croli".into()),
        account: Some(AccountMetadata {
            subscription_status: "active",
            expires_at,
            subscription_source: "service",
            observed_at: Some(chrono::Utc::now().to_rfc3339()),
            reset_credits: None,
            email: account_email,
            amount_ranges: Some(ranges),
            recent_activity: None,
        }),
    }
}

/// Croli 账单 `reason` → 中文说明（与 Croli 客户端「积分」页的原因分类一致）。
fn ledger_reason_label(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "signup_bonus" => "注册奖励",
        "web_signup_bonus" => "网页注册奖励",
        "app_install_bonus" => "安装奖励",
        "client_login_bonus" => "客户端登录奖励",
        "invite_reward" => "邀请奖励",
        "invite_referee_bonus" => "受邀奖励",
        "daily_checkin" => "每日签到",
        "ops_task_reward" => "任务奖励",
        "ops_campaign_reward" => "活动奖励",
        "ops_streak_reward" => "连续签到奖励",
        _ => return None,
    })
}

/// 账单里的 `label` 是一串 JSON（`{"en":..., "zh-CN":...}`），取中文，缺失再取英文。
fn ledger_label_text(label: Option<&Value>) -> Option<String> {
    let raw = label?.as_str()?.trim();
    let text = match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(map)) => map
            .get("zh-CN")
            .or_else(|| map.get("en"))
            .and_then(Value::as_str)
            .map(str::to_string)?,
        _ => raw.to_string(),
    };
    let text: String = text.trim().chars().take(40).collect();
    (!text.is_empty()).then_some(text)
}

/// 账单接口响应 → 最近几条记录（最多 5 条，保持来源顺序）。缺金额、金额为 0 或缺时间的条目直接跳过，不猜。
pub(crate) fn parse_ledger(body: &Value) -> Vec<RecentActivity> {
    let Some(items) = body.get("items").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let amount = item
                .get("creditsDelta")
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite() && *n != 0.0)?;
            let at = item
                .get("createdAt")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())?;
            let label = item
                .get("reason")
                .and_then(Value::as_str)
                .and_then(ledger_reason_label)
                .map(str::to_string)
                .or_else(|| ledger_label_text(item.get("label")))
                .unwrap_or_else(|| if amount > 0.0 { "其他入账".into() } else { "其他消耗".into() });
            Some(RecentActivity { label, amount, unit: "积分".into(), at: at.to_string() })
        })
        .take(5)
        .collect()
}

/// 读取最近账单。账单只是附加信息：任何失败都返回空列表，不影响积分余额的显示。
fn fetch_ledger(jwt: &str, url: &str) -> Vec<RecentActivity> {
    let Ok(client) = blocking_client(10) else {
        return Vec::new();
    };
    let ua = croli_device::client_user_agent_blocking();
    let Ok(resp) = client
        .get(url)
        .header("user-agent", &ua)
        .header("accept", "application/json")
        .bearer_auth(jwt)
        .send()
    else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    resp.json::<Value>().map(|body| parse_ledger(&body)).unwrap_or_default()
}

/// 积分查询成功后再附上最近账单；其它状态原样返回。
pub(super) fn with_recent_activity(state: QuotaState, jwt: &str) -> QuotaState {
    match state {
        QuotaState::Ok { windows, plan, account: Some(mut account) } => {
            let activity = fetch_ledger(jwt, CREDITS_LEDGER_URL);
            account.recent_activity = (!activity.is_empty()).then_some(activity);
            QuotaState::Ok { windows, plan, account: Some(account) }
        }
        other => other,
    }
}

fn fmt_num(n: f64) -> String {
    if (n - n.round()).abs() < 1e-6 {
        format!("{}", n.round() as i64)
    } else {
        format!("{n:.2}")
    }
}

pub(super) fn credits_http_outcome(status: u16, body: &Value, account_email: Option<String>) -> QuotaState {
    match status {
        200..=299 => parse_credits_quota(body, account_email),
        401 => QuotaState::Unauthorized {
            reason: "Croli 账户会话已过期（保存的网关 Key 仍可继续调用模型）".into(),
        },
        403 => QuotaState::Forbidden {
            reason: upstream_error(body, 403),
        },
        429 => QuotaState::RateLimited {
            reason: "Croli 积分查询频率受限，稍后自动重试（不影响模型拉取与对话）".into(),
        },
        code => {
            let msg = upstream_error(body, code);
            let lower = msg.to_ascii_lowercase();
            // Croli 积分服务查询其内部 newapi 被限流时会包成 HTTP 503 返回（内含 429 / too many）
            if lower.contains("429") || lower.contains("too many") || lower.contains("rate limit") {
                QuotaState::RateLimited {
                    reason: "Croli 积分服务上游临时限流，稍后自动重试（不影响模型拉取与对话）".into(),
                }
            } else {
                QuotaState::Failed { reason: msg }
            }
        }
    }
}

pub(super) fn query_credits_with_jwt(jwt: &str, account_email: Option<String>, url: &str) -> QuotaState {
    let client = match blocking_client(15) {
        Ok(c) => c,
        Err(reason) => return QuotaState::Failed { reason },
    };
    let ua = croli_device::client_user_agent_blocking();
    let resp = match client
        .get(url)
        .header("user-agent", &ua)
        .header("accept", "application/json")
        .bearer_auth(jwt)
        .send()
    {
        Ok(r) => r,
        Err(e) => {
            return QuotaState::Failed {
                reason: format!("查询 Croli 积分失败：{}", e.without_url()),
            }
        }
    };
    let status = resp.status();
    if status.is_redirection() {
        return QuotaState::Failed {
            reason: "Croli 积分接口返回异常重定向".into(),
        };
    }
    let body: Value = resp.json().unwrap_or(Value::Null);
    with_recent_activity(credits_http_outcome(status.as_u16(), &body, account_email), jwt)
}
