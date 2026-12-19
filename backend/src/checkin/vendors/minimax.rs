//! MiniMax Code 每日签到（国内站 & 国际站通用）。
//!
//! 协议参考 MIT 开源插件 `magpie-community/plugins`（`packages/minimax/index.mjs`）与
//! Magpie `internal/provider/minimax_checkin.go`：
//! - 状态查询：`GET /minimax-cloud/api/v1/signin/status`
//! - 领取签到：`POST /minimax-cloud/api/v1/signin/claim`（`{}`）
//! - 两者均携带 MiniMax Code 签名头（`yy` / `x-timestamp` / `x-signature`）与桌面参数
//!   `device_platform=web&is_desktop=1&desktop_version=0.6.12`。
//! - 面板 7 天状态：1 未开始、2 可领取、3 已领取、4 不可用。

use serde_json::Value;

use crate::auth::browser::minimax::{self, signed_account_call, site_for, AccountCallErr, Session};
use crate::checkin_types::{Outcome, State};
use crate::quota::vendors::codearts::beijing_day;

const CHECKIN_QUERY: &[(&str, &str)] = &[
    ("device_platform", "web"),
    ("is_desktop", "1"),
    ("desktop_version", "0.6.12"),
];

const DAY_UPCOMING: i64 = 1;
const DAY_CLAIMABLE: i64 = 2;
const DAY_CLAIMED: i64 = 3;
const DAY_DISABLED: i64 = 4;
/// MiniMax Code 国际版已将每日签到改为付费套餐专享，非付费账号查状态时返回 HTTP 500 + code 1406011050（plugins#2450/#2326）。
const GLOBAL_CHECKIN_PAID_CODE: &str = "1406011050";

fn outcome_from_err(err: AccountCallErr) -> Outcome {
    match err {
        AccountCallErr::Unauthorized(m) => Outcome::new(State::Unauthorized, m),
        AccountCallErr::Failed(m) | AccountCallErr::HttpStatus(_, m) => Outcome::new(State::Failed, m),
    }
}

fn classify_status_err(edition: &str, err: AccountCallErr, paid_plan: impl FnOnce() -> Option<bool>) -> Outcome {
    if edition.eq_ignore_ascii_case("global")
        && err.has_http_code(500, GLOBAL_CHECKIN_PAID_CODE)
        && paid_plan() != Some(true)
    {
        return Outcome::new(
            State::Unsupported,
            "MiniMax 国际版每日签到仅向有效付费套餐用户开放（code 1406011050）",
        );
    }
    outcome_from_err(err)
}

/// 签到周期键按北京日期：面板的 `day_no` 是 7 日循环序号，每周重复，
/// 用它作键会让第二周起同序号的记录在统计里被当成同一周期去重吞掉。
fn period_key(now_ms: i64) -> String {
    format!("minimax-{}", beijing_day(now_ms))
}

pub(crate) fn parse_status_panel(panel: &Value, now_ms: i64) -> Outcome {
    let Some(days) = panel.pointer("/data/days").and_then(Value::as_array) else {
        return Outcome::new(State::Failed, "MiniMax 签到接口未返回 7 日面板");
    };
    let Some(today) = days
        .iter()
        .find(|d| d.get("is_today").and_then(Value::as_bool) == Some(true))
    else {
        return Outcome::new(State::Inactive, "今日暂无可参与的 MiniMax 签到活动");
    };
    let status = today.get("status").and_then(Value::as_i64).unwrap_or(0);
    let points = today.get("points").and_then(Value::as_f64).filter(|n| n.is_finite() && *n > 0.0);
    let mut out = match status {
        DAY_CLAIMABLE => Outcome::new(State::Ready, "今日可签到领取 MiniMax 积分"),
        DAY_CLAIMED => Outcome::new(State::Claimed, "今日已完成 MiniMax 签到"),
        DAY_DISABLED => Outcome::new(State::Unsupported, "当前账号今日签到未开放"),
        DAY_UPCOMING => Outcome::new(State::Inactive, "今日签到尚未开始"),
        _ => Outcome::new(State::Unknown, "MiniMax 返回了未识别的签到状态"),
    };
    out.reward = points;
    out.period_key = Some(period_key(now_ms));
    out
}

pub(crate) fn parse_claim_reply(reply: &Value, now_ms: i64) -> Outcome {
    let result = reply.pointer("/data/claim_result").and_then(Value::as_i64).unwrap_or(0);
    let points = reply
        .pointer("/data/points")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && *n > 0.0);
    let mut out = match result {
        1 => Outcome::new(State::Claimed, "MiniMax 今日签到成功"),
        2 => Outcome::new(State::Claimed, "今日已完成 MiniMax 签到"),
        _ => Outcome::new(State::Failed, "MiniMax 签到返回未识别的领取结果"),
    };
    out.reward = points;
    out.period_key = Some(period_key(now_ms));
    out
}

fn call_with_refresh(
    edition: &str,
    session: &Session,
    path: &str,
    body: Option<&Value>,
) -> (Result<Value, AccountCallErr>, Option<Session>) {
    let site = site_for(edition);
    match signed_account_call(site, path, &session.access_token, &session.user_id, CHECKIN_QUERY, body) {
        Ok(v) => (Ok(v), None),
        Err(AccountCallErr::Unauthorized(_)) if !session.refresh_token.is_empty() => {
            let next = match minimax::refresh_session(session) {
                Ok(next) => next,
                Err(e) => return (Err(AccountCallErr::Unauthorized(e)), None),
            };
            let res = signed_account_call(site, path, &next.access_token, &next.user_id, CHECKIN_QUERY, body);
            (res, Some(next))
        }
        Err(e) => (Err(e), None),
    }
}

pub(crate) fn status(edition: &str, session: &Session) -> (Outcome, Option<Session>) {
    let (res, renewed) = call_with_refresh(edition, session, "/minimax-cloud/api/v1/signin/status", None);
    let active_access = renewed
        .as_ref()
        .map_or(session.access_token.as_str(), |s| s.access_token.as_str());
    let outcome = match res {
        Ok(v) => parse_status_panel(&v, chrono::Utc::now().timestamp_millis()),
        Err(e) => classify_status_err(edition, e, || {
            minimax::has_active_paid_plan(site_for(edition), active_access)
        }),
    };
    (outcome, renewed)
}

pub(crate) fn claim(edition: &str, session: &Session) -> (Outcome, Option<Session>) {
    let (res, renewed) = call_with_refresh(
        edition,
        session,
        "/minimax-cloud/api/v1/signin/claim",
        Some(&serde_json::json!({})),
    );
    let outcome = match res {
        Ok(v) => parse_claim_reply(&v, chrono::Utc::now().timestamp_millis()),
        Err(e) => outcome_from_err(e),
    };
    (outcome, renewed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_765_533_600_000; // 2025-12-12T18:00:00+08:00

    #[test]
    fn minimax_checkin_panel_and_claim_parse_all_states() {
        let ready = parse_status_panel(&json!({
            "data": { "days": [
                {"day_no": 1, "points": 20, "status": 3, "is_today": false},
                {"day_no": 2, "points": 30, "status": 2, "is_today": true}
            ]}
        }), NOW);
        assert_eq!(ready.state, State::Ready);
        assert_eq!(ready.reward, Some(30.0));

        let claimed = parse_status_panel(&json!({
            "data": { "days": [{"day_no": 4, "points": 50, "status": 3, "is_today": true}] }
        }), NOW);
        assert_eq!(claimed.state, State::Claimed);
        assert_eq!(claimed.reward, Some(50.0));

        let got = parse_claim_reply(&json!({
            "data": {"claim_result": 1, "day_no": 2, "points": 30}
        }), NOW);
        assert_eq!(got.state, State::Claimed);
        assert_eq!(got.reward, Some(30.0));
    }

    /// A3：7 日面板的序号每周循环，周期键必须按北京日期，否则第二周同序号的记录被统计去重吞掉。
    #[test]
    fn minimax_period_key_is_the_beijing_date_not_the_cycle_day() {
        let panel = |day_no| json!({ "data": { "days": [{"day_no": day_no, "points": 10, "status": 3, "is_today": true}] } });
        let week1 = parse_status_panel(&panel(1), NOW);
        let week2 = parse_status_panel(&panel(1), NOW + 7 * 86_400_000);
        assert_eq!(week1.period_key.as_deref(), Some("minimax-2025-12-12"));
        assert_eq!(week2.period_key.as_deref(), Some("minimax-2025-12-19"));
        // 北京时间跨零点：UTC 仍是前一天，周期键已是新的一天
        let after_midnight = 1_765_555_260_000; // 2025-12-13T00:01:00+08:00
        let claim = parse_claim_reply(&json!({"data": {"claim_result": 1, "day_no": 2, "points": 30}}), after_midnight);
        assert_eq!(claim.period_key.as_deref(), Some("minimax-2025-12-13"));
    }

    #[test]
    fn global_http_500_code_1406011050_maps_to_unsupported_for_non_subscribers() {
        let err = AccountCallErr::HttpStatus(
            500,
            "MiniMax Code 国际版 接口返回 HTTP 500（code 1406011050）".into(),
        );
        let free = classify_status_err("global", err, || Some(false));
        assert_eq!(free.state, State::Unsupported);
        assert!(free.message.contains("1406011050"));

        let err2 = AccountCallErr::HttpStatus(
            500,
            "MiniMax Code 国际版 接口返回 HTTP 500（code 1406011050）".into(),
        );
        let paid = classify_status_err("global", err2, || Some(true));
        assert_eq!(paid.state, State::Failed);

        let err3 = AccountCallErr::HttpStatus(
            500,
            "MiniMax Code 国内版 接口返回 HTTP 500（code 1406011050）".into(),
        );
        let cn = classify_status_err("cn", err3, || Some(false));
        assert_eq!(cn.state, State::Failed);
    }
}
