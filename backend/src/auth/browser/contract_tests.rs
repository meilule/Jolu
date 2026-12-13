use super::*;

#[test]
fn browser_status_preserves_explicit_nulls() {
    let samples: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../scripts/dev/fixtures/provider-dtos.json"
    ))
    .unwrap();
    let status = Status {
        state: "waiting",
        detection: None,
        message: None,
        login_url: None,
    };
    assert_eq!(serde_json::to_value(status).unwrap(), samples["status"]);
}
