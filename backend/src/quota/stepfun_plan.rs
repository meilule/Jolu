//! StepFun Step Plan 官网网页会话（`Oasis-Token` 书签导入、自动续期与 5h / 周 / 积分额度查询）。
//!
//! 协议对照 Magpie `internal/provider/stepfun_plan.go`：
//! - `POST <platform>/passport/proto.api.passport.v1.PassportService/RefreshToken`
//! - `POST <platform>/api/step.openapi.devcenter.Dashboard/QueryStepPlanRateLimit`
//! - `POST <platform>/api/step.openapi.devcenter.Dashboard/GetStepPlanStatus`
//! - 国际站 `platform.stepfun.ai`（`oasis-appid: 20700`）、国内站 `platform.stepfun.com`（`oasis-appid: 10300`）。

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::Utc;
use serde_json::Value;

use crate::quota::plan_extras::{parse_num, parse_timestamp_iso, StoredExtras};
use crate::quota::{self, AccountMetadata, QuotaState, QuotaWindow};

fn site_for_base(base_url: &str) -> Option<&'static str> {
    let url = reqwest::Url::parse(base_url.trim()).ok()?;
    match url.host_str()?.to_ascii_lowercase().as_str() {
        "api.stepfun.com" => Some("com"),
        "api.stepfun.ai" => Some("ai"),
        _ => None,
    }
}

fn site_meta(site: &str) -> Option<(&'static str, &'static str)> {
    match site {
        "com" => Some(("https://platform.stepfun.com", "10300")),
        "ai" => Some(("https://platform.stepfun.ai", "20700")),
        _ => None,
    }
}

/// 供用户在 `platform.stepfun.com` / `platform.stepfun.ai` 登录页运行的书签脚本。
pub(crate) fn bookmarklet() -> String {
    let cfg = r#"{"https://platform.stepfun.ai":["ai","20700"],"https://platform.stepfun.com":["com","10300"]}"#;
    format!(
        "javascript:(async()=>{{const s={cfg}[location.origin];if(!s){{alert(\"请在 platform.stepfun.com 或 platform.stepfun.ai 页面点击\");return}}try{{let w=\"\";try{{w=localStorage.getItem(\"web_id\")||\"\"}}catch{{}}const r=await fetch(\"/passport/proto.api.passport.v1.PassportService/RefreshToken\",{{method:\"POST\",credentials:\"include\",body:\"{{}}\",headers:{{\"content-type\":\"application/json\",\"connect-protocol-version\":\"1\",\"oasis-appid\":s[1],\"oasis-platform\":\"web\",\"oasis-webid\":w}}}});const j=r.ok?await r.json():{{}},a=j.accessToken&&j.accessToken.raw,f=j.refreshToken&&j.refreshToken.raw;const c=a?JSON.parse(atob(a.split(\".\")[1].replace(/-/g,\"+\").replace(/_/g,\"/\"))):{{}};if(!c.activated||!f){{alert(\"请先在页面完成 StepFun 登录\");return}}const t=\"jolu-stepfun:\"+JSON.stringify({{site:s[0],access:a,refresh:f,webId:w}});try{{await navigator.clipboard.writeText(t);alert(\"已复制，回 Jolu 粘贴绑定\")}}catch{{prompt(\"复制这段并粘贴回 Jolu\",t)}}}}catch(e){{alert(String(e))}}}})()"
    )
}

fn decode_jwt_payload(token: &str) -> Option<Value> {
    let part = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(part.trim_end_matches('=')).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn jwt_id_string(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// 解析用户粘贴的 StepFun 书签结果（兼容 `jolu-stepfun:`、`magpie-stepfun:` 与原始 `Oasis-Token`）。
pub(crate) fn parse_paste(expected_site: &str, raw: &str) -> Result<StoredExtras, String> {
    let text = raw.trim();
    let (site, access, refresh, mut web_id) = if let Some(body) = text
        .strip_prefix("jolu-stepfun:")
        .or_else(|| text.strip_prefix("magpie-stepfun:"))
    {
        let obj: Value = serde_json::from_str(body).map_err(|_| "粘贴内容不是有效的 StepFun 会话数据，请重新复制")?;
        let site = obj.get("site").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if site != expected_site {
            return Err(format!("这是 {site} 站的登录会话，与当前连接的站点不一致"));
        }
        let access = obj.get("access").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let refresh = obj.get("refresh").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let web_id = obj.get("webId").and_then(Value::as_str).unwrap_or("").trim().to_string();
        (site, access, refresh, web_id)
    } else {
        let stripped = text
            .strip_prefix("Oasis-Token=")
            .unwrap_or(text)
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let (access, refresh) = stripped
            .split_once("...")
            .ok_or_else(|| "请粘贴书签脚本复制的完整内容，或 Oasis-Token 值（含 ... 分隔）".to_string())?;
        (expected_site.to_string(), access.trim().to_string(), refresh.trim().to_string(), String::new())
    };
    let access_claims = decode_jwt_payload(&access).ok_or("StepFun Access Token 格式无效")?;
    let activated = access_claims.get("activated").and_then(Value::as_bool).unwrap_or(false);
    let account = jwt_id_string(access_claims.get("oasis_id"))
        .filter(|_| activated)
        .ok_or("StepFun 页面尚未完成正式登录，请先登录后重试")?;
    let refresh_claims = decode_jwt_payload(&refresh).ok_or("StepFun Refresh Token 格式无效")?;
    if let Some(dev_id) = jwt_id_string(refresh_claims.get("device_id")) {
        web_id = dev_id;
    }
    if web_id.is_empty() {
        return Err("StepFun 会话缺少设备标识（web_id），请使用书签脚本重新复制".into());
    }
    Ok(StoredExtras::Stepfun { site, access, refresh, web_id, account })
}

fn call(
    client: &reqwest::blocking::Client,
    site: &str,
    access: &str,
    refresh: &str,
    web_id: &str,
    path: &str,
) -> Result<Value, QuotaState> {
    let Some((origin, app_id)) = site_meta(site) else {
        return Err(QuotaState::Failed { reason: "未知的 StepFun 站点".into() });
    };
    let resp = client
        .post(format!("{origin}{path}"))
        .header("Cookie", format!("Oasis-Token={access}...{refresh}"))
        .header("Content-Type", "application/json")
        .header("Connect-Protocol-Version", "1")
        .header("Oasis-Appid", app_id)
        .header("Oasis-Platform", "web")
        .header("Oasis-Webid", web_id)
        .body("{}")
        .send()
        .map_err(|e| {
            if e.is_timeout() {
                QuotaState::Failed { reason: "StepFun 套餐额度查询超时（15 秒）".into() }
            } else {
                QuotaState::Failed { reason: "StepFun 套餐额度查询失败，请检查网络后刷新".into() }
            }
        })?;
    let status = resp.status();
    if status.as_u16() == 401 {
        return Err(QuotaState::Unauthorized {
            reason: "StepFun 网页会话已失效，请在编辑连接里重新绑定".into(),
        });
    }
    let raw = resp.text().map_err(|_| QuotaState::Failed { reason: "读取 StepFun 响应失败".into() })?;
    if !status.is_success() {
        return Err(QuotaState::Failed { reason: format!("StepFun 套餐接口返回 HTTP {}", status.as_u16()) });
    }
    serde_json::from_str(&raw).map_err(|_| QuotaState::Failed { reason: "StepFun 套餐响应不是有效 JSON".into() })
}

fn rate(value: Option<&Value>) -> Option<f64> {
    let mut f = parse_num(value)?;
    if f > 1.0 {
        f /= 100.0;
    }
    Some(f.clamp(0.0, 1.0))
}

pub(crate) fn parse_windows(body: &Value) -> Vec<QuotaWindow> {
    let mut windows = Vec::new();
    let mut push_window = |key: &str, name: &str, left_val: Option<&Value>, reset_val: Option<&Value>, allow_resetless: bool| {
        let resets_at = parse_timestamp_iso(reset_val);
        if resets_at.is_none() && !allow_resetless {
            return;
        }
        let Some(left) = rate(left_val) else { return };
        windows.push(QuotaWindow {
            key: key.into(),
            window_name: name.into(),
            used_percent: Some(((1.0 - left) * 100.0).clamp(0.0, 100.0)),
            amount_text: None,
            remaining_text: None,
            resets_at,
        });
    };
    push_window("5h", "5 小时额度", body.get("five_hour_usage_left_rate"), body.get("five_hour_usage_reset_time"), false);
    push_window("7d", "周额度", body.get("weekly_usage_left_rate"), body.get("weekly_usage_reset_time"), false);
    let has_buckets = body
        .pointer("/plan_credit_rate_limit/credit_buckets")
        .and_then(Value::as_array)
        .is_some_and(|arr| !arr.is_empty());
    push_window(
        "credits",
        "套餐积分",
        body.pointer("/plan_credit_rate_limit/subscription_credit_left_rate"),
        body.pointer("/plan_credit_rate_limit/subscription_credit_reset_time"),
        has_buckets,
    );
    windows
}

pub(crate) fn parse_status(body: &Value) -> (Option<String>, Option<String>) {
    let Some(sub) = body.get("subscription") else { return (None, None) };
    let name = sub.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let expires_at = parse_timestamp_iso(sub.get("expired_at"));
    (name, expires_at)
}

/// 保存前验证 StepFun 粘贴的会话确实被官网接受。
pub(crate) fn verify_session(extras: &StoredExtras) -> Result<(), String> {
    let StoredExtras::Stepfun { site, access, refresh, web_id, .. } = extras else {
        return Err("凭据类型不是 StepFun 会话".into());
    };
    let client = quota::client()?;
    call(
        &client,
        site,
        access,
        refresh,
        web_id,
        "/api/step.openapi.devcenter.Dashboard/QueryStepPlanRateLimit",
    )
    .map(|_| ())
    .map_err(|state| match state {
        QuotaState::Unauthorized { reason } | QuotaState::Failed { reason } => reason,
        _ => "StepFun 会话验证失败".into(),
    })
}

fn renew(
    client: &reqwest::blocking::Client,
    site: &str,
    access: &str,
    refresh: &str,
    web_id: &str,
    account: &str,
) -> Result<(String, String), QuotaState> {
    let body = call(
        client,
        site,
        access,
        refresh,
        web_id,
        "/passport/proto.api.passport.v1.PassportService/RefreshToken",
    )?;
    let next_access = body
        .pointer("/accessToken/raw")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let claims = decode_jwt_payload(&next_access).ok_or_else(|| QuotaState::Unauthorized {
        reason: "StepFun 会话续期返回无效令牌，请重新绑定".into(),
    })?;
    let activated = claims.get("activated").and_then(Value::as_bool).unwrap_or(false);
    let next_account = jwt_id_string(claims.get("oasis_id")).unwrap_or_default();
    if !activated || next_account != account {
        return Err(QuotaState::Unauthorized {
            reason: "StepFun 网页会话已退出，请在编辑连接里重新绑定".into(),
        });
    }
    let next_refresh = body
        .pointer("/refreshToken/raw")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| refresh.to_string());
    Ok((next_access, next_refresh))
}

pub(crate) fn query(
    base_url: &str,
    mut access: String,
    mut refresh: String,
    web_id: String,
    account: String,
) -> (QuotaState, Option<StoredExtras>) {
    let Some(site) = site_for_base(base_url) else {
        return (QuotaState::Unsupported { reason: "该地址不是 StepFun 官方地址".into() }, None);
    };
    let client = match quota::client() {
        Ok(c) => c,
        Err(e) => return (QuotaState::Failed { reason: e }, None),
    };
    let mut rotated: Option<StoredExtras> = None;
    let exp = decode_jwt_payload(&access)
        .and_then(|c| c.get("exp").and_then(Value::as_i64))
        .unwrap_or(0);
    if exp - Utc::now().timestamp() <= 300 {
        match renew(&client, site, &access, &refresh, &web_id, &account) {
            Ok((a, r)) => {
                access = a;
                refresh = r;
                rotated = Some(StoredExtras::Stepfun {
                    site: site.to_string(),
                    access: access.clone(),
                    refresh: refresh.clone(),
                    web_id: web_id.clone(),
                    account: account.clone(),
                });
            }
            Err(state) => return (state, None),
        }
    }
    let rate_res = match call(
        &client,
        site,
        &access,
        &refresh,
        &web_id,
        "/api/step.openapi.devcenter.Dashboard/QueryStepPlanRateLimit",
    ) {
        Ok(v) => v,
        Err(QuotaState::Unauthorized { .. }) => {
            match renew(&client, site, &access, &refresh, &web_id, &account) {
                Ok((a, r)) => {
                    access = a;
                    refresh = r;
                    rotated = Some(StoredExtras::Stepfun {
                        site: site.to_string(),
                        access: access.clone(),
                        refresh: refresh.clone(),
                        web_id: web_id.clone(),
                        account: account.clone(),
                    });
                    match call(
                        &client,
                        site,
                        &access,
                        &refresh,
                        &web_id,
                        "/api/step.openapi.devcenter.Dashboard/QueryStepPlanRateLimit",
                    ) {
                        Ok(v) => v,
                        Err(state) => return (state, rotated),
                    }
                }
                Err(state) => return (state, None),
            }
        }
        Err(state) => return (state, rotated),
    };
    let windows = parse_windows(&rate_res);
    let (plan_name, expires_at) = call(
        &client,
        site,
        &access,
        &refresh,
        &web_id,
        "/api/step.openapi.devcenter.Dashboard/GetStepPlanStatus",
    )
    .ok()
    .map(|v| parse_status(&v))
    .unwrap_or((None, None));
    if windows.is_empty() && plan_name.is_none() {
        return (
            QuotaState::Unsupported { reason: "当前 StepFun 账号未开通 Step Plan 套餐".into() },
            rotated,
        );
    }
    let account_info = expires_at.map(|ends_at| AccountMetadata {
        subscription_status: "active",
        expires_at: Some(ends_at),
        subscription_source: "official_api",
        ..AccountMetadata::default()
    });
    (
        QuotaState::Ok {
            windows,
            plan: Some(plan_name.unwrap_or_else(|| "Step Plan".into())),
            account: account_info,
        },
        rotated,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stepfun_paste_and_windows_parse_accurately() {
        let mk_jwt = |payload: Value| {
            format!("eyJhbGciOiJIUzI1NiJ9.{}.sig", URL_SAFE_NO_PAD.encode(payload.to_string().as_bytes()))
        };
        let access = mk_jwt(json!({"activated": true, "oasis_id": 123456, "exp": 2000000000}));
        let refresh = mk_jwt(json!({"device_id": "web-dev-99"}));
        let paste = format!(
            "jolu-stepfun:{}",
            json!({"site": "com", "access": access, "refresh": refresh, "webId": ""})
        );
        let parsed = parse_paste("com", &paste).unwrap();
        match parsed {
            StoredExtras::Stepfun { site, web_id, account, .. } => {
                assert_eq!(site, "com");
                assert_eq!(web_id, "web-dev-99");
                assert_eq!(account, "123456");
            }
            _ => panic!("expected stepfun"),
        }
        assert!(parse_paste("ai", &paste).is_err());

        let ws = parse_windows(&json!({
            "five_hour_usage_left_rate": 0.6,
            "five_hour_usage_reset_time": "1790680000",
            "weekly_usage_left_rate": 0.9,
            "weekly_usage_reset_time": "1791200000",
            "plan_credit_rate_limit": {
                "subscription_credit_left_rate": 0.87,
                "subscription_credit_reset_time": 0,
                "credit_buckets": [{"id": "b1"}]
            }
        }));
        assert_eq!(ws.len(), 3);
        assert_eq!(ws[0].key, "5h");
        assert!((ws[0].used_percent.unwrap() - 40.0).abs() < 1e-6);
        assert_eq!(ws[1].key, "7d");
        assert_eq!(ws[2].key, "credits");
        assert!((ws[2].used_percent.unwrap() - 13.0).abs() < 1e-6);
    }
}
