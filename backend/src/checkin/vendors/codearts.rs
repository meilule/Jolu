//! 华为云码道（CodeArts Agent）每日签到（「限时福利 → 每日领取」）。
//!
//! 协议参考 MIT 开源插件 `magpie-community/plugins`（`packages/codearts/index.mjs`）：
//! - 国际站不提供 `v1/ops/delivery` 每日领取，直接返回 `Unsupported`；
//! - 国内站：
//!   1. `GET /v1/ops/delivery?channel=IDE`（筛出 `type == "USER_LOGIN"` 且标题含「签到」或「每日」的活动）；
//!   2. `POST /v1/ops/claim`（`{ "campaignId": ..., "channel": "IDE" }`）；
//!   3. 若返回 `data.id != null`，紧接着 `POST /v1/ops/confirm`（`{ "campaignId": ... }`）使积分正式入账；
//! - 支持多个同日活动（日常每日领取 + 竞赛每日领取），未报名活动自动跳过不影响主签到。

use serde_json::{json, Value};

use crate::auth::browser::codearts::{self, RefreshErr, Session, EARLY_REFRESH_MS};
use crate::checkin_types::{Outcome, State};
use crate::quota::vendors::codearts::{beijing_day, next_beijing_midnight_ms, signed_call};

const SNAP_HEADERS: &[(&str, &str)] = &[("Agent-Type", "PromptCenter"), ("X-Language", "zh-cn")];
const CLAIMED_STATUSES: &[&str] = &["CLAIMED", "CONFIRMED", "CONSUMED"];

fn is_daily_checkin_item(item: &Value) -> bool {
    let typ = item.get("type").and_then(Value::as_str).unwrap_or("");
    let title = item.get("title").and_then(Value::as_str).unwrap_or("");
    typ == "USER_LOGIN" && (title.contains("签到") || title.contains("每日"))
}

fn is_claimed_today(item: &Value) -> bool {
    let claimable = item.get("claimable").and_then(Value::as_bool).unwrap_or(false);
    let status = item.get("status").and_then(Value::as_str).unwrap_or("");
    !claimable && CLAIMED_STATUSES.contains(&status)
}

fn is_ineligible_msg(msg: &str) -> bool {
    msg.contains("需要先通过触发接口激活")
        || msg.contains("未参与")
        || msg.contains("未报名")
        || msg.contains("无资格")
}

fn num_f64(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|x| x.is_finite() && *x > 0.0)
}

fn snap_call(session: &Session, method: &str, path: &str, body: Option<&Value>) -> Result<Value, (bool, String)> {
    let station = codearts::station_for(&session.edition);
    let url = format!("{}{path}", station.snap);
    let (status, text) = signed_call(session, method, &url, body, SNAP_HEADERS)
        .map_err(|e| (false, e))?;
    if status == 401 || status == 403 {
        return Err((true, "华为云码道登录已过期，请重新授权".into()));
    }
    if !(200..300).contains(&status) {
        return Err((false, format!("华为云码道活动接口失败（HTTP {status}）")));
    }
    let parsed: Value = serde_json::from_str(&text)
        .map_err(|_| (false, "华为云码道活动响应格式无效".to_string()))?;
    if let Some(code) = parsed.get("code").and_then(Value::as_i64) {
        if code != 0 {
            let msg = parsed
                .get("message")
                .or_else(|| parsed.get("msg"))
                .and_then(Value::as_str)
                .unwrap_or("活动请求被拒绝");
            return Err((false, format!("{msg}（code={code}）")));
        }
    }
    Ok(parsed.get("data").cloned().unwrap_or(parsed))
}

fn with_fresh_session<F>(session: &Session, op: F) -> (Outcome, Option<Session>)
where
    F: Fn(&Session) -> Result<Outcome, (bool, String)>,
{
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut active = session.clone();
    let mut rotated: Option<Session> = None;
    if active.expires_at_ms > 0 && now_ms >= active.expires_at_ms - EARLY_REFRESH_MS {
        if let Ok(next) = codearts::refresh_session(&active) {
            active = next.clone();
            rotated = Some(next);
        }
    }
    match op(&active) {
        Ok(out) => (out, rotated),
        Err((true, _)) => match codearts::refresh_session(&active) {
            Ok(next) => match op(&next) {
                Ok(out) => (out, Some(next)),
                Err((true, m)) => (Outcome::new(State::Unauthorized, m), Some(next)),
                Err((false, m)) => (Outcome::new(State::Failed, m), Some(next)),
            },
            Err(RefreshErr::Permanent(m)) => (Outcome::new(State::Unauthorized, m), rotated),
            Err(RefreshErr::Transient(m)) => (Outcome::new(State::Failed, m), rotated),
        },
        Err((false, m)) => (Outcome::new(State::Failed, m), rotated),
    }
}

fn attach_period(mut outcome: Outcome, now_ms: i64) -> Outcome {
    outcome.period_key = Some(format!("codearts-{}", beijing_day(now_ms)));
    outcome.reset_at = Some(next_beijing_midnight_ms(now_ms) / 1000);
    outcome.server_time = Some(now_ms / 1000);
    outcome
}

pub(crate) fn parse_delivery_status(data: &Value, now_ms: i64) -> Outcome {
    let items: Vec<&Value> = data
        .get("items")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter(|it| is_daily_checkin_item(it)).collect())
        .unwrap_or_default();
    if items.is_empty() {
        return attach_period(Outcome::new(State::Inactive, "当前没有每日领取活动"), now_ms);
    }
    let claimable: Vec<&&Value> = items
        .iter()
        .filter(|it| it.get("claimable").and_then(Value::as_bool) == Some(true))
        .collect();
    if !claimable.is_empty() {
        let total: f64 = claimable
            .iter()
            .filter_map(|it| num_f64(it.get("benefitAmount")))
            .sum();
        let mut out = Outcome::new(State::Ready, "今日可领取华为云码道每日积分");
        if total > 0.0 {
            out.reward = Some(total);
        }
        return attach_period(out, now_ms);
    }
    let claimed: Vec<&&Value> = items.iter().filter(|it| is_claimed_today(it)).collect();
    if !claimed.is_empty() {
        let total: f64 = claimed
            .iter()
            .filter_map(|it| num_f64(it.get("benefitAmount")))
            .sum();
        let mut out = Outcome::new(State::Claimed, "今日已完成华为云码道每日领取");
        if total > 0.0 {
            out.reward = Some(total);
        }
        return attach_period(out, now_ms);
    }
    attach_period(Outcome::new(State::Forbidden, "当前账号暂不可领取今日活动积分"), now_ms)
}

pub(crate) fn status(edition: &str, session: &Session) -> (Outcome, Option<Session>) {
    if edition == "global" {
        return (Outcome::new(State::Unsupported, "华为云码道国际版暂未开放每日积分领取"), None);
    }
    with_fresh_session(session, |s| {
        let data = snap_call(s, "GET", "/v1/ops/delivery?channel=IDE", None)?;
        Ok(parse_delivery_status(&data, chrono::Utc::now().timestamp_millis()))
    })
}

pub(crate) fn claim(edition: &str, session: &Session) -> (Outcome, Option<Session>) {
    if edition == "global" {
        return (Outcome::new(State::Unsupported, "华为云码道国际版暂未开放每日积分领取"), None);
    }
    with_fresh_session(session, |s| {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let data = snap_call(s, "GET", "/v1/ops/delivery?channel=IDE", None)?;
        let items: Vec<Value> = data
            .get("items")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter(|it| is_daily_checkin_item(it)).cloned().collect())
            .unwrap_or_default();
        if items.is_empty() {
            return Ok(attach_period(Outcome::new(State::Inactive, "当前没有每日领取活动"), now_ms));
        }

        let mut claimed_credit = 0.0_f64;
        let mut claimed_count = 0usize;
        let mut done_count = 0usize;
        let mut failures: Vec<String> = Vec::new();
        let mut ineligible: Vec<String> = Vec::new();

        for item in &items {
            if is_claimed_today(item) {
                done_count += 1;
                continue;
            }
            if item.get("claimable").and_then(Value::as_bool) != Some(true) {
                ineligible.push("当前不可领取".into());
                continue;
            }
            let Some(cid) = item.get("campaignId").cloned().filter(|v| !v.is_null() && v.as_str() != Some("")) else {
                failures.push("活动缺少 campaignId".into());
                continue;
            };
            let fallback_amount = num_f64(item.get("benefitAmount")).unwrap_or(0.0);
            match snap_call(s, "POST", "/v1/ops/claim", Some(&json!({ "campaignId": cid, "channel": "IDE" }))) {
                Ok(benefit) => {
                    if benefit.is_object() && !benefit.get("id").is_some_and(Value::is_null) {
                        if let Err((auth, msg)) = snap_call(s, "POST", "/v1/ops/confirm", Some(&json!({ "campaignId": cid }))) {
                            if auth {
                                return Err((true, msg));
                            }
                            failures.push(format!("领取确认失败：{msg}"));
                            continue;
                        }
                    }
                    let got = num_f64(benefit.get("benefitAmount")).unwrap_or(fallback_amount);
                    claimed_credit += got;
                    claimed_count += 1;
                }
                Err((true, msg)) => return Err((true, msg)),
                Err((false, msg)) => {
                    if is_ineligible_msg(&msg) {
                        ineligible.push(msg);
                    } else {
                        failures.push(format!("领取失败：{msg}"));
                    }
                }
            }
        }

        let mut out = if !failures.is_empty() {
            let msg = if failures.len() == 1 {
                failures[0].clone()
            } else {
                format!("{}（另有 {} 个活动失败）", failures[0], failures.len() - 1)
            };
            Outcome::new(State::Failed, msg)
        } else if claimed_count > 0 {
            let msg = if claimed_credit > 0.0 {
                format!("华为云码道今日签到成功（+{:.0} 积分）", claimed_credit)
            } else {
                "华为云码道今日签到成功".into()
            };
            let mut o = Outcome::new(State::Claimed, msg);
            if claimed_credit > 0.0 {
                o.reward = Some(claimed_credit);
            }
            o
        } else if done_count > 0 {
            Outcome::new(State::Claimed, "今日已完成华为云码道每日领取")
        } else {
            Outcome::new(
                State::Forbidden,
                ineligible.into_iter().next().unwrap_or_else(|| "当前不可领取".into()),
            )
        };
        out = attach_period(out, now_ms);
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivery_status_parses_ready_claimed_and_inactive() {
        let ready = parse_delivery_status(
            &json!({
                "items": [
                    { "type": "USER_LOGIN", "title": "每日签到领积分", "claimable": true, "benefitAmount": 200, "status": "UNCLAIMED" },
                    { "type": "USER_LOGIN", "title": "大赛报名礼", "claimable": true, "benefitAmount": 500, "status": "UNCLAIMED" }
                ]
            }),
            1_796_460_000_000,
        );
        assert_eq!(ready.state, State::Ready);
        assert_eq!(ready.reward, Some(200.0));

        let claimed = parse_delivery_status(
            &json!({
                "items": [
                    { "type": "USER_LOGIN", "title": "每日领取", "claimable": false, "benefitAmount": 100, "status": "CONFIRMED" }
                ]
            }),
            1_796_460_000_000,
        );
        assert_eq!(claimed.state, State::Claimed);
        assert_eq!(claimed.reward, Some(100.0));

        let inactive = parse_delivery_status(&json!({ "items": [] }), 1_796_460_000_000);
        assert_eq!(inactive.state, State::Inactive);
    }
}
