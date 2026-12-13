use super::*;

#[test]
fn provider_quota_and_balance_match_frontend_wire_samples() {
    let samples: serde_json::Value = serde_json::from_str(include_str!(
        "../../../scripts/dev/fixtures/provider-dtos.json"
    ))
    .unwrap();
    let quota = QuotaState::Ok {
        windows: vec![QuotaWindow {
            key: "day".into(),
            window_name: "Daily".into(),
            used_percent: None,
            amount_text: None,
            remaining_text: None,
            resets_at: None,
        }],
        plan: None,
        account: None,
    };
    assert_eq!(serde_json::to_value(quota).unwrap(), samples["quota"]);
    let observed = QuotaState::Observed {
        windows: vec![],
        observed_at_ms: 123,
        reason: "fixture".into(),
    };
    assert_eq!(serde_json::to_value(observed).unwrap(), samples["observed"]);
    let balance = BalanceState::Ok {
        balance: 0.0,
        currency: "USD".into(),
        used: None,
    };
    assert_eq!(serde_json::to_value(balance).unwrap(), samples["balance"]);
}
