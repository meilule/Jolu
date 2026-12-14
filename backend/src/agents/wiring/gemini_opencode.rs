use std::path::PathBuf;
use super::files::{dotenv_get, wire_dotenv};
use super::is_gateway_value;

/// OpenCode：`opencode.json` 的 `provider` 段。JSON 往返保留全部字段。
pub(crate) fn opencode_wire(text: &str, base: &str, token: &str) -> Result<String, String> {
    let mut root: serde_json::Value = if text.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(text).map_err(|error| format!("opencode 配置不是有效 JSON：{error}"))?
    };
    let object = root.as_object_mut().ok_or("opencode 配置顶层不是对象")?;
    let providers = object.entry("provider").or_insert_with(|| serde_json::json!({}));
    let providers = providers.as_object_mut().ok_or("provider 段不是对象")?;
    providers.insert(
        "jolu".into(),
        serde_json::json!({
            "npm": "@ai-sdk/openai-compatible",
            "name": "Jolu 网关",
            "options": {"baseURL": base, "apiKey": token},
        }),
    );
    serde_json::to_string_pretty(&root).map_err(|error| format!("opencode 配置序列化失败：{error}"))
}

pub(crate) fn opencode_restore(text: &str, _saved: Option<&serde_json::Value>) -> Result<String, String> {
    let mut root: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("opencode 配置不是有效 JSON：{error}"))?;
    if let Some(providers) = root.get_mut("provider").and_then(|p| p.as_object_mut()) {
        providers.remove("jolu");
    }
    serde_json::to_string_pretty(&root).map_err(|error| format!("opencode 配置序列化失败：{error}"))
}

pub(crate) fn opencode_current_base(text: &str) -> Option<String> {
    let root: serde_json::Value = serde_json::from_str(text).ok()?;
    root.get("provider")?.get("jolu")?.get("options")?.get("baseURL")?.as_str().map(str::to_string)
}

pub(crate) fn opencode_current_token(text: &str) -> Option<String> {
    let root: serde_json::Value = serde_json::from_str(text).ok()?;
    root.get("provider")?.get("jolu")?.get("options")?.get("apiKey")?.as_str().map(str::to_string)
}

/// Gemini CLI：交互式按 `settings.json` 的 `security.auth.selectedType` 选鉴权。
/// 只写 base URL 对 Google 登录用户无效，所以这里做事务式接管：
/// `.env` 写地址 + 网关 Key，`settings.json` 临时把 selectedType 切成 `gemini-api-key`；
/// 断开时按快照逐项还原。OAuth 凭据文件本身不碰。
#[derive(Debug, Clone)]
pub(crate) struct GeminiPlan {
    pub(crate) env: String,
    pub(crate) settings: String,
    pub(crate) snapshot: serde_json::Value,
}

pub(crate) fn gemini_settings_path() -> Option<PathBuf> {
    Some(crate::creds::home()?.join(".gemini").join("settings.json"))
}

pub(crate) fn gemini_selected_type(settings_text: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(settings_text)
        .ok()?
        .pointer("/security/auth/selectedType")?
        .as_str()
        .map(str::to_string)
}

pub(crate) fn gemini_plan(env_text: &str, settings_text: &str, base: &str, token: &str) -> Result<GeminiPlan, String> {
    let mut env_saved = serde_json::Map::new();
    let token_is_ours = dotenv_get(env_text, "GEMINI_API_KEY").is_some_and(|t| t.trim().starts_with("jolu-"));
    for key in ["GOOGLE_GEMINI_BASE_URL", "GEMINI_API_KEY"] {
        if let Some(value) = dotenv_get(env_text, key).filter(|value| !super::gateway_written(value, token_is_ours)) {
            env_saved.insert(key.into(), serde_json::Value::String(value));
        }
    }
    let mut settings_saved = serde_json::Map::new();
    if let Some(selected) = gemini_selected_type(settings_text) {
        settings_saved.insert("selectedType".into(), serde_json::Value::String(selected));
    }
    // 即使原来什么都没有也要记快照：断开时才知道「这两个键是我们加的，要删掉」。
    let snapshot = serde_json::json!({
        "env": serde_json::Value::Object(env_saved),
        "settings": serde_json::Value::Object(settings_saved),
    });
    let env = wire_dotenv(
        &wire_dotenv(env_text, "GOOGLE_GEMINI_BASE_URL", Some(base)),
        "GEMINI_API_KEY",
        Some(token),
    );
    let mut settings: serde_json::Value = if settings_text.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(settings_text)
            .map_err(|error| format!("~/.gemini/settings.json 不是有效 JSON，未改动：{error}"))?
    };
    let object = settings.as_object_mut().ok_or("~/.gemini/settings.json 顶层不是对象，未改动")?;
    let security = object.entry("security").or_insert_with(|| serde_json::json!({}));
    let security = security
        .as_object_mut()
        .ok_or("~/.gemini/settings.json 的 security 段不是对象，未改动")?;
    let auth = security.entry("auth").or_insert_with(|| serde_json::json!({}));
    let auth = auth
        .as_object_mut()
        .ok_or("~/.gemini/settings.json 的 security.auth 段不是对象，未改动")?;
    auth.insert("selectedType".into(), serde_json::Value::String("gemini-api-key".into()));
    Ok(GeminiPlan {
        env,
        settings: serde_json::to_string_pretty(&settings).unwrap_or_else(|_| settings_text.to_string()),
        snapshot,
    })
}

/// 还原 `.env` 与 settings.json；旧版快照（只有 `value`）只还原地址，不碰 settings。
pub(crate) fn gemini_restore(env_text: &str, settings_text: &str, saved: Option<&serde_json::Value>) -> (String, String) {
    let legacy_base = saved.and_then(|s| s.get("value")).and_then(|v| v.as_str());
    let saved_env = saved.and_then(|s| s.get("env"));
    let saved_settings = saved.and_then(|s| s.get("settings"));
    let env = if let Some(env) = saved_env {
        let base = env.get("GOOGLE_GEMINI_BASE_URL").and_then(|v| v.as_str());
        let key = env.get("GEMINI_API_KEY").and_then(|v| v.as_str());
        let next = wire_dotenv(env_text, "GOOGLE_GEMINI_BASE_URL", base);
        wire_dotenv(&next, "GEMINI_API_KEY", key)
    } else {
        wire_dotenv(env_text, "GOOGLE_GEMINI_BASE_URL", legacy_base)
    };
    let settings = match saved_settings {
        Some(saved_settings) => {
            let mut settings: serde_json::Value = if settings_text.trim().is_empty() {
                serde_json::json!({})
            } else {
                match serde_json::from_str(settings_text) {
                    Ok(value) => value,
                    // 文件坏了就不写回，交给用户自己修
                    Err(_) => return (env, settings_text.to_string()),
                }
            };
            let selected = saved_settings.get("selectedType").and_then(|v| v.as_str());
            let auth = settings
                .pointer_mut("/security/auth")
                .and_then(|v| v.as_object_mut());
            if let Some(auth) = auth {
                match selected {
                    Some(value) => {
                        auth.insert("selectedType".into(), serde_json::Value::String(value.to_string()));
                    }
                    None => {
                        auth.remove("selectedType");
                    }
                }
            }
            serde_json::to_string_pretty(&settings).unwrap_or_else(|_| settings_text.to_string())
        }
        None => settings_text.to_string(),
    };
    (env, settings)
}

pub(crate) fn gemini_current_base(text: &str) -> Option<String> {
    dotenv_get(text, "GOOGLE_GEMINI_BASE_URL")
}

pub(crate) fn gemini_current_token(text: &str) -> Option<String> {
    dotenv_get(text, "GEMINI_API_KEY")
}

pub(crate) fn gemini_settings_text() -> Option<String> {
    crate::steady::read_to_string(gemini_settings_path()?).ok()
}

/// Direct 模式规整 OpenCode `baseURL`：
/// - 官方 (`None`) 时填官方默认值（`https://api.anthropic.com/v1` 或 `https://api.openai.com/v1`）；
/// - 第三方已带版本/兼容前缀（含 `/v1`、`/api/v3`、`/paas/v4` 等）保持不变；
/// - Anthropic 协议确保带 `/v1`（`@ai-sdk/anthropic` 会在此基础上拼 `/messages`）。
pub(crate) fn normalize_opencode_direct_base(protocol: &str, base: Option<&str>) -> String {
    let trimmed = base.map(str::trim).filter(|s| !s.is_empty()).map(|s| s.trim_end_matches('/'));
    let Some(raw) = trimmed else {
        return if protocol == "anthropic" {
            "https://api.anthropic.com/v1".into()
        } else {
            "https://api.openai.com/v1".into()
        };
    };
    if protocol == "anthropic" {
        if raw.to_ascii_lowercase().ends_with("/v1") {
            raw.to_string()
        } else {
            format!("{raw}/v1")
        }
    } else if crate::connections::base_has_version_prefix(raw, "openai") {
        raw.to_string()
    } else {
        format!("{raw}/v1")
    }
}

/// OpenCode 直连写入（叠加语义：只管 `provider.jolu` 与顶层 `model`）。
pub(crate) fn opencode_wire_direct(
    text: &str,
    protocol: &str,
    base: Option<&str>,
    token: &str,
    display_name: &str,
    models: &[String],
    selected_model: Option<&str>,
    prior_model: Option<&str>,
) -> Result<(String, Option<serde_json::Value>, Option<String>), String> {
    let mut root: serde_json::Value = if text.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(text).map_err(|error| format!("opencode 配置不是有效 JSON：{error}"))?
    };
    let object = root.as_object_mut().ok_or("opencode 配置顶层不是对象")?;
    let mut snap = serde_json::Map::new();
    snap.insert("had_provider".into(), serde_json::Value::Bool(object.contains_key("provider")));
    if let Some(prev_model) = object.get("model").and_then(|v| v.as_str()) {
        let is_ours = prev_model.starts_with("jolu/") || prior_model.is_some_and(|p| prev_model.trim() == p.trim());
        if !is_ours {
            snap.insert("model".into(), serde_json::Value::String(prev_model.to_string()));
        }
    }

    let chosen = selected_model
        .map(str::trim)
        .map(|mut s| {
            while let Some(rest) = s.strip_prefix("jolu/") {
                s = rest.trim();
            }
            s
        })
        .filter(|m| !m.is_empty())
        .or_else(|| models.iter().map(String::as_str).map(str::trim).find(|m| !m.is_empty()));
    let mut model_map = serde_json::Map::new();
    for m in models {
        let m = m.trim();
        if !m.is_empty() && !model_map.contains_key(m) {
            model_map.insert(m.to_string(), serde_json::json!({ "name": m }));
        }
    }
    if let Some(m) = chosen {
        model_map
            .entry(m.to_string())
            .or_insert_with(|| serde_json::json!({ "name": m }));
    }
    if model_map.is_empty() {
        model_map.insert("default".into(), serde_json::json!({ "name": "default" }));
    }

    let npm = if protocol == "anthropic" {
        "@ai-sdk/anthropic"
    } else {
        "@ai-sdk/openai-compatible"
    };
    let normalized_base = normalize_opencode_direct_base(protocol, base);
    let providers = object.entry("provider").or_insert_with(|| serde_json::json!({}));
    let providers = providers.as_object_mut().ok_or("provider 段不是对象")?;
    providers.insert(
        "jolu".into(),
        serde_json::json!({
            "npm": npm,
            "name": display_name,
            "options": { "baseURL": normalized_base, "apiKey": token },
            "models": serde_json::Value::Object(model_map),
        }),
    );
    let applied_model = chosen.map(|m| {
        let full = format!("jolu/{m}");
        object.insert("model".into(), serde_json::Value::String(full.clone()));
        full
    });
    let next = serde_json::to_string_pretty(&root).map_err(|error| format!("opencode 配置序列化失败：{error}"))?;
    Ok((next, Some(serde_json::Value::Object(snap)), applied_model))
}

pub(crate) fn opencode_restore_direct(
    text: &str,
    saved: Option<&serde_json::Value>,
    written_model: Option<&str>,
) -> Result<String, String> {
    let mut root: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("opencode 配置不是有效 JSON：{error}"))?;
    let Some(object) = root.as_object_mut() else {
        return Ok(text.to_string());
    };
    if let Some(providers) = object.get_mut("provider").and_then(|p| p.as_object_mut()) {
        providers.remove("jolu");
        if providers.is_empty() && saved.and_then(|s| s.get("had_provider")).and_then(|v| v.as_bool()) == Some(false) {
            object.remove("provider");
        }
    }
    let current_model = object.get("model").and_then(|v| v.as_str()).map(str::trim);
    let model_ours = current_model.is_none()
        || current_model.is_some_and(|m| m.starts_with("jolu/"))
        || written_model.is_some_and(|w| current_model == Some(w.trim()));
    if model_ours {
        match saved.and_then(|s| s.get("model")).and_then(|v| v.as_str()) {
            Some(orig) => {
                object.insert("model".into(), serde_json::Value::String(orig.to_string()));
            }
            None => {
                object.remove("model");
            }
        }
    }
    serde_json::to_string_pretty(&root).map_err(|error| format!("opencode 配置序列化失败：{error}"))
}

/// 规整 Gemini Direct `GOOGLE_GEMINI_BASE_URL`：官方 Google AI Studio（`generativelanguage.googleapis.com`）
/// 返回 `None`（移除环境变量走原生端点）；第三方中转剥离误带的 `/v1beta/openai` 或 `/v1beta`。
pub(crate) fn normalize_gemini_direct_base(base: Option<&str>) -> Option<String> {
    let raw = base.map(str::trim).filter(|s| !s.is_empty())?;
    if let Ok(url) = reqwest::Url::parse(raw) {
        if url
            .host_str()
            .is_some_and(|h| h.eq_ignore_ascii_case("generativelanguage.googleapis.com"))
        {
            return None;
        }
    }
    let mut trimmed = raw.trim_end_matches('/').to_string();
    for suffix in ["/v1beta/openai", "/v1beta"] {
        if trimmed.to_ascii_lowercase().ends_with(suffix) {
            trimmed.truncate(trimmed.len() - suffix.len());
            trimmed = trimmed.trim_end_matches('/').to_string();
            break;
        }
    }
    (!trimmed.is_empty()).then_some(trimmed)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn gemini_plan_direct(
    env_text: &str,
    settings_text: &str,
    base: Option<&str>,
    token: &str,
    model: Option<&str>,
    prior_base: Option<&str>,
    prior_token_hash: Option<&str>,
    prior_model: Option<&str>,
) -> Result<GeminiPlan, String> {
    let mut env_saved = serde_json::Map::new();
    let token_is_ours = dotenv_get(env_text, "GEMINI_API_KEY")
        .is_some_and(|t| t.trim().starts_with("jolu-") || prior_token_hash.is_some_and(|h| crate::agents::wiring::store::token_fingerprint(t.trim()) == h));
    for key in ["GOOGLE_GEMINI_BASE_URL", "GEMINI_API_KEY", "GEMINI_MODEL"] {
        if let Some(value) = dotenv_get(env_text, key) {
            let matches_prior = match key {
                "GEMINI_API_KEY" => prior_token_hash.is_some_and(|h| crate::agents::wiring::store::token_fingerprint(value.trim()) == h),
                "GOOGLE_GEMINI_BASE_URL" => prior_base.map(str::trim).filter(|b| !b.is_empty()).is_some_and(|b| value.trim().trim_end_matches('/') == b.trim_end_matches('/')),
                "GEMINI_MODEL" => prior_model.map(str::trim).filter(|m| !m.is_empty()).is_some_and(|m| value.trim() == m),
                _ => false,
            };
            if !super::gateway_written(&value, token_is_ours) && !matches_prior {
                env_saved.insert(key.into(), serde_json::Value::String(value));
            }
        }
    }
    let mut settings_saved = serde_json::Map::new();
    if let Some(selected) = gemini_selected_type(settings_text) {
        settings_saved.insert("selectedType".into(), serde_json::Value::String(selected));
    }
    let snapshot = serde_json::json!({
        "env": serde_json::Value::Object(env_saved),
        "settings": serde_json::Value::Object(settings_saved),
    });
    let effective_base = normalize_gemini_direct_base(base);
    let mut env = wire_dotenv(
        &wire_dotenv(env_text, "GOOGLE_GEMINI_BASE_URL", effective_base.as_deref()),
        "GEMINI_API_KEY",
        Some(token),
    );
    if let Some(m) = model.map(str::trim).filter(|m| !m.is_empty()) {
        env = wire_dotenv(&env, "GEMINI_MODEL", Some(m));
    }
    let mut settings: serde_json::Value = if settings_text.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(settings_text)
            .map_err(|error| format!("~/.gemini/settings.json 不是有效 JSON，未改动：{error}"))?
    };
    let object = settings.as_object_mut().ok_or("~/.gemini/settings.json 顶层不是对象，未改动")?;
    let security = object.entry("security").or_insert_with(|| serde_json::json!({}));
    let security = security.as_object_mut().ok_or("~/.gemini/settings.json 的 security 段不是对象，未改动")?;
    let auth = security.entry("auth").or_insert_with(|| serde_json::json!({}));
    let auth = auth.as_object_mut().ok_or("~/.gemini/settings.json 的 security.auth 段不是对象，未改动")?;
    auth.insert("selectedType".into(), serde_json::Value::String("gemini-api-key".into()));
    Ok(GeminiPlan {
        env,
        settings: serde_json::to_string_pretty(&settings).unwrap_or_else(|_| settings_text.to_string()),
        snapshot,
    })
}

pub(crate) fn gemini_restore_direct(
    env_text: &str,
    settings_text: &str,
    saved: Option<&serde_json::Value>,
    prior_base: Option<&str>,
    prior_token_hash: Option<&str>,
    prior_model: Option<&str>,
) -> (String, String) {
    let saved_env = saved.and_then(|s| s.get("env"));
    let mut env = env_text.to_string();

    let cur_key = dotenv_get(&env, "GEMINI_API_KEY");
    let key_ours = cur_key.as_deref().is_none_or(|k| {
        k.trim().starts_with("jolu-")
            || prior_token_hash.is_some_and(|h| crate::agents::wiring::store::token_fingerprint(k.trim()) == h)
    });
    if key_ours {
        let orig_key = saved_env.and_then(|e| e.get("GEMINI_API_KEY")).and_then(|v| v.as_str());
        env = wire_dotenv(&env, "GEMINI_API_KEY", orig_key);
    }

    let cur_base = dotenv_get(&env, "GOOGLE_GEMINI_BASE_URL");
    let base_ours = cur_base.as_deref().is_none_or(|b| {
        is_gateway_value(b)
            || prior_base
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .is_some_and(|p| b.trim().trim_end_matches('/') == p.trim_end_matches('/'))
    });
    if base_ours {
        let orig_base = saved_env.and_then(|e| e.get("GOOGLE_GEMINI_BASE_URL")).and_then(|v| v.as_str());
        env = wire_dotenv(&env, "GOOGLE_GEMINI_BASE_URL", orig_base);
    }

    if let Some(written_m) = prior_model.map(str::trim).filter(|m| !m.is_empty()) {
        let cur_m = dotenv_get(&env, "GEMINI_MODEL");
        if cur_m.as_deref().is_none_or(|m| m.trim() == written_m) {
            let orig_m = saved_env.and_then(|e| e.get("GEMINI_MODEL")).and_then(|v| v.as_str());
            env = wire_dotenv(&env, "GEMINI_MODEL", orig_m);
        }
    }

    let (_, settings) = gemini_restore(env_text, settings_text, saved);
    (env, settings)
}
