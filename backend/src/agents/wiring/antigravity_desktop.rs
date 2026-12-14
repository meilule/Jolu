//! Antigravity 桌面客户端（2.15+ / 2.30+）专用接线（Enterprise Gateway）。
//!
//! 官方配置文件路径：
//! - 2.30+：`~/.gemini/config/config.json`（主文件，同时存放 plugins / sidecars / userSettings）
//! - 2.29-：`~/.antigravity/settings.json`（兼容旧版，存在时同步写入与还原）
//!
//! 关键约束（见 `docs/specs/2026-12-13-antigravity-desktop-wiring-and-account-switch.md`）：
//! 1. `gateway.url` 不带末尾 `/v1` 或 `/v1beta`（桌面端自己拼接路径）；
//! 2. 模型条目不得包含 `supportedMimeTypes`（否则整份配置报 `authentication required`）；
//! 3. 模型条目须保证 `maxTokens >= maxOutputTokens * 2`（否则非三大家族模型报 `maxMessageTokens must be positive`）；
//! 4. 严禁修改 `plugins` / `sidecars` / `userSettings` 等其他顶层键；断开时完整还原，空 `models` 对象顺手清理。

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::adapters::{UnwireInput, WireEdits};
use super::direct::{read_optional_bytes, ConnectionSource, DirectWritePlan, UnwireFileAction};
use super::direct_extra::{build_direct_models, BridgeTargetMeta};
use super::files::{config_path as wiring_config_path, ExpectedWrite};
use super::store::{token_fingerprint, Applied, WiringMode, WiringRecord};
use super::{is_gateway_value, WireContext, ZcodeModel};

/// 桌面端模型目录最多接受 32 条目。
pub(crate) const ANTIGRAVITY_MENU_MAX: usize = 32;
/// 未知上下文 / 输出上限时的安全兜底（满足 maxTokens >= maxOutputTokens * 2）。
const DEFAULT_MAX_TOKENS: i64 = 128_000;
const DEFAULT_MAX_OUTPUT_TOKENS: i64 = 16_384;

pub(crate) fn config_path(home: &Path) -> PathBuf {
    home.join(".gemini").join("config").join("config.json")
}

pub(crate) fn legacy_config_path(home: &Path) -> PathBuf {
    home.join(".antigravity").join("settings.json")
}

/// 系统级组织配置 `admin_settings.json` 路径（优先级高于用户 `config.json`）。
pub(crate) fn admin_settings_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let dir = std::env::var_os("ProgramData").filter(|v| !v.is_empty())?;
        Some(PathBuf::from(dir).join("Antigravity").join("admin_settings.json"))
    }
    #[cfg(target_os = "macos")]
    {
        Some(PathBuf::from("/Library/Application Support/Antigravity/admin_settings.json"))
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        Some(PathBuf::from("/etc/antigravity/admin_settings.json"))
    }
}

/// 检测是否存在高优先级网关覆盖（`admin_settings.json` 或 `AGY_LLM_GATEWAY_URL`）。
pub(crate) fn conflict_notice() -> Option<String> {
    if let Some(admin) = admin_settings_path().filter(|p| p.is_file()) {
        if let Ok(text) = crate::steady::read_to_string(&admin) {
            if parse(&text)
                .ok()
                .and_then(|v| v.pointer("/gateway/url").and_then(Value::as_str).map(str::to_string))
                .is_some_and(|u| !u.trim().is_empty())
            {
                return Some(format!(
                    "系统配置 {} 已设置组织网关，优先级高于用户 config.json，桌面端可能不会经过 Jolu",
                    admin.display()
                ));
            }
        }
    }
    if let Some(url) = std::env::var("AGY_LLM_GATEWAY_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        return Some(format!(
            "环境变量 AGY_LLM_GATEWAY_URL={url} 会覆盖 config.json 中的网关设置"
        ));
    }
    None
}

/// 检测本机是否安装或运行过 Antigravity 桌面客户端。
pub(crate) fn installed(home: &Path) -> bool {
    if config_path(home).is_file()
        || legacy_config_path(home).is_file()
        || home
            .join(".gemini")
            .join("antigravity")
            .join("agyhub_summaries_proto.pb")
            .is_file()
    {
        return true;
    }
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            if PathBuf::from(local)
                .join("Programs")
                .join("antigravity")
                .join("Antigravity.exe")
                .is_file()
            {
                return true;
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if Path::new("/Applications/Antigravity.app").exists() {
            return true;
        }
    }
    false
}

pub(crate) fn parse(text: &str) -> Result<Value, String> {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    let value: Value =
        serde_json::from_str(text).map_err(|error| format!("config.json 不是有效 JSON：{error}"))?;
    if !value.is_object() {
        return Err("config.json 顶层不是对象".into());
    }
    Ok(value)
}

fn render(root: &Value) -> Result<String, String> {
    let mut text =
        serde_json::to_string_pretty(root).map_err(|error| format!("配置序列化失败：{error}"))?;
    text.push('\n');
    Ok(text)
}

/// Antigravity 桌面端会自动拼接 `/v1/chat/completions` 或 `/v1beta/models/...`，
/// 写入 `gateway.url` 前必须剥离末尾 `/v1`、`/v1beta` 或 `/chat/completions`。
pub(crate) fn strip_gateway_base_suffix(raw: &str, wire_protocol: &str) -> String {
    let mut s = raw.trim().trim_end_matches('/').to_string();
    let suffixes: &[&str] = if wire_protocol == "genai" {
        &["/v1beta/openai", "/v1beta", "/v1"]
    } else {
        &["/v1/chat/completions", "/chat/completions", "/v1"]
    };
    loop {
        let mut stripped = false;
        for suffix in suffixes {
            if let Some(rest) = s.strip_suffix(suffix) {
                s = rest.trim_end_matches('/').to_string();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    s
}

pub(crate) fn catalog_url(base: &str) -> String {
    format!(
        "{}/v1/models?format=antigravity",
        strip_gateway_base_suffix(base, "openai")
    )
}

/// 组装符合桌面端硬约束的模型条目：确保 `maxTokens >= maxOutputTokens * 2`，不含 `supportedMimeTypes`。
pub(crate) fn sanitize_model_entry(
    model_id: &str,
    display_name: &str,
    max_tokens: Option<i64>,
    max_output_tokens: Option<i64>,
    supports_images: bool,
    supports_thinking: bool,
) -> Value {
    let ctx = max_tokens.filter(|v| *v >= 2_048).unwrap_or(DEFAULT_MAX_TOKENS);
    let raw_out = max_output_tokens
        .filter(|v| *v > 0)
        .unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS);
    let out = raw_out.min(ctx / 2).max(1);
    let mut obj = Map::new();
    obj.insert("modelId".into(), json!(model_id));
    obj.insert(
        "displayName".into(),
        json!(if display_name.trim().is_empty() {
            model_id
        } else {
            display_name
        }),
    );
    obj.insert("maxTokens".into(), json!(ctx));
    obj.insert("maxOutputTokens".into(), json!(out));
    if supports_images {
        obj.insert("supportsImages".into(), json!(true));
    }
    if supports_thinking {
        obj.insert("supportsThinking".into(), json!(true));
    }
    Value::Object(obj)
}

pub(crate) fn is_gateway_enabled(text: &str) -> bool {
    parse(text)
        .ok()
        .and_then(|v| v.pointer("/gateway/enabled").and_then(Value::as_bool))
        == Some(true)
}

pub(crate) fn current_base(text: &str) -> Option<String> {
    parse(text)
        .ok()?
        .pointer("/gateway/url")?
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(crate) fn current_token(text: &str) -> Option<String> {
    parse(text)
        .ok()?
        .pointer("/gateway/apiKey")?
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(crate) fn current_wire_protocol(text: &str) -> Option<String> {
    parse(text)
        .ok()?
        .pointer("/gateway/wireProtocol")?
        .as_str()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}

pub(crate) fn current_model(text: &str) -> Option<String> {
    parse(text)
        .ok()?
        .pointer("/models/defaultModelId")?
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn key_snapshot(root: &Value, pointer: &str) -> Value {
    match root.pointer(pointer) {
        Some(value) => json!({ "present": true, "value": value }),
        None => json!({ "present": false }),
    }
}

pub(crate) fn snapshot_of(root: &Value) -> Value {
    json!({
        "gateway": key_snapshot(root, "/gateway"),
        "defaultModelId": key_snapshot(root, "/models/defaultModelId"),
        "list": key_snapshot(root, "/models/list"),
        "listSource": key_snapshot(root, "/models/listSource"),
        "caCertPath": key_snapshot(root, "/caCertPath"),
    })
}

fn restore_top_key(object: &mut Map<String, Value>, saved: &Value, snap_key: &str, key: &str) {
    let entry = saved.get(snap_key);
    match entry.and_then(|v| v.get("present")).and_then(Value::as_bool) {
        Some(true) => {
            if let Some(value) = entry.and_then(|v| v.get("value")) {
                object.insert(key.into(), value.clone());
            }
        }
        _ => {
            object.remove(key);
        }
    }
}

fn restore_models_key(models: &mut Map<String, Value>, saved: &Value, snap_key: &str, key: &str) {
    let entry = saved.get(snap_key);
    match entry.and_then(|v| v.get("present")).and_then(Value::as_bool) {
        Some(true) => {
            if let Some(value) = entry.and_then(|v| v.get("value")) {
                models.insert(key.into(), value.clone());
            }
        }
        _ => {
            models.remove(key);
        }
    }
}

pub(crate) fn restore_from_snapshot(original: &str, saved: Option<&Value>) -> Result<String, String> {
    let mut root = parse(original)?;
    let object = root.as_object_mut().ok_or("config.json 顶层不是对象")?;
    if let Some(snap) = saved.filter(|v| v.is_object()) {
        restore_top_key(object, snap, "gateway", "gateway");
        restore_top_key(object, snap, "caCertPath", "caCertPath");
        let need_models = ["defaultModelId", "list", "listSource"].iter().any(|k| {
            snap.get(*k)
                .and_then(|e| e.get("present"))
                .and_then(Value::as_bool)
                == Some(true)
        });
        if need_models || object.get("models").is_some_and(Value::is_object) {
            let models_val = object.entry("models").or_insert_with(|| json!({}));
            if let Some(models_obj) = models_val.as_object_mut() {
                restore_models_key(models_obj, snap, "defaultModelId", "defaultModelId");
                restore_models_key(models_obj, snap, "list", "list");
                restore_models_key(models_obj, snap, "listSource", "listSource");
            }
        }
    } else {
        object.remove("gateway");
        if let Some(models_obj) = object.get_mut("models").and_then(Value::as_object_mut) {
            models_obj.remove("defaultModelId");
            models_obj.remove("list");
            models_obj.remove("listSource");
        }
    }
    if object
        .get("models")
        .and_then(Value::as_object)
        .is_some_and(Map::is_empty)
    {
        object.remove("models");
    }
    render(&root)
}

fn apply_relay_to_root(
    root: &mut Value,
    base: &str,
    token: &str,
    chosen_model: Option<&str>,
    already_ours: bool,
) -> Result<(), String> {
    let object = root.as_object_mut().ok_or("config.json 顶层不是对象")?;
    let clean_base = strip_gateway_base_suffix(base, "openai");
    object.insert(
        "gateway".into(),
        json!({
            "enabled": true,
            "url": clean_base,
            "apiKey": token,
            "wireProtocol": "openai",
        }),
    );
    let models = object.entry("models").or_insert_with(|| json!({}));
    let models_obj = models
        .as_object_mut()
        .ok_or("models 字段不是对象，Jolu 不改写它")?;
    models_obj.remove("list");
    models_obj.insert("listSource".into(), json!(catalog_url(&clean_base)));
    if let Some(model) = chosen_model.map(str::trim).filter(|s| !s.is_empty()) {
        models_obj.insert("defaultModelId".into(), json!(model));
    } else if !already_ours {
        models_obj.remove("defaultModelId");
    }
    Ok(())
}

/// Relay 模式接线：写入 `gateway` + `models.listSource`，若旧版 `~/.antigravity/settings.json` 存在则同步更新。
pub(crate) fn wire(ctx: &WireContext<'_>, original: &str) -> Result<WireEdits, String> {
    let home = crate::creds::home();
    wire_in_home(home.as_deref(), ctx, original)
}

pub(crate) fn wire_in_home(
    home: Option<&Path>,
    ctx: &WireContext<'_>,
    original: &str,
) -> Result<WireEdits, String> {
    let mut root = parse(original)?;
    let already_ours = is_gateway_enabled(original)
        && current_token(original).is_some_and(|t| t.starts_with("jolu-"));
    let mut snapshot = ctx
        .prior_snapshot
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .unwrap_or_else(|| snapshot_of(&root));
    let chosen = ctx
        .chosen
        .model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| ctx.catalog.first().map(|m| m.id.as_str()));

    apply_relay_to_root(&mut root, &ctx.base, &ctx.token, chosen, already_ours)?;
    let next = render(&root)?;

    let mut extra_files = Vec::new();
    if let Some(home) = home {
        let legacy = legacy_config_path(home);
        if legacy.is_file() {
            if let Ok(legacy_orig) = crate::steady::read_to_string(&legacy) {
                if let Ok(mut legacy_root) = parse(&legacy_orig) {
                    if snapshot.get("legacy").is_none() {
                        if let Some(obj) = snapshot.as_object_mut() {
                            obj.insert("legacy".into(), snapshot_of(&legacy_root));
                        }
                    }
                    let legacy_ours = is_gateway_enabled(&legacy_orig)
                        && current_token(&legacy_orig).is_some_and(|t| t.starts_with("jolu-"));
                    if apply_relay_to_root(&mut legacy_root, &ctx.base, &ctx.token, chosen, legacy_ours)
                        .is_ok()
                    {
                        if let Ok(legacy_next) = render(&legacy_root) {
                            extra_files.push((legacy, legacy_next.into_bytes()));
                        }
                    }
                }
            }
        }
    }

    let clean_base = strip_gateway_base_suffix(&ctx.base, "openai");
    let applied = Applied {
        base: clean_base,
        token: Some(ctx.token.clone()),
        model: chosen.map(str::to_string),
        ..Default::default()
    };
    Ok(WireEdits {
        next,
        snapshot: Some(snapshot),
        extra_files,
        applied,
    })
}

/// Relay 模式断开：还原主文件，并在旧版 `settings.json` 存在且指向 Jolu 时同步还原。
pub(crate) fn unwire(
    _agent: &str,
    input: &UnwireInput<'_>,
) -> Result<Option<Vec<(PathBuf, Vec<u8>)>>, String> {
    let original = input.original.as_str();
    let base_ours = current_base(original).is_some_and(|b| is_gateway_value(&b));
    let token_ours = current_token(original).is_some_and(|t| t.starts_with("jolu-"));
    if !base_ours && !token_ours {
        return Ok(None);
    }
    let next = restore_from_snapshot(original, input.saved.as_ref())?;
    let mut writes = vec![(input.path.clone(), next.into_bytes())];

    if let Some(home) = input
        .path
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
    {
        let legacy = legacy_config_path(home);
        if legacy.is_file() {
            if let Ok(legacy_orig) = crate::steady::read_to_string(&legacy) {
                let l_ours = current_base(&legacy_orig).is_some_and(|b| is_gateway_value(&b))
                    || current_token(&legacy_orig).is_some_and(|t| t.starts_with("jolu-"));
                if l_ours {
                    let legacy_snap = input.saved.as_ref().and_then(|s| s.get("legacy"));
                    if let Ok(legacy_next) = restore_from_snapshot(&legacy_orig, legacy_snap) {
                        writes.push((legacy, legacy_next.into_bytes()));
                    }
                }
            }
        }
    }
    Ok(Some(writes))
}

/// Direct / DirectBridge 写盘目标形态。
pub(crate) enum DirectDesktopTarget<'a> {
    NativeOpenAi {
        base: &'a str,
        api_key: &'a str,
        default_model: &'a str,
        models: &'a [ZcodeModel],
    },
    NativeGenai {
        base: &'a str,
        api_key: &'a str,
        default_model: &'a str,
        models: &'a [ZcodeModel],
    },
    Bridge {
        base: &'a str,
        token: &'a str,
        default_model: &'a str,
    },
}

/// 生成 Direct / DirectBridge 模式下的 `config.json` 内容（保留用户插件等无关顶层键）。
pub(crate) fn wire_direct_json(
    original: &str,
    target: &DirectDesktopTarget<'_>,
) -> Result<(String, Value), String> {
    let mut root = parse(original)?;
    let snapshot = snapshot_of(&root);
    let object = root.as_object_mut().ok_or("config.json 顶层不是对象")?;

    match target {
        DirectDesktopTarget::NativeOpenAi {
            base,
            api_key,
            default_model,
            models,
        } => {
            let clean_base = strip_gateway_base_suffix(base, "openai");
            object.insert(
                "gateway".into(),
                json!({
                    "enabled": true,
                    "url": clean_base,
                    "apiKey": api_key,
                    "wireProtocol": "openai",
                }),
            );
            let list: Vec<Value> = models
                .iter()
                .take(ANTIGRAVITY_MENU_MAX)
                .map(|m| {
                    sanitize_model_entry(
                        &m.id,
                        &m.name,
                        (m.context > 0).then_some(m.context),
                        (m.output > 0).then_some(m.output),
                        m.image,
                        true,
                    )
                })
                .collect();
            let models_val = object.entry("models").or_insert_with(|| json!({}));
            let models_obj = models_val
                .as_object_mut()
                .ok_or("models 字段不是对象，Jolu 不改写它")?;
            models_obj.remove("listSource");
            models_obj.insert("defaultModelId".into(), json!(default_model));
            models_obj.insert("list".into(), Value::Array(list));
        }
        DirectDesktopTarget::NativeGenai {
            base,
            api_key,
            default_model,
            models,
        } => {
            let clean_base = strip_gateway_base_suffix(base, "genai");
            object.insert(
                "gateway".into(),
                json!({
                    "enabled": true,
                    "url": clean_base,
                    "apiKey": api_key,
                    "wireProtocol": "genai",
                    "customHeaders": {
                        "x-goog-api-key": api_key,
                    },
                }),
            );
            let models_val = object.entry("models").or_insert_with(|| json!({}));
            let models_obj = models_val
                .as_object_mut()
                .ok_or("models 字段不是对象，Jolu 不改写它")?;
            models_obj.remove("listSource");
            models_obj.insert("defaultModelId".into(), json!(default_model));
            if models.is_empty() {
                models_obj.remove("list");
            } else {
                let list: Vec<Value> = models
                    .iter()
                    .take(ANTIGRAVITY_MENU_MAX)
                    .map(|m| {
                        sanitize_model_entry(
                            &m.id,
                            &m.name,
                            (m.context > 0).then_some(m.context),
                            (m.output > 0).then_some(m.output),
                            m.image,
                            true,
                        )
                    })
                    .collect();
                models_obj.insert("list".into(), Value::Array(list));
            }
        }
        DirectDesktopTarget::Bridge {
            base,
            token,
            default_model,
        } => {
            let clean_base = strip_gateway_base_suffix(base, "openai");
            object.insert(
                "gateway".into(),
                json!({
                    "enabled": true,
                    "url": clean_base,
                    "apiKey": token,
                    "wireProtocol": "openai",
                }),
            );
            let models_val = object.entry("models").or_insert_with(|| json!({}));
            let models_obj = models_val
                .as_object_mut()
                .ok_or("models 字段不是对象，Jolu 不改写它")?;
            models_obj.remove("list");
            models_obj.insert("listSource".into(), json!(catalog_url(&clean_base)));
            models_obj.insert("defaultModelId".into(), json!(default_model));
        }
    }

    Ok((render(&root)?, snapshot))
}

fn resolve_direct_base(
    wire_protocol: &str,
    platform: &str,
    base_url: Option<&str>,
) -> Result<String, String> {
    let raw = base_url.map(str::trim).unwrap_or("");
    if raw.is_empty() {
        return match (wire_protocol, platform) {
            ("genai", "gemini") => Ok("https://generativelanguage.googleapis.com".into()),
            ("openai", "codex") => Ok("https://api.openai.com".into()),
            _ => Err("该连接缺少 API Base URL，请先在供应商页补全".into()),
        };
    }
    Ok(strip_gateway_base_suffix(raw, wire_protocol))
}

/// 生成 Antigravity 桌面端的 Direct / DirectBridge 写盘计划。
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_direct(
    src: &ConnectionSource,
    secret: &str,
    upstream_protocol: &str,
    resolved_base: Option<&str>,
    chosen_model: Option<&str>,
    reusable_snapshot: Option<Value>,
    model_meta: &dyn Fn(&str) -> Option<(Option<i64>, Option<i64>)>,
    bridge: Option<&BridgeTargetMeta<'_>>,
) -> Result<DirectWritePlan, String> {
    let path = wiring_config_path("antigravity-desktop").ok_or("未找到用户目录")?;
    let before = read_optional_bytes(&path)?;
    let original = before
        .as_deref()
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();

    let (models, selected) = build_direct_models(src, chosen_model, model_meta)?;
    let (wire_proto, clean_base) = if bridge.is_some() {
        let base = strip_gateway_base_suffix(resolved_base.unwrap_or_default(), "openai");
        if base.is_empty() {
            return Err("缺少单连接桥接地址".into());
        }
        ("openai", base)
    } else if upstream_protocol == "gemini" {
        let base = resolve_direct_base("genai", &src.platform, resolved_base)?;
        ("genai", base)
    } else {
        let base = resolve_direct_base("openai", &src.platform, resolved_base)?;
        ("openai", base)
    };
    let target = if bridge.is_some() {
        DirectDesktopTarget::Bridge {
            base: &clean_base,
            token: secret,
            default_model: &selected,
        }
    } else if wire_proto == "genai" {
        DirectDesktopTarget::NativeGenai {
            base: &clean_base,
            api_key: secret,
            default_model: &selected,
            models: &models,
        }
    } else {
        DirectDesktopTarget::NativeOpenAi {
            base: &clean_base,
            api_key: secret,
            default_model: &selected,
            models: &models,
        }
    };
    let (next, fresh_snap) = wire_direct_json(&original, &target)?;
    let mut snapshot = reusable_snapshot.unwrap_or(fresh_snap);
    let mut files = vec![ExpectedWrite {
        path: path.clone(),
        expected_before: before,
        next: next.into_bytes(),
    }];

    if let Some(home) = path.parent().and_then(Path::parent).and_then(Path::parent) {
        let legacy = legacy_config_path(home);
        if legacy.is_file() {
            if let Ok(legacy_before) = read_optional_bytes(&legacy) {
                let legacy_orig = legacy_before
                    .as_deref()
                    .map(|b| String::from_utf8_lossy(b).into_owned())
                    .unwrap_or_default();
                if let Ok((legacy_next, legacy_snap)) = wire_direct_json(&legacy_orig, &target) {
                    if snapshot.get("legacy").is_none() {
                        if let Some(obj) = snapshot.as_object_mut() {
                            obj.insert("legacy".into(), legacy_snap);
                        }
                    }
                    files.push(ExpectedWrite {
                        path: legacy,
                        expected_before: legacy_before,
                        next: legacy_next.into_bytes(),
                    });
                }
            }
        }
    }

    let applied = Applied {
        base: clean_base.clone(),
        token: bridge.map(|_| secret.to_string()),
        wiring_mode: Some(if bridge.is_some() {
            WiringMode::DirectBridge
        } else {
            WiringMode::Direct
        }),
        connection_id: Some(src.id.clone()),
        connection_name: Some(src.name.clone()),
        direct_kind: Some("api".into()),
        token_hash: Some(token_fingerprint(secret)),
        provider: Some(wire_proto.to_string()),
        model: Some(selected),
        direct_upstream_protocol: Some(
            bridge
                .map(|b| b.upstream_protocol.to_string())
                .unwrap_or_else(|| upstream_protocol.to_string()),
        ),
        direct_caller_protocol: bridge.map(|b| b.caller_protocol.to_string()),
        direct_base_url: bridge
            .map(|b| b.upstream_base.clone())
            .unwrap_or_else(|| resolved_base.map(str::to_string)),
        ..Default::default()
    };

    Ok(DirectWritePlan {
        files,
        snapshot: Some(snapshot),
        applied,
    })
}

/// 核对当前磁盘 `config.json` 是否与 Direct / DirectBridge 记录一致。
pub(crate) fn check_direct(text: &str, applied: &Applied) -> bool {
    if !is_gateway_enabled(text) {
        return false;
    }
    let Some(expected_hash) = applied.token_hash.as_deref() else {
        return false;
    };
    let tok_ok = current_token(text)
        .is_some_and(|t| token_fingerprint(t.trim()) == expected_hash);
    if !tok_ok {
        return false;
    }
    let proto = applied.provider.as_deref().unwrap_or("openai");
    if current_wire_protocol(text).as_deref() != Some(proto) {
        return false;
    }
    current_base(text).is_some_and(|b| {
        strip_gateway_base_suffix(&b, proto) == strip_gateway_base_suffix(&applied.base, proto)
    })
}

/// 计算 Direct / DirectBridge 断开时的还原计划。
pub(crate) fn plan_unwire_direct(
    path: &Path,
    original: &str,
    saved: Option<Value>,
    record: &WiringRecord,
) -> Result<Option<Vec<UnwireFileAction>>, String> {
    let expected_hash = record.applied().and_then(|a| a.token_hash);
    let matches_token = |token: Option<String>| -> bool {
        token.is_some_and(|t| {
            let trimmed = t.trim();
            trimmed.starts_with("jolu-")
                || expected_hash
                    .as_deref()
                    .is_some_and(|h| token_fingerprint(trimmed) == h)
        })
    };
    if !matches_token(current_token(original)) {
        return Ok(None);
    }
    let next = restore_from_snapshot(original, saved.as_ref())?;
    let mut actions = vec![UnwireFileAction {
        path: path.to_path_buf(),
        next: Some(next.into_bytes()),
    }];

    if let Some(home) = path.parent().and_then(Path::parent).and_then(Path::parent) {
        let legacy = legacy_config_path(home);
        if legacy.is_file() {
            if let Ok(legacy_orig) = crate::steady::read_to_string(&legacy) {
                if matches_token(current_token(&legacy_orig)) {
                    let legacy_snap = saved.as_ref().and_then(|s| s.get("legacy"));
                    if let Ok(legacy_next) = restore_from_snapshot(&legacy_orig, legacy_snap) {
                        actions.push(UnwireFileAction {
                            path: legacy,
                            next: Some(legacy_next.into_bytes()),
                        });
                    }
                }
            }
        }
    }
    Ok(Some(actions))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::wiring::ModelChoice;

    #[test]
    fn strip_base_removes_trailing_protocol_segments() {
        assert_eq!(strip_gateway_base_suffix("http://127.0.0.1:12731/v1/", "openai"), "http://127.0.0.1:12731");
        assert_eq!(strip_gateway_base_suffix("https://api.example.com/v1/chat/completions", "openai"), "https://api.example.com");
        assert_eq!(strip_gateway_base_suffix("https://generativelanguage.googleapis.com/v1beta/", "genai"), "https://generativelanguage.googleapis.com");
        assert_eq!(strip_gateway_base_suffix("https://relay.example/v1beta/openai", "genai"), "https://relay.example");
    }

    #[test]
    fn sanitize_model_entry_enforces_ratio_and_forbids_mime_types() {
        let entry = sanitize_model_entry("deepseek-v4", "DeepSeek V4", Some(48_000), Some(32_000), true, true);
        assert_eq!(entry["maxTokens"], 48_000);
        assert_eq!(entry["maxOutputTokens"], 24_000);
        assert_eq!(entry["supportsImages"], true);
        assert_eq!(entry["supportsThinking"], true);
        assert!(entry.get("supportedMimeTypes").is_none());

        let fallback = sanitize_model_entry("kimi-k3", "", None, None, false, false);
        assert_eq!(fallback["displayName"], "kimi-k3");
        assert!(fallback["maxTokens"].as_i64().unwrap() >= fallback["maxOutputTokens"].as_i64().unwrap() * 2);
    }

    #[test]
    fn relay_wire_and_unwire_preserves_plugins_and_syncs_legacy_settings() {
        let tmp = std::env::temp_dir().join(format!("jolu-agy-desk-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let cfg_path = config_path(&tmp);
        let legacy_path = legacy_config_path(&tmp);
        std::fs::create_dir_all(cfg_path.parent().unwrap()).unwrap();
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
        let original = r#"{
  "plugins": { "gemini-api": { "enabled": true } },
  "sidecars": { "obsidian": {} }
}
"#;
        let legacy_orig = r#"{"userSettings":{"theme":"dark"}}"#;
        std::fs::write(&cfg_path, original).unwrap();
        std::fs::write(&legacy_path, legacy_orig).unwrap();

        let ctx = WireContext {
            agent: "antigravity-desktop",
            base: "http://127.0.0.1:12731/v1".into(),
            token: "jolu-antigravity-desktop.abcd1234".into(),
            instance_short: "abcd1234",
            chosen: ModelChoice {
                model: Some("ds/deepseek-v4"),
                label: None,
                description: None,
                prior_model: None,
                prior_label: None,
                prior_values: &[],
                subagent_model: None,
                tiers: None,
            },
            catalog: &[],
            prior_snapshot: None,
            claude: None,
        };
        let edits = wire_in_home(Some(&tmp), &ctx, original).unwrap();
        let wired_val: Value = serde_json::from_str(&edits.next).unwrap();
        assert_eq!(wired_val["plugins"]["gemini-api"]["enabled"], true);
        assert_eq!(wired_val["gateway"]["enabled"], true);
        assert_eq!(wired_val["gateway"]["url"], "http://127.0.0.1:12731");
        assert_eq!(wired_val["gateway"]["wireProtocol"], "openai");
        assert_eq!(wired_val["models"]["listSource"], "http://127.0.0.1:12731/v1/models?format=antigravity");
        assert_eq!(wired_val["models"]["defaultModelId"], "ds/deepseek-v4");
        assert!(wired_val["models"].get("list").is_none());
        assert_eq!(edits.extra_files.len(), 1);
        assert_eq!(edits.extra_files[0].0, legacy_path);
        std::fs::write(&legacy_path, &edits.extra_files[0].1).unwrap();

        let unwire_writes = unwire(
            "antigravity-desktop",
            &UnwireInput {
                path: cfg_path.clone(),
                original: edits.next.clone(),
                saved: edits.snapshot.clone(),
                port: 12731,
                record: None,
            },
        )
        .unwrap()
        .expect("should unwire");
        assert_eq!(unwire_writes.len(), 2);
        let restored: Value = serde_json::from_slice(&unwire_writes[0].1).unwrap();
        assert_eq!(restored["plugins"]["gemini-api"]["enabled"], true);
        assert!(restored.get("gateway").is_none());
        assert!(restored.get("models").is_none(), "空 models 应清理");

        let legacy_restored: Value = serde_json::from_slice(&unwire_writes[1].1).unwrap();
        assert_eq!(legacy_restored["userSettings"]["theme"], "dark");
        assert!(legacy_restored.get("gateway").is_none());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn direct_native_openai_genai_and_bridge_round_trip() {
        let orig = r#"{"plugins":{"swarm":{"enabled":true}}}"#;
        let models = vec![ZcodeModel {
            id: "deepseek-v4".into(),
            name: "DeepSeek V4".into(),
            context: 64_000,
            output: 32_000,
            image: false,
        }];
        let (openai_json, snap) = wire_direct_json(
            orig,
            &DirectDesktopTarget::NativeOpenAi {
                base: "https://api.deepseek.com/v1",
                api_key: "sk-ds-123",
                default_model: "deepseek-v4",
                models: &models,
            },
        )
        .unwrap();
        let v: Value = serde_json::from_str(&openai_json).unwrap();
        assert_eq!(v["gateway"]["url"], "https://api.deepseek.com");
        assert_eq!(v["gateway"]["wireProtocol"], "openai");
        assert_eq!(v["models"]["list"][0]["modelId"], "deepseek-v4");
        assert_eq!(v["models"]["list"][0]["maxTokens"], 64_000);
        assert_eq!(v["models"]["list"][0]["maxOutputTokens"], 32_000);
        assert!(v["models"].get("listSource").is_none());
        let applied = Applied {
            base: "https://api.deepseek.com".into(),
            token_hash: Some(token_fingerprint("sk-ds-123")),
            provider: Some("openai".into()),
            ..Default::default()
        };
        assert!(check_direct(&openai_json, &applied));

        let (genai_json, _) = wire_direct_json(
            orig,
            &DirectDesktopTarget::NativeGenai {
                base: "https://generativelanguage.googleapis.com/v1beta",
                api_key: "AIza-key",
                default_model: "gemini-4-hydrogen",
                models: &[],
            },
        )
        .unwrap();
        let gv: Value = serde_json::from_str(&genai_json).unwrap();
        assert_eq!(gv["gateway"]["url"], "https://generativelanguage.googleapis.com");
        assert_eq!(gv["gateway"]["wireProtocol"], "genai");
        assert_eq!(gv["gateway"]["customHeaders"]["x-goog-api-key"], "AIza-key");
        assert!(gv["models"].get("list").is_none());

        let (bridge_json, _) = wire_direct_json(
            orig,
            &DirectDesktopTarget::Bridge {
                base: "http://127.0.0.1:12731/direct/antigravity-desktop/v1",
                token: "jolu-direct-antigravity-desktop.xyz",
                default_model: "claude-opus-5-5",
            },
        )
        .unwrap();
        let bv: Value = serde_json::from_str(&bridge_json).unwrap();
        assert_eq!(bv["gateway"]["url"], "http://127.0.0.1:12731/direct/antigravity-desktop");
        assert_eq!(
            bv["models"]["listSource"],
            "http://127.0.0.1:12731/direct/antigravity-desktop/v1/models?format=antigravity"
        );
        assert!(bv["models"].get("list").is_none());

        let restored = restore_from_snapshot(&openai_json, Some(&snap)).unwrap();
        let rv: Value = serde_json::from_str(&restored).unwrap();
        assert_eq!(rv["plugins"]["swarm"]["enabled"], true);
        assert!(rv.get("gateway").is_none());
        assert!(rv.get("models").is_none());
    }
}
