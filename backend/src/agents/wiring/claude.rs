use std::path::Path;
use crate::agents::wiring::store::{TierModels, CLAUDE_EFFORTS, split_tier_value, tier_efforts};
use super::{is_gateway_value, model_key};

pub(crate) const CLAUDE_TIERS: [&str; 4] = ["opus", "sonnet", "haiku", "fable"];

pub(crate) fn claude_tier_env(tier: &str) -> String {
    format!("ANTHROPIC_DEFAULT_{}_MODEL", tier.to_ascii_uppercase())
}

/// 每档的「关于」键：`/model` 菜单据此显示档位模型的名称与描述。
/// 档位换模型时旧值会张冠李戴（magpie #1227），所以接线时一并清掉、断开时还原。
pub(crate) const CLAUDE_ABOUT: [&str; 3] = ["_NAME", "_DESCRIPTION", "_SUPPORTED_CAPABILITIES"];

/// 云端开关（magpie `claudeClouds` 同款，6 个）：它们会把请求引去 Bedrock / Vertex /
/// Foundry / Anthropic on AWS / Anthropic on GCP / Bedrock Mantle，绕过 ANTHROPIC_BASE_URL，
/// 接线期间必须移除（原值暂存快照、断开还原）；云专属变量（AWS_*、ANTHROPIC_VERTEX_PROJECT_ID
/// 等）不动——开关移除后 Claude Code 不读它们，断开时自然恢复生效。
pub(crate) const CLAUDE_CLOUD_SWITCHES: [&str; 6] = [
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_ANTHROPIC_AWS",
    "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
    "CLAUDE_CODE_USE_MANTLE",
];

/// 接线时按主模型派生的 env（P0-1 / B5 / B6 / B7，magpie `writeTiers` 第 3–7 条）。
pub(crate) const CLAUDE_MAX_OUTPUT: &str = "CLAUDE_CODE_MAX_OUTPUT_TOKENS";
pub(crate) const CLAUDE_MAX_CONTEXT: &str = "CLAUDE_CODE_MAX_CONTEXT_TOKENS";
pub(crate) const CLAUDE_AUTO_MODE_SERVER: &str = "CLAUDE_CODE_AUTO_MODE_SERVER";
pub(crate) const CLAUDE_COMPACT_WINDOW: &str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";
pub(crate) const CLAUDE_MODEL_CAPABILITIES: &str = "CLAUDE_CODE_MODEL_CAPABILITIES";
pub(crate) const CLAUDE_EXTRA_KEYS: [&str; 5] = [CLAUDE_MAX_OUTPUT, CLAUDE_MAX_CONTEXT, CLAUDE_AUTO_MODE_SERVER, CLAUDE_COMPACT_WINDOW, CLAUDE_MODEL_CAPABILITIES];

/// 派生 env 的输入。数值来自 models.dev（缓存 → 内置快照）；缺失就是 None，**不写也不猜**。
#[derive(Debug, Clone, Default)]
pub(crate) struct ClaudeExtras {
    /// 主模型的最大输出（B1）：不写时 Claude Code 默认 32000，第三方长回复会被截断
    pub max_output: Option<i64>,
    /// 主模型的上下文窗口（B2）：不写时 Claude Code 把大窗口模型按 200K 处理
    pub context_window: Option<i64>,
    /// 长对话压缩阈值（B5）：已按窗口裁好的最终值
    pub compact_window: Option<i64>,
    /// 全局能力声明（B6）：`模型=effort,xhigh_effort;…`
    pub capabilities: Option<String>,
    /// 上次接线写下的派生值：这次算不出时，文件里仍等于它的键删掉（不留指错模型的旧值）
    pub previous: std::collections::BTreeMap<String, String>,
    /// 新会话默认思考强度（`effortLevel`）：None / 空 = 不覆盖（交给工具或用户原设置）
    pub effort_level: Option<String>,
    /// 上次接线由 Jolu 写下的 `effortLevel`，用于「改回默认」时清理以及快照排除
    pub previous_effort: Option<String>,
}

/// 主模型是不是 Claude 家族（剥掉来源前缀、`[1m]` 与 `:effort`）。
pub(crate) fn is_claude_family(model: &str) -> bool {
    let (bare, _) = crate::agents::wiring::store::split_tier_value(model);
    bare.rsplit('/').next().unwrap_or(bare).to_ascii_lowercase().contains("claude")
}

/// 主模型是不是 Fable 档家族（B3：只有它才配写进 Fable 档）。
pub(crate) fn is_fable_family(model: &str) -> bool {
    let (bare, _) = crate::agents::wiring::store::split_tier_value(model);
    bare.rsplit('/').next().unwrap_or(bare).to_ascii_lowercase().contains("fable")
}

/// 这次接线要写的派生 env（纯函数；`claude_wire` 写文件、`Applied.extra_env` 记账都用它）。
///
/// B7 的判据：auto 模式的服务端复核是 Anthropic 自家能力，主模型不是 Claude 家族时
/// 关掉（写 `"0"`），否则 Claude Code 会对上游发它不认识的复核请求。这是按 magpie
/// 「上游不支持时关掉」的口径做的推断，Claude 家族不写、交给 Claude Code 自己决定。
pub(crate) fn claude_extra_env(model: &str, extras: &ClaudeExtras) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    let positive = |value: Option<i64>| value.filter(|v| *v > 0).map(|v| v.to_string());
    if let Some(value) = positive(extras.max_output) {
        out.insert(CLAUDE_MAX_OUTPUT.to_string(), value);
    }
    if let Some(value) = positive(extras.context_window) {
        out.insert(CLAUDE_MAX_CONTEXT.to_string(), value);
    }
    if let Some(value) = positive(extras.compact_window) {
        out.insert(CLAUDE_COMPACT_WINDOW.to_string(), value);
    }
    if let Some(value) = extras.capabilities.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        out.insert(CLAUDE_MODEL_CAPABILITIES.to_string(), value.to_string());
    }
    if !is_claude_family(model) {
        out.insert(CLAUDE_AUTO_MODE_SERVER.to_string(), "0".to_string());
    }
    out
}

/// 快照里去掉上次接线自己写的派生值（按键比对：`"0"`、窗口数这类值不能跨键判断）。
pub(crate) fn drop_our_extras(mut saved: serde_json::Value, previous: &std::collections::BTreeMap<String, String>) -> Option<serde_json::Value> {
    if let Some(env) = saved.get_mut("env").and_then(|e| e.as_object_mut()) {
        env.retain(|key, value| !previous.get(key).is_some_and(|ours| value.as_str() == Some(ours.as_str())));
        if env.is_empty() {
            saved.as_object_mut()?.remove("env");
        }
    }
    let empty = saved.as_object_mut().is_some_and(|o| o.is_empty());
    (!empty).then_some(saved)
}

/// 快照里去掉上次接线由 Jolu 写下的顶层 `effortLevel`，避免重新接线时把它误存成用户原值。
pub(crate) fn drop_our_effort(mut saved: serde_json::Value, previous_effort: Option<&str>) -> Option<serde_json::Value> {
    if let Some(prev) = previous_effort.map(str::trim).filter(|v| !v.is_empty()) {
        if saved.get("effortLevel").and_then(|v| v.as_str()).is_some_and(|cur| cur.eq_ignore_ascii_case(prev)) {
            saved.as_object_mut()?.remove("effortLevel");
        }
    }
    let empty = saved.as_object().is_some_and(|o| o.is_empty());
    (!empty).then_some(saved)
}

/// 计算本次接线实际应写入的 `effortLevel`（结合主模型支持范围）。
pub(crate) fn effective_effort(model: Option<&str>, desired: Option<&str>) -> Option<String> {
    let wanted = desired.map(str::trim).filter(|v| !v.is_empty())?.to_ascii_lowercase();
    if let Some(model) = model.map(str::trim).filter(|m| !m.is_empty()) {
        match fit_effort(model, &wanted) {
            None => Some(wanted),
            Some(fitted) => fitted,
        }
    } else {
        Some(wanted)
    }
}

/// 接线涉及的全部 env 键（快照与还原的清单）。
pub(crate) fn claude_env_keys() -> Vec<String> {
    let mut keys = vec![
        "ANTHROPIC_BASE_URL".to_string(),
        "ANTHROPIC_AUTH_TOKEN".to_string(),
        "ANTHROPIC_API_KEY".to_string(),
        "ANTHROPIC_MODEL".to_string(),
        "ANTHROPIC_SMALL_FAST_MODEL".to_string(),
        "CLAUDE_CODE_SUBAGENT_MODEL".to_string(),
        // 档位自选的 Auto 判别（批 4）：写了就要能还原，否则断开后留在用户配置里
        "CLAUDE_CODE_AUTO_MODE_MODEL".to_string(),
    ];
    // 派生 env：用户原值进快照，断开时逐键还原
    keys.extend(CLAUDE_EXTRA_KEYS.map(str::to_string));
    for tier in CLAUDE_TIERS {
        keys.push(claude_tier_env(tier));
        for about in CLAUDE_ABOUT {
            keys.push(format!("{}{about}", claude_tier_env(tier)));
        }
    }
    keys.extend(CLAUDE_CLOUD_SWITCHES.map(str::to_string));
    keys
}

/// 一个模型的 `_SUPPORTED_CAPABILITIES`：`effort`，收 xhigh / max 时再加对应项；不收 effort 为空串。
pub(crate) fn claude_capabilities(model: &str) -> String {
    let levels = crate::agents::wiring::store::tier_efforts(model).unwrap_or(crate::agents::wiring::store::CLAUDE_EFFORTS);
    if levels.is_empty() {
        return String::new();
    }
    let mut caps = vec!["effort"];
    if levels.contains(&"xhigh") {
        caps.push("xhigh_effort");
    }
    if levels.contains(&"max") {
        caps.push("max_effort");
    }
    caps.join(",")
}

/// D2：把用户的 effortLevel 调到新模型收的档。None = 不用动；Some(None) = 模型不收 effort，删掉；
/// Some(Some(档)) = 换成不高于原值的最高一档（原值比所有可选都低时取最低一档）。
pub(crate) fn fit_effort(model: &str, effort: &str) -> Option<Option<String>> {
    const ORDER: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
    let levels = crate::agents::wiring::store::tier_efforts(model).unwrap_or(crate::agents::wiring::store::CLAUDE_EFFORTS);
    let wanted = effort.trim().to_ascii_lowercase();
    if levels.contains(&wanted.as_str()) {
        return None;
    }
    if levels.is_empty() {
        return Some(None);
    }
    let rank = ORDER.iter().position(|level| *level == wanted)?;
    let fitted = ORDER[..=rank].iter().rev().find(|level| levels.contains(level)).or_else(|| levels.first());
    Some(fitted.map(|level| level.to_string()))
}

/// Claude Code 接线写 `settings.json`。
///
/// `model` 是主模型：写了它，就同时写顶层 `model`、`ANTHROPIC_SMALL_FAST_MODEL` 与全部档位 env
/// （默认跟随主模型）、删掉 `ANTHROPIC_MODEL` 与各档的旧「关于」键；没写它，就只接地址和令牌，
/// 用户的模型配置原样保留。
///
/// `tiers` 是批 4 的档位自选（magpie tier_own 同款）：某档有值时写该值（可带 `:effort`
/// 与 `[1m]`），「关于」（`_NAME`/`_DESCRIPTION`）按**该档自己的模型**取——`/model` 菜单
/// 里那行要显示档位实际用的模型；`tier_about` 给「档位写入值」返回它的显示名与描述。
/// 没自选的档位照旧写主模型、用主模型的「关于」。
fn sanitize_direct_model(raw: &str) -> String {
    let (bare, _) = crate::agents::wiring::store::split_tier_value(raw.trim());
    if !is_claude_family(bare) && (bare.ends_with("[1m]") || bare.ends_with("[1M]")) {
        bare[..bare.len() - 4].trim().to_string()
    } else {
        bare.trim().to_string()
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn claude_wire(
    text: &str,
    base: &str,
    token: &str,
    model: Option<&str>,
    label: Option<&str>,
    description: Option<&str>,
    subagent_model: Option<&str>,
    tiers: Option<&TierModels>,
    tier_about: &dyn Fn(&str) -> (Option<String>, Option<String>),
    extras: &ClaudeExtras,
) -> Result<String, String> {
    claude_wire_inner(
        text,
        Some(base),
        token,
        model,
        label,
        description,
        subagent_model,
        tiers,
        tier_about,
        extras,
        false,
    )
}

/// 直连单一供应商写 Claude Code `settings.json`：
/// - `base == None`（官方 Anthropic）时移除 `ANTHROPIC_BASE_URL`，有值时写入上游地址；
/// - 始终清理 `ANTHROPIC_API_KEY` 避免与 `ANTHROPIC_AUTH_TOKEN` 冲突；
/// - 不对非 Claude 家族模型追加 `[1m]`，不写入 `:effort` 网关后缀。
#[allow(clippy::too_many_arguments)]
pub(crate) fn claude_wire_direct(
    text: &str,
    base: Option<&str>,
    token: &str,
    model: Option<&str>,
    label: Option<&str>,
    description: Option<&str>,
    subagent_model: Option<&str>,
    tiers: Option<&TierModels>,
    tier_about: &dyn Fn(&str) -> (Option<String>, Option<String>),
    extras: &ClaudeExtras,
) -> Result<String, String> {
    claude_wire_inner(
        text,
        base,
        token,
        model,
        label,
        description,
        subagent_model,
        tiers,
        tier_about,
        extras,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn claude_wire_inner(
    text: &str,
    base: Option<&str>,
    token: &str,
    model: Option<&str>,
    label: Option<&str>,
    description: Option<&str>,
    subagent_model: Option<&str>,
    tiers: Option<&TierModels>,
    tier_about: &dyn Fn(&str) -> (Option<String>, Option<String>),
    extras: &ClaudeExtras,
    direct: bool,
) -> Result<String, String> {
    let mut root: serde_json::Value = if direct && text.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(text).map_err(|error| format!("settings.json 不是有效 JSON：{error}"))?
    };
    let object = root.as_object_mut().ok_or("settings.json 顶层不是对象")?;
    let env = object.entry("env").or_insert_with(|| serde_json::json!({}));
    let env = env.as_object_mut().ok_or("settings.json 的 env 段不是对象")?;
    match base.map(str::trim).filter(|b| !b.is_empty()) {
        Some(url) => {
            env.insert("ANTHROPIC_BASE_URL".into(), serde_json::Value::String(url.into()));
        }
        None => {
            env.remove("ANTHROPIC_BASE_URL");
        }
    }
    env.insert("ANTHROPIC_AUTH_TOKEN".into(), serde_json::Value::String(token.into()));
    if direct {
        env.remove("ANTHROPIC_API_KEY");
    }
    // 云开关把请求引去 Bedrock/Vertex、绕过 ANTHROPIC_BASE_URL：接线期间移除（原值在快照里，断开还原）
    for switch in CLAUDE_CLOUD_SWITCHES {
        env.remove(switch);
    }
    let model_owned = model
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(|m| if direct { sanitize_direct_model(m) } else { m.to_string() })
        .filter(|m| !m.is_empty());
    let subagent_owned = subagent_model
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(|m| if direct { sanitize_direct_model(m) } else { m.to_string() })
        .filter(|m| !m.is_empty());
    let sanitized_tiers = if direct {
        tiers.map(|t| TierModels {
            opus: t.opus.as_deref().map(sanitize_direct_model).filter(|s| !s.is_empty()),
            sonnet: t.sonnet.as_deref().map(sanitize_direct_model).filter(|s| !s.is_empty()),
            haiku: t.haiku.as_deref().map(sanitize_direct_model).filter(|s| !s.is_empty()),
            fable: t.fable.as_deref().map(sanitize_direct_model).filter(|s| !s.is_empty()),
            auto_mode: t.auto_mode.as_deref().map(sanitize_direct_model).filter(|s| !s.is_empty()),
        })
    } else {
        tiers.cloned()
    };
    let tiers_ref = sanitized_tiers.as_ref();

    if let Some(model) = model_owned.as_deref() {
        apply_claude_model_and_tiers(
            object,
            model,
            label,
            description,
            subagent_owned.as_deref(),
            tiers_ref,
            tier_about,
            extras,
        )?;
    } else if let Some(desired) = extras.effort_level.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        object.insert("effortLevel".into(), serde_json::Value::String(desired.to_ascii_lowercase()));
    } else if let Some(prev) = extras.previous_effort.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        if object.get("effortLevel").and_then(|v| v.as_str()).is_some_and(|cur| cur.eq_ignore_ascii_case(prev)) {
            object.remove("effortLevel");
        }
    }
    serde_json::to_string_pretty(&root).map_err(|error| format!("settings.json 序列化失败：{error}"))
}

#[allow(clippy::too_many_arguments)]
fn apply_claude_model_and_tiers(
    object: &mut serde_json::Map<String, serde_json::Value>,
    model: &str,
    label: Option<&str>,
    description: Option<&str>,
    subagent_model: Option<&str>,
    tiers: Option<&TierModels>,
    tier_about: &dyn Fn(&str) -> (Option<String>, Option<String>),
    extras: &ClaudeExtras,
) -> Result<(), String> {
    {
        let env = object.get_mut("env").and_then(|e| e.as_object_mut()).ok_or("settings.json 的 env 段不是对象")?;
        // 主模型的 env 覆盖必须移除：它压过 /model 的选择（magpie writeTiers 同款动作）
        env.remove("ANTHROPIC_MODEL");
        let name = label.map(str::trim).filter(|l| !l.is_empty()).unwrap_or(model);
        let description = description.map(str::trim).filter(|d| !d.is_empty());
        for tier in CLAUDE_TIERS {
            if tier == "fable" && tiers.and_then(|t| t.tier(tier)).is_none() && !is_fable_family(model) {
                env.remove(&claude_tier_env(tier));
                for about in CLAUDE_ABOUT {
                    env.remove(&format!("{}{about}", claude_tier_env(tier)));
                }
                continue;
            }
            let (tier_value, tier_name, tier_desc) = match tiers.and_then(|t| t.tier(tier)) {
                Some(own) => {
                    let (own_name, own_desc) = tier_about(own);
                    (
                        own.to_string(),
                        Some(own_name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| own.to_string())),
                        own_desc.filter(|d| !d.trim().is_empty()).or_else(|| description.map(str::to_string)),
                    )
                }
                None => (
                    model.to_string(),
                    Some(name.to_string()),
                    description.map(str::to_string),
                ),
            };
            env.insert(claude_tier_env(tier).into(), serde_json::Value::String(tier_value.clone()));
            for about in CLAUDE_ABOUT {
                env.remove(&format!("{}{about}", claude_tier_env(tier)));
            }
            env.insert(
                format!("{}{}", claude_tier_env(tier), "_NAME"),
                serde_json::Value::String(tier_name.unwrap_or_else(|| tier_value.clone())),
            );
            if let Some(tier_description) = tier_desc {
                env.insert(format!("{}{}", claude_tier_env(tier), "_DESCRIPTION"), serde_json::Value::String(tier_description));
            }
            let (tier_model, _) = crate::agents::wiring::store::split_tier_value(&tier_value);
            let capabilities = claude_capabilities(tier_model);
            if !capabilities.is_empty() {
                env.insert(format!("{}{}", claude_tier_env(tier), "_SUPPORTED_CAPABILITIES"), serde_json::Value::String(capabilities));
            }
        }
    }
    if let Some(desired) = extras.effort_level.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        match effective_effort(Some(model), Some(desired)) {
            Some(level) => {
                object.insert("effortLevel".into(), serde_json::Value::String(level));
            }
            None => {
                object.remove("effortLevel");
            }
        }
    } else {
        let clear_ours = extras
            .previous_effort
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .is_some_and(|prev| object.get("effortLevel").and_then(|v| v.as_str()).is_some_and(|cur| cur.eq_ignore_ascii_case(prev)));
        if clear_ours {
            object.remove("effortLevel");
        } else {
            let fitted = object.get("effortLevel").and_then(|v| v.as_str()).and_then(|effort| fit_effort(model, effort));
            match fitted {
                Some(Some(level)) => {
                    object.insert("effortLevel".into(), serde_json::Value::String(level));
                }
                Some(None) => {
                    object.remove("effortLevel");
                }
                None => {}
            }
        }
    }
    let env = object.get_mut("env").and_then(|e| e.as_object_mut()).ok_or("settings.json 的 env 段不是对象")?;
    env.insert("ANTHROPIC_SMALL_FAST_MODEL".into(), serde_json::Value::String(model.into()));
    let extra = claude_extra_env(model, extras);
    for key in CLAUDE_EXTRA_KEYS {
        match extra.get(key) {
            Some(value) => {
                env.insert(key.into(), serde_json::Value::String(value.clone()));
            }
            None => {
                let stale = env
                    .get(key)
                    .and_then(|v| v.as_str())
                    .is_some_and(|current| extras.previous.get(key).is_some_and(|prev| prev == current));
                if stale {
                    env.remove(key);
                }
            }
        }
    }
    object.insert("model".into(), serde_json::Value::String(model.into()));
    if let Some(env) = object.get_mut("env").and_then(|e| e.as_object_mut()) {
        match subagent_model {
            Some(subagent) => {
                env.insert("CLAUDE_CODE_SUBAGENT_MODEL".into(), serde_json::Value::String(subagent.into()));
            }
            None => {
                env.remove("CLAUDE_CODE_SUBAGENT_MODEL");
            }
        }
        match tiers.and_then(|t| t.auto_mode.as_deref()).map(str::trim).filter(|m| !m.is_empty()) {
            Some(auto) => {
                env.insert("CLAUDE_CODE_AUTO_MODE_MODEL".into(), serde_json::Value::String(auto.into()));
            }
            None => {
                env.remove("CLAUDE_CODE_AUTO_MODE_MODEL");
            }
        }
    }
    Ok(())
}

/// 这个值是不是上次接线写进去的。
///
/// 「关于」键（`_NAME` / `_DESCRIPTION` / `_SUPPORTED_CAPABILITIES`）：写了主模型的接线会把各档的
/// 这三个键全部清掉重写，所以只要上次写过主模型，文件里的这些键就都是 Jolu 写的（用户原值在
/// 当时的快照里）。自选档位的显示名按该档模型取，不等于主模型的 `prior_label`，只比 label 会漏。
pub(crate) fn written_by_us(value: &str, key: &str, prior_model: Option<&str>, prior_label: Option<&str>, prior_values: &[String]) -> bool {
    let value = value.trim();
    let about = CLAUDE_ABOUT.iter().any(|suffix| key.ends_with(suffix));
    prior_model.is_some_and(|model| value == model.trim())
        || (about && (prior_model.is_some() || prior_label.is_some_and(|label| value == label.trim())))
        || prior_values.iter().any(|written| value == written.trim())
}

/// 快照的结构：新版带 `env` 子对象与顶层 `model`；旧版是 env 键的平面表（升级兼容）。
pub(crate) fn claude_snapshot_is_structured(saved: &serde_json::Value) -> bool {
    // 新版快照只在用户有原值时才带对应部分：只有顶层 model / effortLevel、没有 env 键的
    // 也是新版（旧版平面表的键全是 env 变量名，不会叫 model / effortLevel）
    saved.get("env").is_some() || saved.get("model").is_some() || saved.get("effortLevel").is_some()
}

/// 还原 Claude：只删自己写的键。`saved` 是接线前读到的原值快照（新旧两种结构都认）。
///
/// `prior_model` 是上一次接线写下的主模型（取自接线记录的 applied）：没有快照时，
/// 顶层 `model` 与各档位键若等于它，就是我们写的，要删——不能把网关来源名留给用户。
#[allow(clippy::too_many_arguments)]
pub(crate) fn claude_restore(
    text: &str,
    saved: Option<&serde_json::Value>,
    prior_model: Option<&str>,
    prior_label: Option<&str>,
    prior_values: &[String],
) -> Result<String, String> {
    claude_restore_with_effort(text, saved, prior_model, prior_label, prior_values, None, Some(&Default::default()))
}

/// `prior_extra` 是上次接线写下的派生 env（`Applied.extra_env`）：按键比对，认出「这是 Jolu 写的」。
///
/// 深测 F9：知道上次写了什么（`prior_extra` 为 `Some`，即接线记录带 applied）时，每个键只在
/// 「当前值仍是我们写的」或「已被我们移除（当前没有）」时才按快照还原 / 删除；接线期间用户自己
/// 改过、加上的值一律不动——与确认弹窗「接入后你自己改过的值不会被还原」一致。
/// `None` = 旧版记录没有 applied，分不出哪些是我们写的，沿用原来的「按快照逐键还原」。
#[allow(clippy::too_many_arguments)]
pub(crate) fn claude_restore_with_effort(
    text: &str,
    saved: Option<&serde_json::Value>,
    prior_model: Option<&str>,
    prior_label: Option<&str>,
    prior_values: &[String],
    prior_effort: Option<&str>,
    prior_extra: Option<&std::collections::BTreeMap<String, String>>,
) -> Result<String, String> {
    claude_restore_inner(
        text,
        saved,
        prior_model,
        prior_label,
        prior_values,
        prior_effort,
        prior_extra,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn claude_restore_direct(
    text: &str,
    saved: Option<&serde_json::Value>,
    prior_model: Option<&str>,
    prior_label: Option<&str>,
    prior_values: &[String],
    prior_effort: Option<&str>,
    prior_extra: Option<&std::collections::BTreeMap<String, String>>,
    direct_base: Option<&str>,
    direct_token_hash: Option<&str>,
) -> Result<String, String> {
    claude_restore_inner(
        text,
        saved,
        prior_model,
        prior_label,
        prior_values,
        prior_effort,
        prior_extra,
        direct_base,
        direct_token_hash,
    )
}

#[allow(clippy::too_many_arguments)]
fn claude_restore_inner(
    text: &str,
    saved: Option<&serde_json::Value>,
    prior_model: Option<&str>,
    prior_label: Option<&str>,
    prior_values: &[String],
    prior_effort: Option<&str>,
    prior_extra: Option<&std::collections::BTreeMap<String, String>>,
    direct_base: Option<&str>,
    direct_token_hash: Option<&str>,
) -> Result<String, String> {
    let mut root: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("settings.json 不是有效 JSON：{error}"))?;
    let Some(object) = root.as_object_mut() else { return Ok(text.to_string()) };
    let structured = saved.filter(|s| claude_snapshot_is_structured(s));
    // 平面旧快照：只有 env 键；新快照：env 子对象 + 顶层 model
    let legacy_env = saved.filter(|s| !claude_snapshot_is_structured(s));
    let env_saved = structured
        .and_then(|s| s.get("env"))
        .or(legacy_env);
    let ours = |value: &str, key: &str| -> bool {
        let token_match = key == "ANTHROPIC_AUTH_TOKEN"
            && direct_token_hash
                .is_some_and(|h| crate::agents::wiring::store::token_fingerprint(value.trim()) == h);
        let base_match = key == "ANTHROPIC_BASE_URL"
            && direct_base
                .map(str::trim)
                .filter(|b| !b.is_empty())
                .is_some_and(|b| value.trim().trim_end_matches('/') == b.trim_end_matches('/'));
        token_match
            || base_match
            || is_gateway_value(value)
            || written_by_us(value, key, prior_model, prior_label, prior_values)
    };
    let restore_env_key = |env: &mut serde_json::Map<String, serde_json::Value>, key: &str| {
        match env_saved.and_then(|s| s.get(key)).and_then(|v| v.as_str()) {
            Some(original) => {
                env.insert(key.into(), serde_json::Value::String(original.into()));
            }
            None => {
                env.remove(key);
            }
        }
    };
    if let Some(env) = object.get_mut("env").and_then(|e| e.as_object_mut()) {
        for key in claude_env_keys() {
            let current = env.get(key.as_str()).map(|v| v.as_str().map(str::to_string));
            let Some(written_extra) = prior_extra else {
                // 旧版记录：分不出谁写的，按快照还原（快照里没有就删）
                restore_env_key(env, &key);
                continue;
            };
            match current {
                // 当前没有：接线时被我们移除的（云开关、ANTHROPIC_MODEL、旧「关于」键等）按快照放回
                None => restore_env_key(env, &key),
                // 当前值仍是我们写的：按快照还原，快照里没有就删
                Some(Some(value)) if ours(&value, &key) || written_extra.get(&key).is_some_and(|written| written == &value) => {
                    restore_env_key(env, &key)
                }
                // 接线期间用户自己改成 / 加上的值（或不是字符串）：不动
                Some(_) => {}
            }
        }
        if env.is_empty() {
            object.remove("env");
        }
    }
    // 顶层 effortLevel：快照里有原值就还原；快照里没有但等于 Jolu 写下的值就删掉
    if let Some(effort) = structured.and_then(|s| s.get("effortLevel")).and_then(|v| v.as_str()) {
        object.insert("effortLevel".into(), serde_json::Value::String(effort.into()));
    } else if let Some(written) = prior_effort.map(str::trim).filter(|v| !v.is_empty()) {
        if object.get("effortLevel").and_then(|v| v.as_str()).is_some_and(|cur| cur.eq_ignore_ascii_case(written)) {
            object.remove("effortLevel");
        }
    }
    // 顶层 model（/model 写这里）：只有当前值仍是我们写的才按快照还原 / 删除（F9）；
    // 当前没有时按新快照放回；接线期间用户在 /model 里换成的值不动。
    // 旧版快照从没写过顶层 model，只在当前值是我们写的时删掉。
    // 旧版记录（prior_extra 为 None）：新快照照旧按原值还原 / 删除。
    let current_model = object.get("model").map(|v| v.as_str().map(str::to_string));
    let model_ours = match &current_model {
        _ if prior_extra.is_none() && structured.is_some() => true,
        None => structured.is_some(),
        Some(Some(current)) => ours(current, "model"),
        Some(None) => false,
    };
    if model_ours {
        match structured.and_then(|s| s.get("model")).and_then(|v| v.as_str()) {
            Some(model_saved) => {
                object.insert("model".into(), serde_json::Value::String(model_saved.into()));
            }
            None => {
                object.remove("model");
            }
        }
    }
    serde_json::to_string_pretty(&root).map_err(|error| format!("settings.json 序列化失败：{error}"))
}

pub(crate) fn claude_env(text: &str, key: &str) -> Option<String> {
    let root: serde_json::Value = serde_json::from_str(text).ok()?;
    root.get("env")?.get(key)?.as_str().map(str::to_string)
}

pub(crate) fn claude_current_base(text: &str) -> Option<String> {
    claude_env(text, "ANTHROPIC_BASE_URL")
}

pub(crate) fn claude_current_token(text: &str) -> Option<String> {
    claude_env(text, "ANTHROPIC_AUTH_TOKEN")
}

/// 读 Claude 接线涉及的全部键作为原值快照；网关写下的值一律不收。
///
/// `prior_model` 是上一次接线写下的主模型（取自接线记录的 applied）：重新接线时文件里的
/// 档位键 / 顶层 model 都等于它，但那不是用户的原值——收进快照会让「断开接线」把用户的
/// 模型名还原成网关来源名。
///
/// 快照结构：`{"env": {键: 原值}, "model": 顶层model原值}`；`model` 只在用户本来就有时出现。
pub(crate) fn claude_snapshot(
    text: &str,
    prior_model: Option<&str>,
    prior_label: Option<&str>,
    prior_values: &[String],
) -> Option<serde_json::Value> {
    claude_snapshot_inner(text, prior_model, prior_label, prior_values, None, None)
}

pub(crate) fn claude_snapshot_direct(
    text: &str,
    prior_model: Option<&str>,
    prior_label: Option<&str>,
    prior_values: &[String],
    prior_base: Option<&str>,
    prior_token_hash: Option<&str>,
) -> Option<serde_json::Value> {
    claude_snapshot_inner(text, prior_model, prior_label, prior_values, prior_base, prior_token_hash)
}

fn claude_snapshot_inner(
    text: &str,
    prior_model: Option<&str>,
    prior_label: Option<&str>,
    prior_values: &[String],
    prior_base: Option<&str>,
    prior_token_hash: Option<&str>,
) -> Option<serde_json::Value> {
    let root: serde_json::Value = serde_json::from_str(text).ok()?;
    let mut saved = serde_json::Map::new();
    let mut env_saved = serde_json::Map::new();
    if let Some(env) = root.get("env").and_then(|e| e.as_object()) {
        // 令牌是 jolu- 时，同一份配置里的回环地址也是网关写的（含换端口后的旧地址）
        let token_is_ours = env.get("ANTHROPIC_AUTH_TOKEN").and_then(|v| v.as_str()).is_some_and(|t| t.trim().starts_with("jolu-"));
        for key in claude_env_keys() {
            if let Some(value) = env.get(&key).and_then(|v| v.as_str()) {
                // 上次接线写下的值不是用户原值（主模型、子代理、各档自选、Auto、「关于」键）
                let ours = written_by_us(value, &key, prior_model, prior_label, prior_values)
                    || (key == "ANTHROPIC_AUTH_TOKEN"
                        && prior_token_hash.is_some_and(|h| crate::agents::wiring::store::token_fingerprint(value.trim()) == h))
                    || (key == "ANTHROPIC_BASE_URL"
                        && prior_base.map(str::trim).filter(|b| !b.is_empty()).is_some_and(|b| value.trim().trim_end_matches('/') == b.trim_end_matches('/')));
                if !super::gateway_written(value, token_is_ours) && !ours {
                    env_saved.insert(key, serde_json::Value::String(value.to_string()));
                }
            }
        }
    }
    if !env_saved.is_empty() {
        saved.insert("env".into(), serde_json::Value::Object(env_saved));
    }
    // 顶层 effortLevel：接线可能按新主模型调整它（D2），原值要能还原
    if let Some(value) = root.get("effortLevel").and_then(|v| v.as_str()) {
        saved.insert("effortLevel".into(), serde_json::Value::String(value.to_string()));
    }
    // 顶层 model：等于我们上次写的主模型时不算用户原值
    if let Some(value) = root.get("model").and_then(|v| v.as_str()) {
        let ours = prior_model.is_some_and(|model| value.trim() == model.trim());
        if !super::gateway_written(value, false) && !ours {
            saved.insert("model".into(), serde_json::Value::String(value.to_string()));
        }
    }
    if saved.is_empty() { None } else { Some(serde_json::Value::Object(saved)) }
}

pub(crate) fn claude_read_model(text: &str) -> Option<(String, Option<String>)> {
    let root: serde_json::Value = serde_json::from_str(text).ok()?;
    let env = root.get("env");
    let env_str = |key: &str| env.and_then(|e| e.get(key)).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    let raw = root
        .get("model")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .or_else(|| env_str("ANTHROPIC_MODEL"))
        .or_else(|| env_str("ANTHROPIC_DEFAULT_SONNET_MODEL"))?;
    let alias = model_key(&raw);
    let tier = match alias.as_str() {
        "opus" | "best" | "opusplan" => Some("opus"),
        "sonnet" => Some("sonnet"),
        "haiku" => Some("haiku"),
        "fable" => Some("fable"),
        _ => None,
    };
    let resolved = tier.and_then(|tier| env_str(&claude_tier_env(tier)));
    Some((raw, resolved))
}

/// 重启提示：全部可从注册表读（`wiring_specs::AgentSpec.notice`），未注册的 id 给通用兜底。
///
/// 这里原来还有一段手写 `match`（claude / gemini / codex / opencode / zcode / kimi 各一条
/// 文案 + dsh / pi / extra 三个转发）。注册表接管后它已成**不可达死代码**——各家在注册表
/// 里都有非空 notice，短路永远先命中。2026-11-20 删除，文案只维护注册表那一份。

pub(crate) fn claude_conflicts(text: &str) -> Vec<String> {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(text) else { return Vec::new() };
    let top = root.get("model").and_then(|v| v.as_str()).filter(|m| !m.trim().is_empty() && !is_gateway_value(m));
    let env = root.pointer("/env/ANTHROPIC_MODEL").and_then(|v| v.as_str()).filter(|m| !m.trim().is_empty() && !is_gateway_value(m));
    match (top, env) {
        (Some(top), Some(env)) => vec![format!(
            "你的 settings.json 同时设置了顶层 model（{top}）与 env.ANTHROPIC_MODEL（{env}）：后者会压过 /model 的选择，接线时会移除它，断开接线时原样还原。"
        )],
        _ => Vec::new(),
    }
}
