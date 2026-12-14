//! CCS 扩展直连实现：覆盖 `kimi`、`pi`、`dsh`、`qwen`、`openclaw` 五家 API Key 直连的写入计划、状态核对与还原。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::direct::{read_optional_bytes, ConnectionSource, DirectWritePlan, UnwireFileAction};
use super::files::{config_path, dotenv_get, wire_dotenv};
use super::store::{token_fingerprint, Applied, WiringMode, WiringRecord};
use super::{dsh, kimi, openclaw, pi, qwen, ZcodeModel};

const MISSING_BASE_ERROR: &str = "该连接缺少 API Base URL，请先在供应商页补全";
const MISSING_MODEL_ERROR: &str = "请先为该连接选择或填写至少一个模型后再直连";

/// 按协议与平台规范化直连上游地址：OpenAI 无路径段时补 `/v1`，Anthropic / Gemini 去尾 `/`。
pub(crate) fn normalize_direct_base(
    protocol: &str,
    platform: &str,
    base_url: Option<&str>,
) -> Result<String, String> {
    let raw = base_url.map(str::trim).unwrap_or("");
    match protocol {
        "anthropic" => {
            if raw.is_empty() {
                if platform == "claude" {
                    return Ok("https://api.anthropic.com".into());
                }
                return Err(MISSING_BASE_ERROR.into());
            }
            Ok(raw.trim_end_matches('/').to_string())
        }
        "gemini" => {
            if raw.is_empty() {
                if platform == "gemini" {
                    return Ok("https://generativelanguage.googleapis.com".into());
                }
                return Err(MISSING_BASE_ERROR.into());
            }
            Ok(raw.trim_end_matches('/').to_string())
        }
        _ => {
            if raw.is_empty() {
                if platform == "codex" {
                    return Ok("https://api.openai.com/v1".into());
                }
                return Err(MISSING_BASE_ERROR.into());
            }
            let trimmed = raw.trim_end_matches('/');
            if let Ok(url) = reqwest::Url::parse(trimmed) {
                if url.path().is_empty() || url.path() == "/" {
                    return Ok(format!("{trimmed}/v1"));
                }
            }
            Ok(trimmed.to_string())
        }
    }
}

/// 按覆盖模型 → 默认模型 → 连接已有模型清单去重组装直连模型列表。
pub(super) fn build_direct_models(
    src: &ConnectionSource,
    chosen_model: Option<&str>,
    model_meta: &dyn Fn(&str) -> Option<(Option<i64>, Option<i64>)>,
) -> Result<(Vec<ZcodeModel>, String), String> {
    let mut ids: Vec<String> = Vec::new();
    let mut push = |raw: Option<&str>| {
        if let Some(m) = raw.map(str::trim).filter(|s| !s.is_empty()) {
            if !ids.iter().any(|existing| existing == m) {
                ids.push(m.to_string());
            }
        }
    };
    push(chosen_model);
    push(src.model.as_deref());
    for item in &src.models {
        push(Some(item.as_str()));
    }
    if ids.is_empty() {
        return Err(MISSING_MODEL_ERROR.into());
    }
    let selected = ids[0].clone();
    let list = ids
        .into_iter()
        .map(|id| {
            let (ctx, out) = model_meta(&id).unwrap_or((None, None));
            ZcodeModel {
                name: id.clone(),
                id,
                context: ctx.unwrap_or(0),
                output: out.unwrap_or(0),
                image: false,
            }
        })
        .collect();
    Ok((list, selected))
}

fn pi_openclaw_api(protocol: &str) -> &'static str {
    match protocol {
        "anthropic" => "anthropic-messages",
        "gemini" => "google-generative-ai",
        _ => "openai-completions",
    }
}

fn dsh_api(protocol: &str) -> &'static str {
    match protocol {
        "anthropic" => "anthropic-messages",
        _ => "openai-completions",
    }
}

pub(super) struct BridgeTargetMeta<'a> {
    pub caller_protocol: &'a str,
    pub upstream_protocol: &'a str,
    pub upstream_base: Option<String>,
}

fn direct_applied(
    src: &ConnectionSource,
    secret: &str,
    base: String,
    provider: Option<String>,
    model: String,
    upstream_protocol: &str,
    resolved_upstream_base: Option<String>,
    bridge: Option<&BridgeTargetMeta<'_>>,
) -> Applied {
    Applied {
        base,
        token: bridge.map(|_| secret.to_string()),
        wiring_mode: Some(if bridge.is_some() { WiringMode::DirectBridge } else { WiringMode::Direct }),
        connection_id: Some(src.id.clone()),
        connection_name: Some(src.name.clone()),
        direct_kind: Some("api".into()),
        token_hash: Some(token_fingerprint(secret)),
        provider,
        model: Some(model),
        direct_upstream_protocol: Some(
            bridge
                .map(|b| b.upstream_protocol.to_string())
                .unwrap_or_else(|| upstream_protocol.to_string()),
        ),
        direct_caller_protocol: bridge.map(|b| b.caller_protocol.to_string()),
        direct_base_url: bridge
            .map(|b| b.upstream_base.clone())
            .unwrap_or(resolved_upstream_base),
        ..Default::default()
    }
}

fn read_text(path: &Path) -> Result<(Option<Vec<u8>>, String), String> {
    let bytes = read_optional_bytes(path)?;
    let text = bytes
        .as_deref()
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    Ok((bytes, text))
}

pub(super) fn pi_settings_path_for(models_path: &Path) -> Result<PathBuf, String> {
    models_path
        .parent()
        .map(|p| p.join("settings.json"))
        .or_else(|| crate::creds::home().map(|h| pi::settings_path(&h)))
        .ok_or_else(|| "未找到 Pi 配置目录".to_string())
}

fn hash_matches(token: Option<String>, expected_hash: Option<&str>) -> bool {
    let Some(expected) = expected_hash else { return false };
    token.is_some_and(|t| token_fingerprint(t.trim()) == expected)
}

fn base_matches(current: Option<String>, expected_base: &str) -> bool {
    current.is_some_and(|b| b.trim().trim_end_matches('/') == expected_base.trim().trim_end_matches('/'))
}

fn is_our_token(token: Option<&str>, expected_hash: Option<&str>) -> bool {
    token.is_some_and(|raw| {
        let trimmed = raw.trim().trim_matches(['\'', '"']);
        trimmed.starts_with("jolu-")
            || expected_hash.is_some_and(|h| token_fingerprint(trimmed) == h)
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_kimi_direct(
    src: &ConnectionSource,
    secret: &str,
    protocol: &str,
    base_override: Option<&str>,
    chosen_model: Option<&str>,
    reusable: Option<Value>,
    model_meta: &dyn Fn(&str) -> Option<(Option<i64>, Option<i64>)>,
    bridge: Option<&BridgeTargetMeta<'_>>,
) -> Result<DirectWritePlan, String> {
    let base_url = if bridge.is_some() {
        base_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_end_matches('/').to_string())
            .ok_or(MISSING_BASE_ERROR)?
    } else {
        normalize_direct_base(protocol, &src.platform, base_override)?
    };
    let (models, selected) = build_direct_models(src, chosen_model, model_meta)?;
    let path = config_path("kimi").ok_or("未找到 Kimi 配置目录")?;
    let (orig_bytes, orig_text) = read_text(&path)?;
    let legacy = crate::creds::home().is_some_and(|home| kimi::kimi_dir(&home).1);
    let provider_type = if protocol == "anthropic" { "anthropic" } else { "kimi" };
    let next = kimi::kimi_wire_with_type(
        &orig_text,
        &base_url,
        secret,
        provider_type,
        Some(&selected),
        &models,
        legacy,
    )?;
    let computed_snap = kimi::kimi_snapshot(&orig_text);
    let upstream_base_rec = Some(base_url.clone());
    Ok(DirectWritePlan {
        files: vec![super::files::ExpectedWrite { path, expected_before: orig_bytes, next: next.into_bytes() }],
        snapshot: reusable.or(computed_snap),
        applied: direct_applied(
            src,
            secret,
            base_url,
            Some(provider_type.into()),
            selected,
            protocol,
            upstream_base_rec,
            bridge,
        ),
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_pi_direct(
    src: &ConnectionSource,
    secret: &str,
    protocol: &str,
    base_override: Option<&str>,
    chosen_model: Option<&str>,
    reusable: Option<Value>,
    model_meta: &dyn Fn(&str) -> Option<(Option<i64>, Option<i64>)>,
    bridge: Option<&BridgeTargetMeta<'_>>,
) -> Result<DirectWritePlan, String> {
    let base_url = if bridge.is_some() {
        base_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_end_matches('/').to_string())
            .ok_or(MISSING_BASE_ERROR)?
    } else {
        normalize_direct_base(protocol, &src.platform, base_override)?
    };
    let (models, selected) = build_direct_models(src, chosen_model, model_meta)?;
    let api = pi_openclaw_api(protocol);
    let models_path = config_path("pi").ok_or("未找到 Pi 配置目录")?;
    let settings_path = pi_settings_path_for(&models_path)?;
    let (orig_models_bytes, orig_models) = read_text(&models_path)?;
    let (orig_settings_bytes, orig_settings) = read_text(&settings_path)?;
    let (models_next, settings_next, computed_snap) = pi::wire_direct(
        &orig_models,
        &orig_settings,
        &base_url,
        api,
        secret,
        &src.name,
        Some(&selected),
        &models,
    )?;
    let upstream_base_rec = Some(base_url.clone());
    Ok(DirectWritePlan {
        files: vec![
            super::files::ExpectedWrite {
                path: settings_path,
                expected_before: orig_settings_bytes,
                next: settings_next.into_bytes(),
            },
            super::files::ExpectedWrite {
                path: models_path,
                expected_before: orig_models_bytes,
                next: models_next.into_bytes(),
            },
        ],
        snapshot: reusable.or(computed_snap),
        applied: direct_applied(
            src,
            secret,
            base_url,
            Some(api.into()),
            selected,
            protocol,
            upstream_base_rec,
            bridge,
        ),
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_qwen_direct(
    src: &ConnectionSource,
    secret: &str,
    protocol: &str,
    base_override: Option<&str>,
    chosen_model: Option<&str>,
    reusable: Option<Value>,
    prior_applied: Option<&Applied>,
    model_meta: &dyn Fn(&str) -> Option<(Option<i64>, Option<i64>)>,
    bridge: Option<&BridgeTargetMeta<'_>>,
) -> Result<DirectWritePlan, String> {
    let base_url = if bridge.is_some() {
        base_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_end_matches('/').to_string())
            .ok_or(MISSING_BASE_ERROR)?
    } else {
        normalize_direct_base(protocol, &src.platform, base_override)?
    };
    let (models, selected) = build_direct_models(src, chosen_model, model_meta)?;
    let path = config_path("qwen").ok_or("未找到 Qwen 配置目录")?;
    let (orig_bytes, orig_text) = read_text(&path)?;
    let computed_snap = qwen::snapshot_direct(&orig_text, prior_applied.and_then(|a| a.token_hash.as_deref()));
    let next = qwen::wire_direct(&orig_text, &base_url, secret, Some(&selected), &models)?;
    let upstream_base_rec = Some(base_url.clone());
    Ok(DirectWritePlan {
        files: vec![super::files::ExpectedWrite { path, expected_before: orig_bytes, next: next.into_bytes() }],
        snapshot: reusable.or(computed_snap),
        applied: direct_applied(
            src,
            secret,
            base_url,
            Some("openai".into()),
            selected,
            protocol,
            upstream_base_rec,
            bridge,
        ),
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_openclaw_direct(
    src: &ConnectionSource,
    secret: &str,
    protocol: &str,
    base_override: Option<&str>,
    chosen_model: Option<&str>,
    reusable: Option<Value>,
    model_meta: &dyn Fn(&str) -> Option<(Option<i64>, Option<i64>)>,
    bridge: Option<&BridgeTargetMeta<'_>>,
) -> Result<DirectWritePlan, String> {
    let base_url = if bridge.is_some() {
        base_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_end_matches('/').to_string())
            .ok_or(MISSING_BASE_ERROR)?
    } else {
        normalize_direct_base(protocol, &src.platform, base_override)?
    };
    let (models, selected) = build_direct_models(src, chosen_model, model_meta)?;
    let api = pi_openclaw_api(protocol);
    let path = config_path("openclaw").ok_or("未找到 OpenClaw 配置目录")?;
    let (orig_bytes, orig_text) = read_text(&path)?;
    let computed_snap = openclaw::snapshot(&orig_text);
    let next = openclaw::wire(&orig_text, &base_url, api, secret, Some(&selected), &models)?;
    let upstream_base_rec = Some(base_url.clone());
    Ok(DirectWritePlan {
        files: vec![super::files::ExpectedWrite { path, expected_before: orig_bytes, next: next.into_bytes() }],
        snapshot: reusable.or(computed_snap),
        applied: direct_applied(
            src,
            secret,
            base_url,
            Some(api.into()),
            selected,
            protocol,
            upstream_base_rec,
            bridge,
        ),
    })
}

fn yaml_scalar(raw: &str) -> String {
    serde_json::to_string(raw).unwrap_or_else(|_| "\"Jolu\"".into())
}

fn dsh_direct_route_block(exact_base_url: &str, api: &str, display_name: &str, models: &[ZcodeModel]) -> Vec<String> {
    let label = if display_name.trim().is_empty() { "Jolu" } else { display_name.trim() };
    let mut lines = vec![
        format!("      {}:", dsh::DSH_PROVIDER),
        format!("        displayName: {}", yaml_scalar(label)),
        format!("        apiKeyEnv: {}", dsh::DSH_KEY_ENV),
        format!("        api: {api}"),
        format!("        baseURL: {}", exact_base_url.trim_end_matches('/')),
        "        models:".to_string(),
    ];
    for entry in models {
        lines.push(format!("          - id: {}", entry.id));
        lines.push(format!("            name: {}", yaml_scalar(&entry.name)));
        if entry.context > 0 {
            lines.push(format!("            contextWindow: {}", entry.context));
        }
        if entry.output > 0 {
            lines.push(format!("            maxTokens: {}", dsh::dsh_max_tokens(entry.context, entry.output)));
        }
        if entry.image {
            lines.push("            input: [text, image]".to_string());
        }
    }
    lines
}

fn dsh_put_direct_route(item: &mut dsh::DshItem, block: Vec<String>) {
    if dsh::dsh_find(std::slice::from_ref(item), "llm-pi-ai").is_none() {
        item.id = "llm-pi-ai".to_string();
        item.lines = vec![
            "- id: llm-pi-ai # jolu".to_string(),
            "  name: \"@deepseek-ai/dsh-llm-pi-ai\"".to_string(),
            "  config:".to_string(),
            "    providers:".to_string(),
        ];
        item.lines.extend(block);
        return;
    }
    let Some((config_at, _)) = dsh::dsh_block_range(&item.lines, 2, "config") else {
        item.lines.push("  config:".to_string());
        item.lines.push("    providers:".to_string());
        item.lines.extend(block);
        return;
    };
    let Some((prov_at, prov_end)) = dsh::dsh_block_range(&item.lines, 4, "providers") else {
        let mut lines = item.lines[..=config_at].to_vec();
        lines.push("    providers:".to_string());
        lines.extend(block);
        lines.extend(item.lines[config_at + 1..].to_vec());
        item.lines = lines;
        return;
    };
    if let Some((s, e)) = dsh::dsh_block_range(&item.lines[prov_at..=prov_end], 6, dsh::DSH_PROVIDER)
        .map(|(s, e)| (prov_at + s, prov_at + e))
    {
        let mut lines = item.lines[..s].to_vec();
        lines.extend(block);
        lines.extend(item.lines[e + 1..].to_vec());
        item.lines = lines;
    } else {
        let insert_at = prov_end + 1;
        let mut lines = item.lines[..insert_at].to_vec();
        lines.extend(block);
        lines.extend(item.lines[insert_at..].to_vec());
        item.lines = lines;
    }
}

fn dsh_direct_patch_wire(
    text: &str,
    exact_base_url: &str,
    api: &str,
    display_name: &str,
    selected: &str,
    models: &[ZcodeModel],
) -> String {
    let (head, mut items) = dsh::dsh_parse(text);
    if items.is_empty() && !text.trim().is_empty() {
        return text.to_string();
    }
    let block = dsh_direct_route_block(exact_base_url, api, display_name, models);
    match dsh::dsh_find(&items, "llm-pi-ai") {
        Some(at) => dsh_put_direct_route(&mut items[at], block),
        None => {
            let mut item = dsh::DshItem {
                id: "llm-pi-ai".to_string(),
                lines: vec!["- id: llm-pi-ai # jolu".to_string(), "  name: \"@deepseek-ai/dsh-llm-pi-ai\"".to_string()],
            };
            dsh_put_direct_route(&mut item, block);
            items.push(item);
        }
    }
    dsh::dsh_put_default(&mut items, selected);
    dsh::dsh_join(&head, &items, crate::gateway::yaml_lines::item_indent(text))
}

fn dsh_direct_snapshot(text: &str, prior_base: Option<&str>) -> Option<Value> {
    let (_, items) = dsh::dsh_parse(text);
    let default = dsh::dsh_find(&items, "agent-default-model")
        .filter(|&at| !dsh::dsh_item_ours(&items[at]))
        .map(|at| Value::Array(items[at].lines.iter().map(|l| json!(l)).collect()));
    let route = dsh::dsh_find(&items, "llm-pi-ai").and_then(|at| {
        let lines = &items[at].lines;
        let (prov_at, prov_end) = dsh::dsh_block_range(lines, 4, "providers")?;
        let (s, e) = dsh::dsh_block_range(&lines[prov_at..=prov_end], 6, dsh::DSH_PROVIDER)
            .map(|(s, e)| (prov_at + s, prov_at + e))?;
        let base = lines[s..=e].iter().find_map(|line| {
            line.trim_start()
                .strip_prefix("baseURL:")
                .map(|v| v.trim().trim_matches(['\'', '"']).to_string())
        });
        let ours_before = base.as_deref().is_some_and(|b| {
            super::is_gateway_value(b)
                || prior_base.is_some_and(|pb| b.trim_end_matches('/') == pb.trim().trim_end_matches('/'))
        });
        (!ours_before).then(|| Value::Array(lines[s..=e].iter().map(|l| json!(l)).collect()))
    });
    (default.is_some() || route.is_some()).then(|| json!({ "default": default, "route": route }))
}

fn dsh_creds_strip(text: &str, expected_hash: Option<&str>) -> String {
    let prefix = format!("  {}: ", dsh::DSH_KEY_ENV);
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(value) = line.strip_prefix(&prefix) {
            if is_our_token(Some(value), expected_hash) {
                continue;
            }
        }
        out.push(line.to_string());
    }
    let mut joined = out.join("\n");
    if !joined.is_empty() && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

pub(super) fn dsh_route_api(items: &[dsh::DshItem]) -> Option<String> {
    let at = dsh::dsh_find(items, "llm-pi-ai")?;
    let lines = &items[at].lines;
    let (prov_at, prov_end) = dsh::dsh_block_range(lines, 4, "providers")?;
    let (s, e) = dsh::dsh_block_range(&lines[prov_at..=prov_end], 6, dsh::DSH_PROVIDER)
        .map(|(s, e)| (prov_at + s, prov_at + e))?;
    lines[s..=e].iter().find_map(|line| {
        line.trim_start()
            .strip_prefix("api:")
            .map(|v| v.trim().trim_matches(['\'', '"']).to_string())
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_dsh_direct(
    src: &ConnectionSource,
    secret: &str,
    protocol: &str,
    base_override: Option<&str>,
    chosen_model: Option<&str>,
    reusable: Option<Value>,
    prior_applied: Option<&Applied>,
    model_meta: &dyn Fn(&str) -> Option<(Option<i64>, Option<i64>)>,
    bridge: Option<&BridgeTargetMeta<'_>>,
) -> Result<DirectWritePlan, String> {
    let base_url = if bridge.is_some() {
        base_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_end_matches('/').to_string())
            .ok_or(MISSING_BASE_ERROR)?
    } else {
        normalize_direct_base(protocol, &src.platform, base_override)?
    };
    let (models, selected) = build_direct_models(src, chosen_model, model_meta)?;
    let api = dsh_api(protocol);
    let home = crate::creds::home().ok_or("未找到用户目录")?;
    let dir = dsh::dsh_dir(&home);
    let main_path = config_path("dsh").ok_or("未找到 DeepSeek Harness 配置目录")?;
    let profiles = dsh::dsh_profiles(&dir);
    let target_profiles = if profiles.is_empty() { vec![main_path] } else { profiles };
    let prior_base = prior_applied.map(|a| a.base.as_str());
    let prior_hash = prior_applied.and_then(|a| a.token_hash.as_deref());

    let mut writes = Vec::new();
    let mut snapshots = Vec::new();
    for path in &target_profiles {
        let (orig_bytes, orig_text) = read_text(path)?;
        if let Some(snap) = dsh_direct_snapshot(&orig_text, prior_base) {
            snapshots.push(json!({ "path": path.to_string_lossy(), "default": snap["default"], "route": snap["route"] }));
        }
        let next = dsh_direct_patch_wire(&orig_text, &base_url, api, &src.name, &selected, &models);
        writes.push(super::files::ExpectedWrite { path: path.clone(), expected_before: orig_bytes, next: next.into_bytes() });
    }

    let env_path = dir.join(".env");
    let (orig_env_bytes, orig_env_text) = read_text(&env_path)?;
    let env_saved = dotenv_get(&orig_env_text, dsh::DSH_KEY_ENV)
        .filter(|v| !is_our_token(Some(v.as_str()), prior_hash));
    let env_next = wire_dotenv(&orig_env_text, dsh::DSH_KEY_ENV, Some(secret));
    writes.push(super::files::ExpectedWrite { path: env_path, expected_before: orig_env_bytes, next: env_next.into_bytes() });

    let creds_path = dir.join(".credentials.yaml");
    let (orig_creds_bytes, orig_creds_text) = read_text(&creds_path)?;
    let creds_saved = dsh::creds_refs_value(&orig_creds_text, dsh::DSH_KEY_ENV)
        .filter(|v| !is_our_token(Some(v.as_str()), prior_hash));
    let creds_next = dsh::dsh_creds_wire(&orig_creds_text, secret)?;
    if creds_next != orig_creds_text {
        writes.push(super::files::ExpectedWrite { path: creds_path, expected_before: orig_creds_bytes, next: creds_next.into_bytes() });
    }

    let computed_snap = (!snapshots.is_empty() || env_saved.is_some() || creds_saved.is_some())
        .then(|| json!({ "files": snapshots, "env": env_saved, "creds": creds_saved }));
    let upstream_base_rec = Some(base_url.clone());
    Ok(DirectWritePlan {
        files: writes,
        snapshot: reusable.or(computed_snap),
        applied: direct_applied(
            src,
            secret,
            base_url,
            Some(api.into()),
            selected,
            protocol,
            upstream_base_rec,
            bridge,
        ),
    })
}

pub(crate) fn check_kimi_direct(text: &str, applied: &Applied) -> bool {
    if !hash_matches(kimi::kimi_current_token(text), applied.token_hash.as_deref()) {
        return false;
    }
    if !base_matches(kimi::kimi_current_base(text), &applied.base) || !kimi::kimi_default_model_ours(text) {
        return false;
    }
    if let Some(expected_type) = applied.provider.as_deref() {
        let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else { return false };
        let current_type = kimi::kimi_provider_read(&doc).and_then(|t| t.get("type")).and_then(|v| v.as_str());
        if current_type != Some(expected_type) {
            return false;
        }
    }
    true
}

pub(crate) fn check_pi_direct(text: &str, applied: &Applied) -> bool {
    if !hash_matches(pi::current_token(text), applied.token_hash.as_deref()) {
        return false;
    }
    if !base_matches(pi::current_base(text), &applied.base) {
        return false;
    }
    if let Some(expected_api) = applied.provider.as_deref() {
        let Ok(root) = serde_json::from_str::<Value>(text) else { return false };
        if root.pointer("/providers/jolu/api").and_then(Value::as_str) != Some(expected_api) {
            return false;
        }
    }
    let Some(models_path) = config_path("pi") else { return false };
    let Ok(settings_path) = pi_settings_path_for(&models_path) else { return false };
    let settings_text = crate::steady::read_to_string(&settings_path).unwrap_or_default();
    pi::selected_ours(&settings_text)
}

pub(crate) fn check_dsh_direct(text: &str, applied: &Applied) -> bool {
    let (_, items) = dsh::dsh_parse(text);
    if dsh::dsh_default_model(&items).is_none() || !base_matches(dsh::dsh_route_base(&items), &applied.base) {
        return false;
    }
    if let Some(expected_api) = applied.provider.as_deref() {
        if dsh_route_api(&items).as_deref() != Some(expected_api) {
            return false;
        }
    }
    let Some(home) = crate::creds::home() else { return false };
    hash_matches(dsh::current_token(&home), applied.token_hash.as_deref())
}

pub(crate) fn check_qwen_direct(text: &str, applied: &Applied) -> bool {
    if !hash_matches(qwen::current_token(text), applied.token_hash.as_deref()) {
        return false;
    }
    if !base_matches(qwen::current_base(text), &applied.base) {
        return false;
    }
    let Ok(root) = serde_json::from_str::<Value>(text) else { return false };
    if root.pointer("/security/auth/selectedType").and_then(Value::as_str) != Some("openai") {
        return false;
    }
    let Some(model_name) = root.pointer("/model/name").and_then(Value::as_str) else { return false };
    root.pointer("/modelProviders/openai")
        .and_then(Value::as_array)
        .is_some_and(|list| {
            list.iter().any(|entry| {
                entry.get("envKey").and_then(Value::as_str) == Some(qwen::QWEN_ENV_KEY)
                    && entry.get("id").and_then(Value::as_str) == Some(model_name)
            })
        })
}

pub(crate) fn check_openclaw_direct(text: &str, applied: &Applied) -> bool {
    if !hash_matches(openclaw::current_token(text), applied.token_hash.as_deref()) {
        return false;
    }
    if !base_matches(openclaw::current_base(text), &applied.base) || !openclaw::selected_ours(text) {
        return false;
    }
    applied
        .provider
        .as_deref()
        .is_none_or(|api| openclaw::current_api(text).as_deref() == Some(api))
}

pub(crate) fn plan_unwire_extra_direct(
    agent: &str,
    path: &Path,
    original: &str,
    saved: Option<Value>,
    record: &WiringRecord,
) -> Result<Option<Vec<UnwireFileAction>>, String> {
    let applied = record.applied();
    let expected_hash = applied.as_ref().and_then(|a| a.token_hash.as_deref());
    match agent {
        "kimi" => {
            if !is_our_token(kimi::kimi_current_token(original).as_deref(), expected_hash) {
                return Ok(None);
            }
            let next = kimi::kimi_restore(original, saved.as_ref())?;
            Ok(Some(vec![UnwireFileAction { path: path.to_path_buf(), next: Some(next.into_bytes()) }]))
        }
        "pi" => {
            if !is_our_token(pi::current_token(original).as_deref(), expected_hash) {
                return Ok(None);
            }
            let settings_path = pi_settings_path_for(path)?;
            let settings_text = crate::steady::read_optional(&settings_path)
                .map_err(|e| format!("读取 {} 失败：{e}", settings_path.display()))?
                .unwrap_or_default();
            let (models_next, settings_next) = pi::restore(original, &settings_text, saved.as_ref())?;
            let mut files = vec![UnwireFileAction { path: path.to_path_buf(), next: Some(models_next.into_bytes()) }];
            if settings_next != settings_text {
                files.push(UnwireFileAction { path: settings_path, next: Some(settings_next.into_bytes()) });
            }
            Ok(Some(files))
        }
        "qwen" => {
            if !is_our_token(qwen::current_token(original).as_deref(), expected_hash) {
                return Ok(None);
            }
            let next = qwen::restore_direct(original, saved.as_ref(), expected_hash)?;
            Ok(Some(vec![UnwireFileAction { path: path.to_path_buf(), next: Some(next.into_bytes()) }]))
        }
        "openclaw" => {
            if !is_our_token(openclaw::current_token(original).as_deref(), expected_hash) {
                return Ok(None);
            }
            let next = openclaw::restore(original, saved.as_ref())?;
            Ok(Some(vec![UnwireFileAction { path: path.to_path_buf(), next: Some(next.into_bytes()) }]))
        }
        "dsh" => unwire_dsh_direct(path, original, saved.as_ref(), applied.as_ref()),
        _ => Ok(None),
    }
}

fn unwire_dsh_direct(
    main_path: &Path,
    main_original: &str,
    saved: Option<&Value>,
    applied: Option<&Applied>,
) -> Result<Option<Vec<UnwireFileAction>>, String> {
    let home = crate::creds::home().ok_or("未找到用户目录")?;
    let dir = dsh::dsh_dir(&home);
    let expected_hash = applied.and_then(|a| a.token_hash.as_deref());
    let env_path = dir.join(".env");
    let env_text = crate::steady::read_optional(&env_path).ok().flatten().unwrap_or_default();
    let env_ours = is_our_token(dsh::dsh_current_token(&env_text).as_deref(), expected_hash);
    let (_, main_items) = dsh::dsh_parse(main_original);
    let base_ours = applied.is_some_and(|a| base_matches(dsh::dsh_route_base(&main_items), &a.base));
    if !env_ours && !base_ours {
        return Ok(None);
    }

    let profiles = dsh::dsh_profiles(&dir);
    let target_profiles = if profiles.is_empty() { vec![main_path.to_path_buf()] } else { profiles };
    let per_file = |path: &Path| {
        saved
            .and_then(|s| s.get("files"))
            .and_then(Value::as_array)
            .and_then(|list| list.iter().find(|entry| entry.get("path").and_then(Value::as_str).is_some_and(|p| p == path.to_string_lossy())))
    };
    let mut actions = Vec::new();
    for profile_path in target_profiles {
        let text = crate::steady::read_optional(&profile_path).ok().flatten().unwrap_or_default();
        if text.trim().is_empty() {
            continue;
        }
        let next = dsh::dsh_patch_restore(&text, per_file(&profile_path))?;
        if next != text {
            actions.push(UnwireFileAction { path: profile_path, next: Some(next.into_bytes()) });
        }
    }
    if env_ours {
        let saved_env = saved.and_then(|s| s.get("env")).and_then(Value::as_str);
        let next_env = wire_dotenv(&env_text, dsh::DSH_KEY_ENV, saved_env);
        if next_env != env_text {
            actions.push(UnwireFileAction { path: env_path, next: Some(next_env.into_bytes()) });
        }
    }
    let creds_path = dir.join(".credentials.yaml");
    if let Ok(Some(creds_text)) = crate::steady::read_optional(&creds_path) {
        let creds_ours = is_our_token(dsh::creds_refs_value(&creds_text, dsh::DSH_KEY_ENV).as_deref(), expected_hash);
        if creds_ours {
            let next_creds = match saved.and_then(|s| s.get("creds")).and_then(Value::as_str) {
                Some(orig) => dsh::dsh_creds_wire(&creds_text, orig)?,
                None => dsh_creds_strip(&creds_text, expected_hash),
            };
            if next_creds != creds_text {
                actions.push(UnwireFileAction { path: creds_path, next: Some(next_creds.into_bytes()) });
            }
        }
    }
    Ok(Some(actions))
}
