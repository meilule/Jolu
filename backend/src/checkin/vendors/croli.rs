//! Croli 每日签到（任务中心「每日签到」）。
//!
//! 协议来自 Croli 桌面客户端自身的积分服务调用（2026-12-10 核对）：
//! - 状态查询：`GET https://ds.croli.net/credits/v1/ops/home`（Bearer Clerk JWT），
//!   在 `programs[].tasks[]` 里找 `key == "daily-checkin"` 的任务；
//! - 领取签到：`POST https://ds.croli.net/credits/v1/ops/checkin`，body `{"taskId": <id>}`；
//! - 里程碑需要手动领取时：`POST /ops/tasks/{id}/claim`，body `{"milestoneIndex", "periodKey"}`。
//!
//! 任务状态已见 `in_progress`（今日未签）与 `claimed`（今日已签）；签到后一律重新读取任务中心核对，
//! 不依赖 POST 响应体的格式，核对不到「已签」就报待核实，绝不自动重复提交。

use std::time::Duration;

use serde_json::{json, Value};

use crate::checkin_types::{Outcome, State};
use crate::croli_browser_auth::Session;

const OPS_BASE: &str = "https://ds.croli.net/credits/v1/ops";
const DAILY_TASK_KEY: &str = "daily-checkin";
const DAILY_EVENT_KEY: &str = "checkin";
/// access_token 临近过期时提前续期，避免请求途中失效。
const REFRESH_AHEAD_MS: i64 = 30_000;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DailyTask {
    pub(crate) id: i64,
    pub(crate) status: String,
    pub(crate) progress: i64,
    pub(crate) target: i64,
    pub(crate) period_key: Option<String>,
    pub(crate) period_ends_at: Option<i64>,
    /// 尚未领取的里程碑奖励（积分）；全部已领取时为空。
    pub(crate) pending_credits: Option<f64>,
    /// 已领取的里程碑奖励合计（积分）。
    pub(crate) claimed_credits: Option<f64>,
    /// 需要手动领取（`claimable`）的里程碑序号。
    pub(crate) claimable_milestone: Option<i64>,
    pub(crate) streak_current: Option<i64>,
    pub(crate) next_bonus_at: Option<i64>,
    pub(crate) next_bonus_credits: Option<f64>,
}

fn rfc3339_secs(raw: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(raw.trim()).ok().map(|d| d.timestamp())
}

fn positive(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|n| n.is_finite() && *n > 0.0)
}

fn is_daily_task(task: &Value) -> bool {
    task.get("key").and_then(Value::as_str) == Some(DAILY_TASK_KEY)
        || (task.get("eventKey").and_then(Value::as_str) == Some(DAILY_EVENT_KEY)
            && task.get("periodUnit").and_then(Value::as_str) == Some("daily"))
}

pub(crate) fn find_daily_task(home: &Value) -> Option<DailyTask> {
    let programs = home.get("programs").and_then(Value::as_array)?;
    let task = programs
        .iter()
        .filter_map(|p| p.get("tasks").and_then(Value::as_array))
        .flatten()
        .find(|t| is_daily_task(t))?;
    let id = task.get("id").and_then(Value::as_i64)?;
    let status = task.get("status").and_then(Value::as_str).unwrap_or_default().trim().to_string();

    let mut pending = 0.0_f64;
    let mut claimed = 0.0_f64;
    let mut claimable_milestone = None;
    for m in task.get("milestones").and_then(Value::as_array).into_iter().flatten() {
        let credits = positive(m.get("credits")).unwrap_or(0.0);
        match m.get("status").and_then(Value::as_str).unwrap_or_default() {
            "claimed" => claimed += credits,
            state => {
                pending += credits;
                if state == "claimable" && claimable_milestone.is_none() {
                    claimable_milestone = m.get("index").and_then(Value::as_i64);
                }
            }
        }
    }
    let streak = task.get("streak");
    Some(DailyTask {
        id,
        status,
        progress: task.get("progress").and_then(Value::as_i64).unwrap_or(0),
        target: task.get("target").and_then(Value::as_i64).unwrap_or(1),
        period_key: task.get("periodKey").and_then(Value::as_str).map(str::to_string),
        period_ends_at: task.get("periodEndsAt").and_then(Value::as_str).and_then(rfc3339_secs),
        pending_credits: (pending > 0.0).then_some(pending),
        claimed_credits: (claimed > 0.0).then_some(claimed),
        claimable_milestone,
        streak_current: streak.and_then(|s| s.get("current")).and_then(Value::as_i64),
        next_bonus_at: streak.and_then(|s| s.get("nextBonusAt")).and_then(Value::as_i64),
        next_bonus_credits: positive(streak.and_then(|s| s.get("nextBonusCredits"))),
    })
}

fn fmt_credits(n: f64) -> String {
    if (n - n.round()).abs() < 1e-6 {
        format!("{}", n.round() as i64)
    } else {
        format!("{n:.2}")
    }
}

fn streak_hint(task: &DailyTask) -> String {
    match (task.streak_current, task.next_bonus_at, task.next_bonus_credits) {
        (Some(cur), Some(at), Some(bonus)) => {
            format!("（已连续 {cur} 天，连续 {at} 天额外 +{} 积分）", fmt_credits(bonus))
        }
        (Some(cur), _, _) if cur > 0 => format!("（已连续 {cur} 天）"),
        _ => String::new(),
    }
}

/// 任务中心 → 签到状态。任务不存在或任务中心关闭时是「活动未开放」，不是失败。
pub(crate) fn parse_home(home: &Value) -> (Outcome, Option<DailyTask>) {
    if home.get("enabled").and_then(Value::as_bool) == Some(false) {
        return (Outcome::new(State::Inactive, "Croli 任务中心暂未开放"), None);
    }
    let Some(task) = find_daily_task(home) else {
        return (Outcome::new(State::Inactive, "Croli 当前没有每日签到任务"), None);
    };
    let ready = task.claimable_milestone.is_some()
        || matches!(task.status.as_str(), "in_progress" | "available" | "claimable" | "ready");
    let mut out = match task.status.as_str() {
        "claimed" => Outcome::new(State::Claimed, "今日已完成 Croli 签到"),
        _ if ready => Outcome::new(State::Ready, format!("今日可签到领取 Croli 积分{}", streak_hint(&task))),
        "ended" | "expired" => Outcome::new(State::Inactive, "Croli 今日签到任务已结束"),
        _ => Outcome::new(State::Unknown, "Croli 返回了未识别的签到状态"),
    };
    out.reward = if out.state == State::Claimed { task.claimed_credits } else { task.pending_credits };
    out.period_key = task.period_key.as_ref().map(|k| format!("croli-{k}"));
    out.reset_at = task.period_ends_at;
    out.server_time = home.get("serverTime").and_then(Value::as_str).and_then(rfc3339_secs);
    (out, Some(task))
}

fn error_detail(body: &Value) -> String {
    for ptr in ["/error/message", "/message", "/error_msg", "/error", "/code"] {
        if let Some(s) = body.pointer(ptr).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            let clipped: String = s.chars().take(120).collect();
            return format!("（{clipped}）");
        }
    }
    String::new()
}

fn outcome_for_status(status: u16, body: &Value) -> Outcome {
    let detail = error_detail(body);
    match status {
        401 => Outcome::new(State::Unauthorized, "Croli 账户会话已过期，请重新授权"),
        403 => Outcome::new(State::Forbidden, format!("Croli 拒绝了签到请求{detail}")),
        429 => Outcome::new(State::RateLimited, "Croli 签到接口频率受限，请稍后重试"),
        code => {
            let lower = detail.to_ascii_lowercase();
            if lower.contains("429") || lower.contains("too many") {
                Outcome::new(State::RateLimited, "Croli 积分服务上游临时限流，请稍后重试")
            } else {
                Outcome::new(State::Failed, format!("Croli 签到接口返回 HTTP {code}{detail}"))
            }
        }
    }
}

fn ops_call(jwt: &str, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Outcome> {
    let client = crate::net::blocking_builder()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| Outcome::new(State::Failed, "无法创建 Croli HTTP 客户端"))?;
    let url = format!("{OPS_BASE}{path}");
    let ua = crate::croli_device::client_user_agent_blocking();
    let builder = if method == "POST" { client.post(&url) } else { client.get(&url) };
    let mut req = builder
        .header("user-agent", &ua)
        .header("accept", "application/json")
        .bearer_auth(jwt);
    if let Some(b) = body {
        req = req.json(b);
    }
    let resp = req
        .send()
        .map_err(|e| Outcome::new(State::Failed, format!("连接 Croli 签到接口失败：{}", e.without_url())))?;
    let status = resp.status();
    if status.is_redirection() {
        return Err(Outcome::new(State::Failed, "Croli 签到接口返回异常重定向，已拒绝发送凭证"));
    }
    let value: Value = resp.json().unwrap_or(Value::Null);
    if status.is_success() {
        Ok(value)
    } else {
        Err(outcome_for_status(status.as_u16(), &value))
    }
}

fn read_home(jwt: &str) -> Result<(Outcome, Option<DailyTask>), Outcome> {
    ops_call(jwt, "GET", "/home", None).map(|home| parse_home(&home))
}

fn status_op(jwt: &str) -> Outcome {
    match read_home(jwt) {
        Ok((out, _)) => out,
        Err(out) => out,
    }
}

fn claim_op(jwt: &str) -> Outcome {
    // 领取前再读一次任务中心：拿到任务 id，同时防止在两次点击之间被别处签过后重复提交。
    let (current, task) = match read_home(jwt) {
        Ok(v) => v,
        Err(out) => return out,
    };
    let Some(task) = task.filter(|_| current.state == State::Ready) else {
        return current;
    };
    let posted = if task.progress < task.target {
        ops_call(jwt, "POST", "/checkin", Some(&json!({ "taskId": task.id })))
    } else if let Some(index) = task.claimable_milestone {
        ops_call(
            jwt,
            "POST",
            &format!("/tasks/{}/claim", task.id),
            Some(&json!({ "milestoneIndex": index, "periodKey": task.period_key })),
        )
    } else {
        // 进度已满但没有可领的里程碑：交给下面的核对决定结果。
        Ok(Value::Null)
    };
    if let Err(out) = &posted {
        if matches!(out.state, State::Unauthorized | State::RateLimited | State::Forbidden) {
            return out.clone();
        }
    }
    // 不信任 POST 响应：重新读取任务中心，确认为「已签」才算成功。
    let (after, _) = match read_home(jwt) {
        Ok(v) => v,
        Err(_) => {
            return Outcome::new(State::Unknown, "已提交 Croli 签到，但无法核对结果，请刷新状态核实");
        }
    };
    match (after.state, posted) {
        (State::Claimed, Ok(_)) => {
            let message = match after.reward {
                Some(n) => format!("Croli 今日签到成功（+{} 积分）", fmt_credits(n)),
                None => "Croli 今日签到成功".to_string(),
            };
            Outcome { message, ..after }
        }
        (State::Claimed, Err(_)) => after,
        (_, Err(out)) => out,
        (_, Ok(_)) => Outcome::new(State::Unknown, "已提交 Croli 签到，但暂未确认到账，请刷新状态核实"),
    }
}

/// 在有效 Clerk JWT 下执行 `op`：临近过期先续期；遇 401 再续期并重试一次。
/// 续期换来的新 `Session` 一并返回，由调用方保存。
fn with_session(session: &Session, op: impl Fn(&str) -> Outcome) -> (Outcome, Option<Session>) {
    let now = chrono::Utc::now().timestamp_millis();
    let mut current = session.clone();
    let mut updated: Option<Session> = None;
    let mut refreshed = false;
    let stale = current.expires_at.is_some_and(|at| at <= now + REFRESH_AHEAD_MS)
        || current.access_token.as_deref().map_or(true, |t| t.trim().is_empty());
    if stale {
        if let Some(next) = crate::croli_quota::try_refresh_clerk_session(&current) {
            current = next.clone();
            updated = Some(next);
            refreshed = true;
        }
    }
    // 导入本机登录态的会话没有邮箱：顺手补齐账号名，随续期的会话一起保存。
    if let Some(next) = crate::croli_quota::session_with_account(&current) {
        current = next.clone();
        updated = Some(next);
    }
    let Some(jwt) = current.access_token.clone().filter(|t| !t.trim().is_empty()) else {
        return (Outcome::new(State::Unauthorized, "Croli 账户会话已过期，请重新授权"), updated);
    };
    let out = op(&jwt);
    if out.state == State::Unauthorized && !refreshed {
        if let Some(next) = crate::croli_quota::try_refresh_clerk_session(&current) {
            let retried = op(next.access_token.as_deref().unwrap_or_default());
            return (retried, Some(next));
        }
    }
    (out, updated)
}

pub(crate) fn status(session: &Session) -> (Outcome, Option<Session>) {
    with_session(session, status_op)
}

pub(crate) fn claim(session: &Session) -> (Outcome, Option<Session>) {
    with_session(session, claim_op)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(status: &str, milestone: &str, progress: i64) -> Value {
        json!({
            "enabled": true,
            "serverTime": "2026-12-10T07:59:50.239516192Z",
            "programs": [
                { "key": "daily-first-chat", "tasks": [
                    { "id": 2, "key": "daily-first-chat", "eventKey": "agent_turn_completed", "periodUnit": "daily",
                      "status": "in_progress", "progress": 0, "target": 1,
                      "milestones": [{ "index": 0, "credits": 200, "status": "locked" }] }
                ]},
                { "key": "daily-checkin", "tasks": [
                    { "id": 1, "key": "daily-checkin", "eventKey": "checkin", "periodUnit": "daily",
                      "periodKey": "2026-12-10", "periodEndsAt": "2026-12-10T16:00:00Z",
                      "progress": progress, "target": 1, "status": status,
                      "milestones": [{ "index": 0, "count": 1, "credits": 100, "status": milestone }],
                      "streak": { "current": 2, "longest": 2, "nextBonusAt": 3, "nextBonusCredits": 20 } }
                ]}
            ]
        })
    }

    #[test]
    fn unchecked_task_is_ready_with_reward_streak_and_server_boundaries() {
        let (out, task) = parse_home(&home("in_progress", "locked", 0));
        assert_eq!(out.state, State::Ready);
        assert_eq!(out.reward, Some(100.0));
        assert_eq!(out.period_key.as_deref(), Some("croli-2026-12-10"));
        let expected_reset = chrono::DateTime::parse_from_rfc3339("2026-12-10T16:00:00Z").unwrap().timestamp();
        assert_eq!(out.reset_at, Some(expected_reset));
        assert!(out.server_time.is_some());
        assert!(out.message.contains("连续 3 天额外 +20"));
        let task = task.unwrap();
        assert_eq!((task.id, task.progress, task.target), (1, 0, 1));
    }

    #[test]
    fn checked_in_task_is_claimed_and_keeps_claimed_reward() {
        let (out, _) = parse_home(&home("claimed", "claimed", 1));
        assert_eq!(out.state, State::Claimed);
        assert_eq!(out.reward, Some(100.0));
    }

    #[test]
    fn manual_milestone_counts_as_ready_and_other_states_stay_honest() {
        let (out, task) = parse_home(&home("completed", "claimable", 1));
        assert_eq!(out.state, State::Ready);
        assert_eq!(task.unwrap().claimable_milestone, Some(0));

        assert_eq!(parse_home(&home("ended", "locked", 0)).0.state, State::Inactive);
        assert_eq!(parse_home(&home("something-new", "locked", 0)).0.state, State::Unknown);
    }

    #[test]
    fn missing_task_or_disabled_center_is_inactive_not_failed() {
        assert_eq!(parse_home(&json!({ "enabled": true, "programs": [] })).0.state, State::Inactive);
        assert_eq!(parse_home(&json!({ "enabled": false })).0.state, State::Inactive);
        let by_event = json!({ "programs": [{ "tasks": [
            { "id": 9, "key": "renamed", "eventKey": "checkin", "periodUnit": "daily", "status": "in_progress",
              "progress": 0, "target": 1, "milestones": [] }
        ]}]});
        assert_eq!(parse_home(&by_event).0.state, State::Ready);
    }

    #[test]
    fn http_errors_map_to_distinct_states() {
        assert_eq!(outcome_for_status(401, &Value::Null).state, State::Unauthorized);
        assert_eq!(outcome_for_status(403, &json!({ "message": "denied" })).state, State::Forbidden);
        assert_eq!(outcome_for_status(429, &Value::Null).state, State::RateLimited);
        let wrapped = json!({ "error": "newapi unavailable: returned 429 Too Many Requests" });
        assert_eq!(outcome_for_status(503, &wrapped).state, State::RateLimited);
        let failed = outcome_for_status(500, &json!({ "error": { "message": "boom" } }));
        assert_eq!(failed.state, State::Failed);
        assert!(failed.message.contains("boom"));
    }

    #[test]
    fn credits_format_without_trailing_zeros() {
        assert_eq!(fmt_credits(100.0), "100");
        assert_eq!(fmt_credits(12.5), "12.50");
    }
}
