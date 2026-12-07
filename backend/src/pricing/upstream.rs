//! 上游价目自动探测与同步（new-api / one-api `/api/pricing` 与 OpenRouter `/v1/models`）。
//!
//! 纪律：
//! - 全程只读 GET、10 秒超时、禁止跟随重定向；
//! - `GET {root}/api/pricing` 与 OpenRouter `/api/v1/models` 为公开端点，不携带用户 API Key；
//! - 仅在探测不到公开价目接口时，按用户配置的同源 `/v1/models` 检查响应中是否自带 `pricing` 字段；
//! - 同步结果写入该连接的专属到手价（`pricing_overrides`），同时保留折扣系数换算能力。

use crate::pricing::store::{self, PricingOverride};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

const COMPAT_ROOT_SUFFIXES: &[&str] = &[
    "/api/claudecode",
    "/api/anthropic",
    "/apps/anthropic",
    "/api/coding",
    "/v1beta/openai",
    "/v1beta",
    "/claudecode",
    "/anthropic",
    "/step_plan",
    "/coding",
    "/claude",
    "/openai",
    "/v1",
];

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct UpstreamPricingGroup {
    pub name: String,
    pub ratio: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedModelPrice {
    pub model_id: String,
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: Option<f64>,
    pub cache_write_1h: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct ParsedUpstreamPricing {
    pub source: String,
    pub group_used: Option<String>,
    pub group_ratio: Option<f64>,
    pub available_groups: Vec<UpstreamPricingGroup>,
    pub entries: Vec<ParsedModelPrice>,
    pub skipped_per_call: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpstreamPricingSyncResult {
    pub source: String,
    pub group_used: Option<String>,
    pub group_ratio: Option<f64>,
    pub available_groups: Vec<UpstreamPricingGroup>,
    pub synced: usize,
    pub skipped_per_call: usize,
    pub discount_applied: f64,
    pub note: String,
}

fn round6(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

fn num(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()))
        .filter(|n| n.is_finite())
}

pub(crate) fn gateway_root(base_url: &str) -> Result<String, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let parsed = reqwest::Url::parse(trimmed).map_err(|_| "网关地址格式无效".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("网关地址必须使用 HTTP 或 HTTPS".into());
    }
    let mut cur = trimmed.to_string();
    loop {
        let lower = cur.to_ascii_lowercase();
        let mut stripped = false;
        for suffix in COMPAT_ROOT_SUFFIXES {
            if lower.ends_with(suffix) {
                cur = cur[..cur.len() - suffix.len()].trim_end_matches('/').to_string();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    Ok(cur)
}

/// 解析 new-api / one-api / veloera 公开接口 `GET {root}/api/pricing`。
/// 约定：`model_ratio = 1.0` 对应 `$2 / 1M` 输入，输出单价 = `输入 × completion_ratio`。
pub fn parse_new_api_pricing(body: &Value, requested_group: Option<&str>) -> Option<ParsedUpstreamPricing> {
    if body.get("success").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let items = body.get("data").and_then(Value::as_array)?;
    let mut group_map: HashMap<String, f64> = HashMap::new();
    if let Some(obj) = body.get("group_ratio").and_then(Value::as_object) {
        for (name, val) in obj {
            if let Some(ratio) = num(Some(val)).filter(|r| *r > 0.0 && *r <= 1000.0) {
                group_map.insert(name.clone(), ratio);
            }
        }
    }
    let mut available_groups: Vec<UpstreamPricingGroup> = group_map
        .iter()
        .map(|(name, ratio)| UpstreamPricingGroup { name: name.clone(), ratio: *ratio })
        .collect();
    available_groups.sort_by(|a, b| {
        (a.name != "default", &a.name).cmp(&(b.name != "default", &b.name))
    });

    let group_used = requested_group
        .map(str::trim)
        .filter(|g| !g.is_empty() && group_map.contains_key(*g))
        .map(str::to_string)
        .or_else(|| group_map.contains_key("default").then(|| "default".to_string()))
        .or_else(|| available_groups.first().map(|g| g.name.clone()));
    let group_ratio = group_used.as_ref().and_then(|g| group_map.get(g).copied());
    let mult = group_ratio.unwrap_or(1.0);

    let mut entries = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut skipped_per_call = 0usize;

    for item in items {
        let Some(model_name) = item.get("model_name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if let Some(selected) = group_used.as_deref() {
            if let Some(groups) = item.get("enable_groups").and_then(Value::as_array) {
                let enabled: Vec<&str> = groups.iter().filter_map(Value::as_str).collect();
                if !enabled.is_empty() && !enabled.contains(&selected) {
                    continue;
                }
            }
        }
        if item.get("quota_type").and_then(Value::as_i64) == Some(1) {
            skipped_per_call += 1;
            continue;
        }
        let Some(model_ratio) = num(item.get("model_ratio")).filter(|r| *r >= 0.0) else {
            continue;
        };
        let completion_ratio = num(item.get("completion_ratio")).filter(|r| *r > 0.0).unwrap_or(1.0);
        let input = round6(model_ratio * 2.0 * mult);
        let output = round6(input * completion_ratio);
        let cache_read = num(item.get("cache_ratio"))
            .filter(|r| *r >= 0.0)
            .map(|r| round6(input * r))
            .unwrap_or(0.0);
        let cache_write = num(
            item.get("create_cache_ratio")
                .or_else(|| item.get("cache_creation_ratio"))
                .or_else(|| item.get("cache_write_ratio")),
        )
        .filter(|r| *r >= 0.0)
        .map(|r| round6(input * r));
        let cache_write_1h = num(
            item.get("create_cache_ratio_1h")
                .or_else(|| item.get("cache_creation_ratio_1h"))
                .or_else(|| item.get("cache_write_1h_ratio")),
        )
        .filter(|r| *r >= 0.0)
        .map(|r| round6(input * r));
        let key = model_name.to_ascii_lowercase();
        if seen.insert(key) {
            entries.push(ParsedModelPrice {
                model_id: model_name.to_string(),
                input,
                output,
                cache_read,
                cache_write,
                cache_write_1h,
            });
        }
    }

    if entries.is_empty() && skipped_per_call == 0 {
        return None;
    }
    Some(ParsedUpstreamPricing {
        source: "new-api".into(),
        group_used,
        group_ratio,
        available_groups,
        entries,
        skipped_per_call,
    })
}

/// 解析 OpenRouter 等在 `/v1/models` 中直接内嵌 `pricing.{prompt,completion}`（单位 $/token）的响应。
pub fn parse_openrouter_models_pricing(body: &Value) -> Option<ParsedUpstreamPricing> {
    let items = body.get("data").and_then(Value::as_array)?;
    let mut entries = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for item in items {
        let Some(id) = item.get("id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(pricing) = item.get("pricing").filter(|p| p.is_object()) else {
            continue;
        };
        // OpenRouter 对动态路由模型返回 "-1"，须过滤非负。
        let Some(prompt) = num(pricing.get("prompt")).filter(|v| *v >= 0.0) else { continue };
        let Some(completion) = num(pricing.get("completion")).filter(|v| *v >= 0.0) else { continue };
        let cache_read = num(pricing.get("input_cache_read"))
            .filter(|v| *v >= 0.0)
            .map(|v| round6(v * 1_000_000.0))
            .unwrap_or(0.0);
        let cache_write = num(pricing.get("input_cache_write"))
            .filter(|v| *v >= 0.0)
            .map(|v| round6(v * 1_000_000.0));
        let cache_write_1h = num(pricing.get("input_cache_write_1h"))
            .filter(|v| *v >= 0.0)
            .map(|v| round6(v * 1_000_000.0));
        let key = id.to_ascii_lowercase();
        if seen.insert(key) {
            entries.push(ParsedModelPrice {
                model_id: id.to_string(),
                input: round6(prompt * 1_000_000.0),
                output: round6(completion * 1_000_000.0),
                cache_read,
                cache_write,
                cache_write_1h,
            });
        }
    }
    if entries.is_empty() {
        return None;
    }
    Some(ParsedUpstreamPricing {
        source: "openrouter".into(),
        group_used: None,
        group_ratio: None,
        available_groups: Vec::new(),
        entries,
        skipped_per_call: 0,
    })
}

fn http_client() -> Result<reqwest::blocking::Client, String> {
    crate::net::blocking_builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| format!("无法创建价目探测客户端：{}", e.without_url()))
}

pub fn fetch_upstream_pricing(
    base_url: &str,
    secret: Option<&str>,
    requested_group: Option<&str>,
) -> Result<ParsedUpstreamPricing, String> {
    let root = gateway_root(base_url)?;
    let parsed_url = reqwest::Url::parse(base_url.trim()).map_err(|_| "网关地址格式无效".to_string())?;
    let host = parsed_url.host_str().unwrap_or_default().to_ascii_lowercase();
    let client = http_client()?;

    // 1. OpenRouter 公开模型清单自带逐模型单价，无需携带 Key。
    if host == "openrouter.ai" {
        let resp = client
            .get("https://openrouter.ai/api/v1/models")
            .header("Accept", "application/json")
            .send()
            .map_err(|e| format!("请求 OpenRouter 价目失败：{}", e.without_url()))?;
        if resp.status().is_success() {
            if let Ok(body) = resp.json::<Value>() {
                if let Some(parsed) = parse_openrouter_models_pricing(&body) {
                    return Ok(parsed);
                }
            }
        }
        return Err("未能从 OpenRouter 读取到模型价目".into());
    }

    // 2. new-api / one-api / veloera 公开价目接口（不附带用户 API Key）。
    let pricing_url = format!("{root}/api/pricing");
    if let Ok(resp) = client.get(&pricing_url).header("Accept", "application/json").send() {
        if resp.status().is_success() {
            if let Ok(body) = resp.json::<Value>() {
                if let Some(parsed) = parse_new_api_pricing(&body, requested_group) {
                    return Ok(parsed);
                }
            }
        }
    }

    // 3. 兜底：探测同源 `/v1/models` 是否内嵌 OpenRouter 风格 `pricing` 字段。
    let models_url = format!("{root}/v1/models");
    let mut req = client.get(&models_url).header("Accept", "application/json");
    if let Some(key) = secret.map(str::trim).filter(|s| !s.is_empty()) {
        req = req.bearer_auth(key);
    }
    if let Ok(resp) = req.send() {
        if resp.status().is_success() {
            if let Ok(body) = resp.json::<Value>() {
                if let Some(parsed) = parse_openrouter_models_pricing(&body) {
                    return Ok(parsed);
                }
            }
        }
    }

    Err("该站点未公开价目接口（当前自动同步支持公开 /api/pricing 的 new-api / one-api 中转站与 OpenRouter）".into())
}

pub fn apply_synced_pricing(
    conn: &Connection,
    connection_id: &str,
    parsed: &ParsedUpstreamPricing,
    cached_models: &[String],
    discount: f64,
) -> Result<UpstreamPricingSyncResult, String> {
    if !discount.is_finite() || !(0.0..=1000.0).contains(&discount) {
        return Err("折算倍率须在 0 到 1000 之间".into());
    }
    let cached_set: HashSet<String> = cached_models
        .iter()
        .map(|m| m.trim().to_ascii_lowercase())
        .filter(|m| !m.is_empty())
        .collect();
    let matched: Vec<&ParsedModelPrice> = if cached_set.is_empty() {
        Vec::new()
    } else {
        parsed
            .entries
            .iter()
            .filter(|e| cached_set.contains(&e.model_id.to_ascii_lowercase()))
            .collect()
    };
    let chosen: Vec<&ParsedModelPrice> = if !matched.is_empty() {
        matched
    } else {
        parsed.entries.iter().take(300).collect()
    };
    if chosen.is_empty() {
        return Err(if parsed.skipped_per_call > 0 {
            format!("该站点返回了 {} 个按次计费模型，暂不支持自动换算为百万 Token 单价", parsed.skipped_per_call)
        } else {
            "未解析到可写入的按量模型价格".into()
        });
    }

    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let mut synced = 0usize;
    for entry in chosen {
        let item = PricingOverride {
            scope: connection_id.to_string(),
            model_id: entry.model_id.clone(),
            display_name: entry.model_id.clone(),
            input: round6(entry.input * discount),
            output: round6(entry.output * discount),
            cache_read: round6(entry.cache_read * discount),
            cache_write: entry.cache_write.map(|v| round6(v * discount)),
            cache_write_1h: entry.cache_write_1h.map(|v| round6(v * discount)),
            long_ctx_threshold: None,
            long_ctx_input: None,
            long_ctx_output: None,
            long_ctx_cache_read: None,
            long_ctx_cache_write: None,
            disabled: false,
            updated_ms: 0,
        };
        store::upsert_override(&tx, item)?;
        synced += 1;
    }
    tx.commit().map_err(|e| e.to_string())?;

    let mut parts = vec![format!("已从 {} 同步 {} 个模型到手价", parsed.source, synced)];
    if let (Some(group), Some(ratio)) = (parsed.group_used.as_deref(), parsed.group_ratio) {
        parts.push(format!("分组 {group}（{ratio}×）"));
    }
    if (discount - 1.0).abs() > 1e-6 {
        parts.push(format!("已叠加充值折扣 {discount}×"));
    }
    if parsed.skipped_per_call > 0 {
        parts.push(format!("跳过 {} 个按次计费模型", parsed.skipped_per_call));
    }

    Ok(UpstreamPricingSyncResult {
        source: parsed.source.clone(),
        group_used: parsed.group_used.clone(),
        group_ratio: parsed.group_ratio,
        available_groups: parsed.available_groups.clone(),
        synced,
        skipped_per_call: parsed.skipped_per_call,
        discount_applied: discount,
        note: parts.join(" · "),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn gateway_root_strips_nested_compat_suffixes() {
        assert_eq!(gateway_root("https://relay.test/api/anthropic/v1").unwrap(), "https://relay.test");
        assert_eq!(gateway_root("https://relay.test/proxy/v1").unwrap(), "https://relay.test/proxy");
        assert_eq!(gateway_root("https://relay.test/coding").unwrap(), "https://relay.test");
    }

    #[test]
    fn new_api_pricing_applies_group_ratio_and_skips_per_call_models() {
        let body = json!({
            "success": true,
            "group_ratio": { "default": 1.0, "vip": 0.5 },
            "data": [
                {
                    "model_name": "claude-sonnet-4-5",
                    "quota_type": 0,
                    "model_ratio": 1.5,
                    "completion_ratio": 5.0,
                    "cache_ratio": 0.1,
                    "create_cache_ratio": 1.25,
                    "create_cache_ratio_1h": 2.0,
                    "enable_groups": ["default", "vip"]
                },
                {
                    "model_name": "vip-only-model",
                    "quota_type": 0,
                    "model_ratio": 2.0,
                    "completion_ratio": 3.0,
                    "enable_groups": ["vip"]
                },
                {
                    "model_name": "midjourney-v6",
                    "quota_type": 1,
                    "model_price": 0.2
                }
            ]
        });

        let def = parse_new_api_pricing(&body, None).unwrap();
        assert_eq!(def.group_used.as_deref(), Some("default"));
        assert_eq!(def.skipped_per_call, 1);
        assert_eq!(def.entries.len(), 1);
        assert_eq!(def.entries[0].input, 3.0);
        assert_eq!(def.entries[0].output, 15.0);
        assert_eq!(def.entries[0].cache_read, 0.3);
        assert_eq!(def.entries[0].cache_write, Some(3.75));
        assert_eq!(def.entries[0].cache_write_1h, Some(6.0));

        let vip = parse_new_api_pricing(&body, Some("vip")).unwrap();
        assert_eq!(vip.group_used.as_deref(), Some("vip"));
        assert_eq!(vip.entries.len(), 2);
        assert_eq!(vip.entries[0].input, 1.5);
        assert_eq!(vip.entries[0].output, 7.5);
        assert_eq!(vip.entries[0].cache_write, Some(1.875));
        assert_eq!(vip.entries[0].cache_write_1h, Some(3.0));
        assert_eq!(vip.entries[1].cache_write, None);
    }

    #[test]
    fn openrouter_pricing_converts_per_token_usd_to_per_million_and_skips_negative() {
        let body = json!({
            "data": [
                {
                    "id": "anthropic/claude-sonnet-4.5",
                    "pricing": { "prompt": "0.000003", "completion": "0.000015", "input_cache_read": "0.0000003", "input_cache_write": "0.00000375", "input_cache_write_1h": "0.000006" }
                },
                {
                    "id": "openrouter/auto",
                    "pricing": { "prompt": "-1", "completion": "-1", "input_cache_write": "-1" }
                }
            ]
        });
        let parsed = parse_openrouter_models_pricing(&body).unwrap();
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.entries[0].input, 3.0);
        assert_eq!(parsed.entries[0].output, 15.0);
        assert_eq!(parsed.entries[0].cache_read, 0.3);
        assert_eq!(parsed.entries[0].cache_write, Some(3.75));
        assert_eq!(parsed.entries[0].cache_write_1h, Some(6.0));
    }

    #[test]
    fn apply_synced_pricing_filters_by_cached_models_and_applies_discount() {
        let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        let parsed = ParsedUpstreamPricing {
            source: "new-api".into(),
            group_used: Some("default".into()),
            group_ratio: Some(1.0),
            available_groups: vec![UpstreamPricingGroup { name: "default".into(), ratio: 1.0 }],
            entries: vec![
                ParsedModelPrice {
                    model_id: "claude-sonnet-4-5".into(),
                    input: 3.0,
                    output: 15.0,
                    cache_read: 0.3,
                    cache_write: Some(3.75),
                    cache_write_1h: Some(6.0),
                },
                ParsedModelPrice {
                    model_id: "unused-model".into(),
                    input: 10.0,
                    output: 30.0,
                    cache_read: 0.0,
                    cache_write: None,
                    cache_write_1h: None,
                },
            ],
            skipped_per_call: 0,
        };
        let res = apply_synced_pricing(&conn, "conn-1", &parsed, &["claude-sonnet-4-5".into()], 0.2).unwrap();
        assert_eq!(res.synced, 1);
        let saved = store::list_overrides(&conn).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].model_id, "claude-sonnet-4-5");
        assert_eq!(saved[0].input, 0.6);
        assert_eq!(saved[0].output, 3.0);
        assert_eq!(saved[0].cache_read, 0.06);
        assert_eq!(saved[0].cache_write, Some(0.75));
        assert_eq!(saved[0].cache_write_1h, Some(1.2));
    }
}
