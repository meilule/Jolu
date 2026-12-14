//! Antigravity 桌面端动态模型清单（`GET /v1/models?format=antigravity` 与 DirectBridge 同端点）。
//!
//! 参照 magpie `internal/gateway/antigravity_models.go` 与 CCS 实测约束：
//! - 桌面端 language server 最多接受 32 个条目（`ANTIGRAVITY_MENU_MAX`）；
//! - 桌面端按显示名结尾 `(Low)` / `(Medium)` / `(High)` / `(XHigh)` / `(Max)` 自动聚合成思考强度子菜单；
//! - 仅当模型具备 >= 2 个可用档位时展开多档，且优先保障当前默认模型（`defaultModelId`）的全部档位；
//! - 单条须满足 `maxTokens >= maxOutputTokens * 2` 且不含 `supportedMimeTypes`；
//! - 自动排除 `platform == "antigravity"` 的订阅源，避免桌面端经网关再打回本机 `agy acp` 形成死循环。

use serde_json::{json, Value};

use crate::agents::wiring::antigravity_desktop::{
    self, sanitize_model_entry, ANTIGRAVITY_MENU_MAX,
};
use crate::gateway::model_name;
use crate::gateway::models_dev::{self, CachedCatalog};

const LEVEL_ORDER: [(&str, &str); 5] = [
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "XHigh"),
    ("max", "Max"),
];

#[derive(Debug, Clone)]
pub(crate) struct CatalogInput {
    pub id: String,
    pub display_name: String,
    pub raw_model: String,
    pub platform: String,
    pub is_group: bool,
}

#[derive(Debug, Clone)]
struct EnrichedEntry {
    id: String,
    display_name: String,
    max_tokens: Option<i64>,
    max_output_tokens: Option<i64>,
    supports_images: bool,
    supports_thinking: bool,
    levels: Vec<(&'static str, &'static str)>,
}

/// 判断查询串是否请求 `format=antigravity`。
pub(crate) fn is_antigravity_format(query: Option<&str>) -> bool {
    let Some(q) = query else {
        return false;
    };
    q.split('&').any(|pair| {
        pair.split_once('=')
            .is_some_and(|(k, v)| k.eq_ignore_ascii_case("format") && v.eq_ignore_ascii_case("antigravity"))
    })
}

fn desktop_levels(efforts: &[String]) -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    for (key, label) in LEVEL_ORDER {
        if efforts.iter().any(|e| e.eq_ignore_ascii_case(key)) {
            out.push((key, label));
        }
    }
    if out.len() < 2 {
        out.clear();
    }
    out
}

fn current_desktop_start_base() -> Option<String> {
    let home = crate::creds::home()?;
    let path = antigravity_desktop::config_path(&home);
    let text = crate::steady::read_optional(&path).ok().flatten()?;
    if !antigravity_desktop::is_gateway_enabled(&text) {
        return None;
    }
    let model = antigravity_desktop::current_model(&text)?;
    let (base, _) = model_name::strip_markers_and_effort(&model);
    (!base.is_empty()).then_some(base)
}

fn enrich(items: &[CatalogInput], catalog: &CachedCatalog) -> Vec<EnrichedEntry> {
    let mut out = Vec::new();
    for item in items {
        // 排除本机 Antigravity 订阅反代源，防止桌面端 -> 网关 -> agy acp 死循环
        if !item.is_group && item.platform.eq_ignore_ascii_case("antigravity") {
            continue;
        }
        let (clean_raw, _) = model_name::strip_markers_and_effort(&item.raw_model);
        let lookup_key = if clean_raw.is_empty() {
            item.id.as_str()
        } else {
            clean_raw.as_str()
        };
        let meta = models_dev::lookup_meta(catalog, lookup_key);
        let (max_tokens, max_output_tokens, supports_images, supports_thinking, levels) =
            if let Some(m) = meta {
                let ctx = (m.context_window > 0).then_some(m.context_window);
                let out_tok = (m.max_output > 0).then_some(m.max_output);
                let img = m
                    .input_modalities
                    .iter()
                    .any(|x| x.eq_ignore_ascii_case("image"));
                let levels = if item.is_group || item.id.contains(':') {
                    Vec::new()
                } else {
                    desktop_levels(&m.efforts)
                };
                let thinks = m.reasoning.unwrap_or(false) || !levels.is_empty();
                (ctx, out_tok, img, thinks, levels)
            } else {
                (None, None, false, false, Vec::new())
            };
        out.push(EnrichedEntry {
            id: item.id.clone(),
            display_name: if item.display_name.trim().is_empty() {
                item.id.clone()
            } else {
                item.display_name.clone()
            },
            max_tokens,
            max_output_tokens,
            supports_images,
            supports_thinking,
            levels,
        });
    }
    out
}

/// 32 条目裁剪算法：优先保障默认模型及其全部档位，再依次覆盖其余模型与可用档位。
pub(crate) fn build_catalog_list(
    items: &[CatalogInput],
    start_base: Option<&str>,
    catalog: &CachedCatalog,
) -> Vec<Value> {
    let enriched = enrich(items, catalog);
    if enriched.is_empty() {
        return Vec::new();
    }

    let start_idx = start_base
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| enriched.iter().position(|e| e.id == s));
    let start_levels_len = start_idx
        .map(|i| enriched[i].levels.len())
        .unwrap_or(0);
    let extra_for_start = start_levels_len.saturating_sub(1);
    let max_models = ANTIGRAVITY_MENU_MAX.saturating_sub(extra_for_start).max(1);

    let mut chosen_indices: Vec<usize> = (0..enriched.len().min(max_models)).collect();
    if let Some(s) = start_idx {
        if !chosen_indices.contains(&s) {
            if let Some(last) = chosen_indices.last_mut() {
                *last = s;
            }
        }
    }

    let mut room = ANTIGRAVITY_MENU_MAX
        .saturating_sub(chosen_indices.len())
        .saturating_sub(extra_for_start);

    let mut list = Vec::with_capacity(ANTIGRAVITY_MENU_MAX);
    for idx in chosen_indices {
        let entry = &enriched[idx];
        let expand = if Some(idx) == start_idx {
            !entry.levels.is_empty()
        } else if !entry.levels.is_empty() && entry.levels.len() - 1 <= room {
            room -= entry.levels.len() - 1;
            true
        } else {
            false
        };
        if expand {
            for (level_key, level_label) in &entry.levels {
                if list.len() >= ANTIGRAVITY_MENU_MAX {
                    break;
                }
                list.push(sanitize_model_entry(
                    &format!("{}:{level_key}", entry.id),
                    &format!("{} ({level_label})", entry.display_name),
                    entry.max_tokens,
                    entry.max_output_tokens,
                    entry.supports_images,
                    true,
                ));
            }
        } else if list.len() < ANTIGRAVITY_MENU_MAX {
            list.push(sanitize_model_entry(
                &entry.id,
                &entry.display_name,
                entry.max_tokens,
                entry.max_output_tokens,
                entry.supports_images,
                entry.supports_thinking,
            ));
        }
    }
    list
}

/// Relay `GET /v1/models?format=antigravity` 响应体。
pub(crate) fn build_relay_catalog(data: &[Value]) -> Value {
    let inputs: Vec<CatalogInput> = data
        .iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?.trim().to_string();
            if id.is_empty() {
                return None;
            }
            let display_name = item
                .get("display_name")
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_string();
            let is_group = id.starts_with("group/");
            let raw_model = item
                .get("_model")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| {
                    id.split_once('/')
                        .map(|(_, m)| m.to_string())
                        .unwrap_or_else(|| id.clone())
                });
            let platform = item
                .get("_platform")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            Some(CatalogInput {
                id,
                display_name,
                raw_model,
                platform,
                is_group,
            })
        })
        .collect();
    let start = current_desktop_start_base();
    let catalog = models_dev::active_catalog();
    json!({ "list": build_catalog_list(&inputs, start.as_deref(), &catalog) })
}

/// DirectBridge `GET /direct/{agent}/v1/models?format=antigravity` 响应体。
pub(crate) fn build_direct_bridge_catalog(
    models: &[String],
    default_model: Option<&str>,
    platform: &str,
) -> Value {
    let inputs: Vec<CatalogInput> = models
        .iter()
        .filter(|m| !m.trim().is_empty())
        .map(|m| CatalogInput {
            id: m.clone(),
            display_name: m.clone(),
            raw_model: m.clone(),
            platform: platform.to_string(),
            is_group: false,
        })
        .collect();
    let start = default_model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| model_name::strip_markers_and_effort(s).0);
    let catalog = models_dev::active_catalog();
    json!({ "list": build_catalog_list(&inputs, start.as_deref(), &catalog) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::models_dev::ModelMeta;

    fn test_catalog() -> CachedCatalog {
        let mut models = std::collections::BTreeMap::new();
        models.insert(
            "claude-opus-5-5".into(),
            ModelMeta {
                context_window: 200_000,
                max_output: 32_000,
                reasoning: Some(true),
                efforts: vec!["low".into(), "medium".into(), "high".into(), "max".into()],
                input_modalities: vec!["text".into(), "image".into()],
                ..Default::default()
            },
        );
        models.insert(
            "deepseek-chat".into(),
            ModelMeta {
                context_window: 128_000,
                max_output: 8_192,
                reasoning: Some(false),
                ..Default::default()
            },
        );
        CachedCatalog {
            fetched_ms: 1,
            costs_from_builtin: false,
            models,
        }
    }

    #[test]
    fn antigravity_catalog_expands_efforts_filters_loopback_and_caps_at_32() {
        let cat = test_catalog();
        let mut items = vec![
            CatalogInput {
                id: "agy-sub/gemini-4-neon".into(),
                display_name: "Antigravity · gemini-4-neon".into(),
                raw_model: "gemini-4-neon".into(),
                platform: "antigravity".into(),
                is_group: false,
            },
            CatalogInput {
                id: "my-ds/deepseek-chat".into(),
                display_name: "DeepSeek · deepseek-chat".into(),
                raw_model: "deepseek-chat".into(),
                platform: "custom".into(),
                is_group: false,
            },
        ];
        for i in 0..35 {
            items.push(CatalogInput {
                id: format!("p/model-{i}"),
                display_name: format!("Model {i}"),
                raw_model: format!("model-{i}"),
                platform: "custom".into(),
                is_group: false,
            });
        }
        items.push(CatalogInput {
            id: "cc/claude-opus-5-5".into(),
            display_name: "Claude · opus-5-5".into(),
            raw_model: "claude-opus-5-5".into(),
            platform: "claude".into(),
            is_group: false,
        });

        let list = build_catalog_list(&items, Some("cc/claude-opus-5-5"), &cat);
        assert!(list.len() <= ANTIGRAVITY_MENU_MAX, "超过 32 上限: {}", list.len());
        // 排除 antigravity 订阅源防回环
        assert!(list.iter().all(|v| v["modelId"] != "agy-sub/gemini-4-neon"));
        // 默认模型在 35 之后仍被优先纳入并展开全部 4 个档位
        let opus_ids: Vec<&str> = list
            .iter()
            .filter_map(|v| v["modelId"].as_str())
            .filter(|id| id.starts_with("cc/claude-opus-5-5"))
            .collect();
        assert_eq!(
            opus_ids,
            vec![
                "cc/claude-opus-5-5:low",
                "cc/claude-opus-5-5:medium",
                "cc/claude-opus-5-5:high",
                "cc/claude-opus-5-5:max",
            ]
        );
        // 所有条目满足 maxTokens >= maxOutputTokens * 2 且不含 supportedMimeTypes
        for entry in &list {
            let max_t = entry["maxTokens"].as_i64().unwrap();
            let max_o = entry["maxOutputTokens"].as_i64().unwrap();
            assert!(max_t >= max_o * 2, "条目不合法: {entry}");
            assert!(entry.get("supportedMimeTypes").is_none());
        }
    }

    #[test]
    fn detects_format_query_case_insensitively() {
        assert!(is_antigravity_format(Some("format=antigravity")));
        assert!(is_antigravity_format(Some("foo=1&Format=AntiGravity&bar=2")));
        assert!(!is_antigravity_format(Some("format=openai")));
        assert!(!is_antigravity_format(None));
    }
}
