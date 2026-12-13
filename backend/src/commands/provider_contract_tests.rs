use super::*;

#[test]
fn connection_dto_and_add_input_preserve_wire_nulls_and_defaults() {
    let samples: serde_json::Value = serde_json::from_str(include_str!(
        "../../../scripts/dev/fixtures/provider-dtos.json"
    ))
    .unwrap();
    let input: AddConnectionInput =
        serde_json::from_value(samples["newConnection"].clone()).unwrap();
    assert_eq!(input.inner.platform, "claude");
    assert!(input.inner.secret.is_none());
    assert!(input.inner.edition.is_none());
    assert!(input.inner.effort.is_none());
    assert_eq!(input.serve, Some(false));
    assert!(input.models.is_none());
    let dto = connections::ConnectionDto {
        edition: None,
        account_email: None,
        service: None,
        id: "fixture".into(),
        platform: "claude".into(),
        kind: "api".into(),
        name: "Fixture".into(),
        label: String::new(),
        start_channel: None,
        masked: "****".into(),
        status: "connected".into(),
        last_sync_text: None,
        base_url: None,
        model: None,
        effort: None,
        context_1m: None,
        protocol: None,
        serve_enabled: false,
        slug: None,
        pool_slug: None,
        pool_rank: 0,
        auto_checkin: true,
        unredacted: false,
        billing_mode: "auto".into(),
        price_multiplier: 1.0,
        budget_daily_usd: None,
        budget_monthly_usd: None,
        budget_action: "alert".into(),
        has_quota_extras: false,
        quota_extras_hint: None,
    };
    assert_eq!(serde_json::to_value(dto).unwrap(), samples["connection"]);
}
