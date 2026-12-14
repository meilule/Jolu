use super::files::prune_empty_table;
use super::is_gateway_value;

pub(crate) const CODEX_PROVIDER: &str = "jolu-gateway";

/// Codex 有两种接法：
/// - 已登录 ChatGPT（`auth.json` 有 tokens）：保留内置 openai provider，只写顶层
///   `openai_base_url = <base>/backend-api/codex`，OAuth 头原样发到网关。
/// - 未登录 ChatGPT：写自定义 provider + `experimental_bearer_token`。
///
/// `wire_api` 必须是 `responses`：当前 Codex 只接受这个值，写 `chat` 会让它拒绝加载整份配置。
pub(crate) fn codex_wire(
    text: &str,
    base: &str,
    provider: &str,
    oauth: bool,
    token: Option<&str>,
) -> Result<String, String> {
    let mut document = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|error| format!("config.toml 格式无效：{error}"))?;
    if oauth {
        // 内置 provider 优先：删掉 Jolu 自己的 provider 段与 model_provider 覆盖。
        if let Some(providers) = document.get_mut("model_providers").and_then(|p| p.as_table_mut()) {
            providers.remove(provider);
        }
        document.remove("model_provider");
        document["openai_base_url"] = toml_edit::value(format!("{base}/backend-api/codex"));
        return Ok(document.to_string());
    }
    if !document.contains_key("model_providers") {
        document["model_providers"] = toml_edit::Item::Table(toml_edit::Table::new());
    }
    let providers = document["model_providers"]
        .as_table_mut()
        .ok_or("config.toml 的 model_providers 不是表")?;
    let mut entry = toml_edit::Table::new();
    entry["name"] = toml_edit::value(provider);
    entry["base_url"] = toml_edit::value(base);
    entry["wire_api"] = toml_edit::value("responses");
    if let Some(token) = token {
        entry["experimental_bearer_token"] = toml_edit::value(token);
    }
    providers[provider] = toml_edit::Item::Table(entry);
    document["model_provider"] = toml_edit::value(provider);
    Ok(document.to_string())
}

/// 还原 Codex：删掉 Jolu 建的 provider 段，恢复 `openai_base_url` 与原 `model_provider`。
/// 外部改过的值不动（当前 provider 是别人的、current base 不是网关地址时跳过对应字段）。
pub(crate) fn codex_restore(text: &str, saved: Option<&serde_json::Value>, provider: &str) -> Result<String, String> {
    let mut document = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|error| format!("config.toml 格式无效：{error}"))?;
    let current_provider = codex_current_provider(text);
    let current_base = document.get("openai_base_url").and_then(|v| v.as_str()).map(str::to_string);
    if let Some(providers) = document.get_mut("model_providers").and_then(|p| p.as_table_mut()) {
        providers.remove(provider);
    }
    // 空表头要一起清掉：`codex_wire` 在文件原本没有 `model_providers` 时是新建的，
    // 只删子项会留下一个空的 `[model_providers]`，用户断开后配置里凭空多一截。
    prune_empty_table(&mut document, "model_providers");
    // openai_base_url：只有当前仍指向本机网关（或为空）时才还原
    if current_base.as_deref().is_none_or(is_gateway_value) {
        match saved.and_then(|s| s.get("openai_base_url")).and_then(|v| v.as_str()) {
            Some(original) => {
                document["openai_base_url"] = toml_edit::value(original);
            }
            None => {
                document.remove("openai_base_url");
            }
        }
    }
    // model_provider：只有当前是我们删掉后的空值、或仍指向我们时才还原
    if current_provider.as_deref().is_none() || current_provider.as_deref() == Some(provider) {
        match saved.and_then(|s| s.get("model_provider")).and_then(|v| v.as_str()) {
            Some(original) => {
                document["model_provider"] = toml_edit::value(original);
            }
            None => {
                document.remove("model_provider");
            }
        }
    }
    Ok(document.to_string())
}

/// Codex 实际生效的 base：顶层 openai_base_url 优先，其次当前 provider 的 base_url。
pub(crate) fn codex_effective_base(text: &str) -> Option<String> {
    let document = text.parse::<toml_edit::DocumentMut>().ok()?;
    if let Some(base) = document.get("openai_base_url").and_then(|v| v.as_str()) {
        let base = base.trim();
        if !base.is_empty() {
            return Some(base.to_string());
        }
    }
    let provider = document.get("model_provider")?.as_str()?;
    codex_provider_base(text, provider)
}

/// 是否已登录 ChatGPT（`auth.json` 里有 OAuth tokens，而不是只有 API Key）。
pub(crate) fn codex_oauth_logged_in() -> bool {
    let Some(dir) = crate::creds::codex_dir() else { return false };
    let Ok(text) = crate::steady::read_to_string(dir.join("auth.json")) else { return false };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else { return false };
    value
        .pointer("/tokens/access_token")
        .and_then(|v| v.as_str())
        .is_some_and(|token| !token.trim().is_empty())
}

pub(crate) fn codex_current_provider(text: &str) -> Option<String> {
    text.parse::<toml_edit::DocumentMut>()
        .ok()?
        .get("model_provider")?
        .as_str()
        .map(str::to_string)
}

pub(crate) fn codex_provider_base(text: &str, provider: &str) -> Option<String> {
    let document = text.parse::<toml_edit::DocumentMut>().ok()?;
    document
        .get("model_providers")?
        .get(provider)?
        .get("base_url")?
        .as_str()
        .map(str::to_string)
}

/// 读 Codex 的 `openai_base_url` 与当前 provider 作为原值快照；网关值一律不收。
pub(crate) fn codex_snapshot(text: &str) -> Option<serde_json::Value> {
    let document = text.parse::<toml_edit::DocumentMut>().ok()?;
    let mut saved = serde_json::Map::new();
    if let Some(base) = document.get("openai_base_url").and_then(|v| v.as_str()) {
        if !super::gateway_written(base, false) {
            saved.insert("openai_base_url".into(), serde_json::Value::String(base.to_string()));
        }
    }
    if let Some(current) = document.get("model_provider").and_then(|v| v.as_str()) {
        if current != CODEX_PROVIDER
            && !codex_provider_base(text, current).is_some_and(|base| super::gateway_written(&base, false))
        {
            saved.insert("model_provider".into(), serde_json::Value::String(current.to_string()));
        }
    }
    if saved.is_empty() { None } else { Some(serde_json::Value::Object(saved)) }
}

/// Direct API 模式写入 Codex `config.toml`（复用 cli_apply 的 profile / credentials_store 安全校验）：
/// - `base == Some(url)`：写 `[model_providers.jolu]`，设置 `model_provider = "jolu"`；
/// - `base == None`（官方 OpenAI）：清理 `model_providers.openai` 覆写并设置 `model_provider = "openai"`；
/// - 若存在激活的 `profile`，同步调整 `[profiles.<name>].model_provider`；不损坏其他配置。
pub(crate) fn codex_direct_api_wire(
    text: &str,
    base: Option<&str>,
    model: Option<&str>,
) -> Result<String, String> {
    let mut document = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|error| format!("config.toml 格式无效：{error}"))?;
    let selected_profile = document
        .get("profile")
        .map(|item| {
            item.as_str()
                .filter(|name| !name.trim().is_empty())
                .map(str::to_owned)
                .ok_or("profile 必须是有效名称")
        })
        .transpose()?;
    let profile = if let Some(name) = selected_profile.as_deref() {
        Some(
            document
                .get("profiles")
                .and_then(|profiles| profiles.get(name))
                .and_then(toml_edit::Item::as_table_like)
                .ok_or("当前 profile 不存在或格式无效，未修改授权")?,
        )
    } else {
        None
    };
    if profile.is_some_and(|p| p.get("model_providers").is_some()) {
        return Err("当前 profile 内含供应商覆写，无法安全切换；请先整理该 profile 的供应商配置".into());
    }
    let store = profile
        .and_then(|p| p.get("cli_auth_credentials_store"))
        .or_else(|| document.get("cli_auth_credentials_store"));
    if store.is_some_and(|s| s.as_str() != Some("file")) {
        return Err("当前 Codex 使用非文件授权存储，不能通过 auth.json 切换；请在 Codex 中管理该登录".into());
    }

    // 清理可能残留的网关或直连节
    if let Some(providers) = document.get_mut("model_providers").and_then(|v| v.as_table_like_mut()) {
        providers.remove(CODEX_PROVIDER);
    }
    document.remove("openai_base_url");

    let target_provider = if let Some(url) = base.map(str::trim).filter(|u| !u.is_empty()) {
        let mut provider = toml_edit::Table::new();
        provider["name"] = toml_edit::value("Jolu");
        provider["base_url"] = toml_edit::value(url);
        provider["wire_api"] = toml_edit::value("responses");
        provider["requires_openai_auth"] = toml_edit::value(true);
        if document.get("model_providers").is_none() {
            document["model_providers"] = toml_edit::Item::Table(toml_edit::Table::new());
        }
        let providers = document
            .get_mut("model_providers")
            .and_then(|v| v.as_table_like_mut())
            .ok_or("model_providers 格式无效")?;
        providers.insert("jolu", toml_edit::Item::Table(provider));
        document["model_provider"] = toml_edit::value("jolu");
        "jolu"
    } else {
        if let Some(providers) = document.get_mut("model_providers") {
            let providers = providers.as_table_like_mut().ok_or("model_providers 格式无效")?;
            providers.remove("jolu");
            if let Some(provider) = providers.get_mut("openai") {
                let provider = provider.as_table_like_mut().ok_or("官方供应商覆写格式无效，未修改授权")?;
                for key in [
                    "base_url",
                    "env_key",
                    "env_key_instructions",
                    "experimental_bearer_token",
                    "auth",
                    "gateway_oauth",
                    "aws",
                    "http_headers",
                    "env_http_headers",
                    "query_params",
                    "model_catalog_url",
                ] {
                    provider.remove(key);
                }
                provider.insert("requires_openai_auth", toml_edit::value(true));
                provider.insert("wire_api", toml_edit::value("responses"));
            }
        }
        prune_empty_table(&mut document, "model_providers");
        document["model_provider"] = toml_edit::value("openai");
        "openai"
    };

    if let Some(name) = selected_profile {
        let profile = document
            .get_mut("profiles")
            .and_then(|profiles| profiles.get_mut(&name))
            .and_then(toml_edit::Item::as_table_like_mut)
            .ok_or("当前 profile 格式无效，未修改授权")?;
        profile.insert("model_provider", toml_edit::value(target_provider));
    }
    if let Some(m) = model.map(str::trim).filter(|m| !m.is_empty()) {
        document["model"] = toml_edit::value(m);
    }
    Ok(document.to_string())
}

/// 采样 Codex Direct 接线前原值快照（`config.toml` 字段 + 原始 `auth.json` 文本）。
pub(crate) fn codex_direct_snapshot(
    toml_text: &str,
    auth_raw: Option<&str>,
    prior_provider: Option<&str>,
    prior_model: Option<&str>,
) -> Option<serde_json::Value> {
    let mut saved = codex_snapshot(toml_text)
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    if let Ok(document) = toml_text.parse::<toml_edit::DocumentMut>() {
        if let Some(profile_name) = document.get("profile").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
            saved.insert("profile_name".into(), serde_json::Value::String(profile_name.to_string()));
            if let Some(pmp) = document
                .get("profiles")
                .and_then(|p| p.get(profile_name))
                .and_then(|p| p.get("model_provider"))
                .and_then(|v| v.as_str())
            {
                if pmp != CODEX_PROVIDER && prior_provider != Some(pmp) {
                    saved.insert("profile_model_provider".into(), serde_json::Value::String(pmp.to_string()));
                }
            }
        }
        if let Some(m) = document.get("model").and_then(|v| v.as_str()).filter(|m| !m.trim().is_empty()) {
            if prior_model.map(str::trim) != Some(m.trim()) {
                saved.insert("model".into(), serde_json::Value::String(m.to_string()));
            }
        }
    }
    if let Some(auth_text) = auth_raw {
        saved.insert("auth_existed".into(), serde_json::Value::Bool(true));
        saved.insert("auth_json".into(), serde_json::Value::String(auth_text.to_string()));
    } else {
        saved.insert("auth_existed".into(), serde_json::Value::Bool(false));
    }
    Some(serde_json::Value::Object(saved))
}

/// 还原 Codex Direct API 改动：保留接线后用户自己改动的项（F9）。
pub(crate) fn codex_direct_api_restore(
    toml_text: &str,
    saved: Option<&serde_json::Value>,
    written_provider: Option<&str>,
    written_model: Option<&str>,
) -> Result<String, String> {
    let mut document = toml_text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|error| format!("config.toml 格式无效：{error}"))?;
    let current_provider = codex_current_provider(toml_text);
    let current_base = document.get("openai_base_url").and_then(|v| v.as_str()).map(str::to_string);
    if let Some(providers) = document.get_mut("model_providers").and_then(|p| p.as_table_mut()) {
        providers.remove("jolu");
        providers.remove(CODEX_PROVIDER);
    }
    prune_empty_table(&mut document, "model_providers");

    if current_base.as_deref().is_none_or(is_gateway_value) {
        match saved.and_then(|s| s.get("openai_base_url")).and_then(|v| v.as_str()) {
            Some(original) => {
                document["openai_base_url"] = toml_edit::value(original);
            }
            None => {
                document.remove("openai_base_url");
            }
        }
    }

    let provider_still_ours = current_provider.is_none()
        || current_provider.as_deref() == Some("jolu")
        || written_provider.is_some_and(|w| current_provider.as_deref() == Some(w));
    if provider_still_ours {
        match saved.and_then(|s| s.get("model_provider")).and_then(|v| v.as_str()) {
            Some(original) => {
                document["model_provider"] = toml_edit::value(original);
            }
            None => {
                document.remove("model_provider");
            }
        }
        if let Some(profile_name) = saved
            .and_then(|s| s.get("profile_name"))
            .and_then(|v| v.as_str())
            .or_else(|| document.get("profile").and_then(|v| v.as_str()))
            .map(str::to_owned)
        {
            if let Some(profile) = document
                .get_mut("profiles")
                .and_then(|p| p.get_mut(&profile_name))
                .and_then(toml_edit::Item::as_table_like_mut)
            {
                let cur_pmp = profile.get("model_provider").and_then(|v| v.as_str()).map(str::to_owned);
                let pmp_ours = cur_pmp.is_none()
                    || cur_pmp.as_deref() == Some("jolu")
                    || written_provider.is_some_and(|w| cur_pmp.as_deref() == Some(w));
                if pmp_ours {
                    match saved.and_then(|s| s.get("profile_model_provider")).and_then(|v| v.as_str()) {
                        Some(orig) => {
                            profile.insert("model_provider", toml_edit::value(orig));
                        }
                        None => {
                            profile.remove("model_provider");
                        }
                    }
                }
            }
        }
    }

    if let Some(written_m) = written_model.map(str::trim).filter(|m| !m.is_empty()) {
        let cur_m = document.get("model").and_then(|v| v.as_str()).map(str::trim);
        if cur_m.is_none() || cur_m == Some(written_m) {
            match saved.and_then(|s| s.get("model")).and_then(|v| v.as_str()) {
                Some(orig) => {
                    document["model"] = toml_edit::value(orig);
                }
                None => {
                    document.remove("model");
                }
            }
        }
    }
    Ok(document.to_string())
}
