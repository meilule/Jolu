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

const CHECKIN_QUERY: &[(&str, &str)] = &[
    ("device_platform", "web"),
    ("is_desktop", "1"),
    ("desktop_version", "0.6.12"),
];

const DAY_UPCOMING: i64 = 1;
const DAY_CLAIMABLE: i64 = 2;
const DAY_CLAIMED: i64 = 3;
const DAY_DISABLED: i64 = 4;

fn outcome_from_err(err: AccountCallErr) -> Outcome {
    match err {
        AccountCallErr::Unauthorized(m) => Outcome::new(State::Unauthorized, m),
        AccountCallErr::Failed(m) | AccountCallErr::HttpStatus(_, m) => Outcome::new(State::Failed, m),
    }
}

pub(crate) fn parse_status_panel(panel: &Value) -> Outcome {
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
    let day_no = today.get("day_no").and_then(Value::as_i64);
    let period_key = day_no.map(|d| format!("minimax-day-{d}"));

    let mut out = match status {
        DAY_CLAIMABLE => Outcome::new(State::Ready, "今日可签到领取 MiniMax 积分"),
        DAY_CLAIMED => Outcome::new(State::Claimed, "今日已完成 MiniMax 签到"),
        DAY_DISABLED => Outcome::new(State::Unsupported, "当前账号今日签到未开放"),
        DAY_UPCOMING => Outcome::new(State::Inactive, "今日签到尚未开始"),
        _ => Outcome::new(State::Unknown, "MiniMax 返回了未识别的签到状态"),
    };
    out.reward = points;
    out.period_key = period_key;
    out
}

pub(crate) fn parse_claim_reply(reply: &Value) -> Outcome {
    let result = reply.pointer("/data/claim_result").and_then(Value::as_i64).unwrap_or(0);
    let points = reply
        .pointer("/data/points")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && *n > 0.0);
    let day_no = reply.pointer("/data/day_no").and_then(Value::as_i64);
    let mut out = match result {
        1 => Outcome::new(State::Claimed, "MiniMax 今日签到成功"),
        2 => Outcome::new(State::Claimed, "今日已完成 MiniMax 签到"),
        _ => Outcome::new(State::Failed, "MiniMax 签到返回未识别的领取结果"),
    };
    out.reward = points;
    out.period_key = day_no.map(|d| format!("minimax-day-{d}"));
    out
}

fn call_with_refresh(
    edition: &str,
    session: &Session,
    path: &str,
    body: Option<&Value>,
) -> Result<(Value, Option<Session>), AccountCallErr> {
    let site = site_for(edition);
    match signed_account_call(site, path, &session.access_token, &session.user_id, CHECKIN_QUERY, body) {
        Ok(v) => Ok((v, None)),
        Err(AccountCallErr::Unauthorized(_)) if !session.refresh_token.is_empty() => {
            let next = minimax::refresh_session(session).map_err(AccountCallErr::Unauthorized)?;
            let v = signed_account_call(site, path, &next.access_token, &next.user_id, CHECKIN_QUERY, body)?;
            Ok((v, Some(next)))
        }
        Err(e) => Err(e),
    }
}

pub(crate) fn status(edition: &str, session: &Session) -> (Outcome, Option<Session>) {
    match call_with_refresh(edition, session, "/minimax-cloud/api/v1/signin/status", None) {
        Ok((v, renewed)) => (parse_status_panel(&v), renewed),
        Err(e) => (outcome_from_err(e), None),
    }
}

pub(crate) fn claim(edition: &str, session: &Session) -> (Outcome, Option<Session>) {
    match call_with_refresh(
        edition,
        session,
        "/minimax-cloud/api/v1/signin/claim",
        Some(&serde_json::json!({})),
    ) {
        Ok((v, renewed)) => (parse_claim_reply(&v), renewed),
        Err(e) => (outcome_from_err(e), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn minimax_checkin_panel_and_claim_parse_all_states() {
        let ready = parse_status_panel(&json!({
            "data": { "days": [
                {"day_no": 1, "points": 20, "status": 3, "is_today": false},
                {"day_no": 2, "points": 30, "status": 2, "is_today": true}
            ]}
        }));
        assert_eq!(ready.state, State::Ready);
        assert_eq!(ready.reward, Some(30.0));

        let claimed = parse_status_panel(&json!({
            "data": { "days": [{"day_no": 4, "points": 50, "status": 3, "is_today": true}] }
        }));
        assert_eq!(claimed.state, State::Claimed);
        assert_eq!(claimed.reward, Some(50.0));

        let got = parse_claim_reply(&json!({
            "data": {"claim_result": 1, "day_no": 2, "points": 30}
        }));
        assert_eq!(got.state, State::Claimed);
        assert_eq!(got.reward, Some(30.0));
    }
}
