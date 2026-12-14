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
        supported_protocols: Vec::new(),
        protocol_urls: std::collections::HashMap::new(),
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

#[test]
fn add_connection_input_flatten_accepts_multi_protocol_fields() {
    let payload = serde_json::json!({
        "platform": "custom",
        "kind": "api",
        "name": "中转站",
        "secret": "sk-test-1234",
        "base_url": "https://relay.example.com/v1",
        "model": "gpt-5",
        "protocol": "openai",
        "supported_protocols": ["openai", "openai_responses", "anthropic", "gemini"],
        "protocol_urls": {
            "anthropic": "https://relay.example.com/anthropic",
            "gemini": "https://relay.example.com/gemini/v1beta"
        },
        "serve": true,
        "models": ["gpt-5", "claude-sonnet-4-5"]
    });
    let input: AddConnectionInput = serde_json::from_value(payload).unwrap();
    assert_eq!(input.inner.protocol.as_deref(), Some("openai"));
    assert_eq!(
        input.inner.supported_protocols.as_deref(),
        Some(&[
            "openai".to_string(),
            "openai_responses".to_string(),
            "anthropic".to_string(),
            "gemini".to_string(),
        ][..])
    );
    assert_eq!(
        input.inner.protocol_urls.as_ref().and_then(|m| m.get("anthropic")).map(String::as_str),
        Some("https://relay.example.com/anthropic")
    );
    assert_eq!(input.serve, Some(true));
}
