//! 直连单一供应商（Direct Mode）的 CLI 配置编排与状态核对。
//!
//! 对齐 CCS 核心四家工具：`claude-code`、`codex`、`gemini`、`opencode`。
//! 与网关中转（Relay）共用 `agent_wiring` 表、`specs` 注册表与加解密快照机制，
//! 绝不向 `settings` 或 `agent_wiring.applied_json` / `token` 落盘任何明文密钥。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::Value;

use super::files::{config_path, decrypt_snapshot_value, ExpectedWrite};
use super::specs::{spec, DirectFlavor};
use super::store::{token_fingerprint, Applied, TierModels, WiringMode, WiringRecord};
use super::{claude, codex, gemini_opencode};

/// 供前端「选择直连来源」展示的候选连接视图（不含明文凭证）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct DirectCandidate {
    pub connection_id: String,
    pub name: String,
    pub platform: String,
    pub kind: String,
    pub protocol: Option<String>,
    #[serde(default)]
    pub supported_protocols: Vec<String>,
    #[serde(default)]
    pub protocol_urls: HashMap<String, String>,
    pub base_url: Option<String>,
    pub masked: Option<String>,
    pub default_model: Option<String>,
    pub models: Vec<String>,
    pub compatible: bool,
    pub reason: Option<String>,
    /// `"native"` | `"bridge"` | `"none"`
    pub transport: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bridge_upstream_protocol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bridge_caller_protocol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bridge_reason: Option<String>,
    pub active: bool,
}

/// 直连写入（或预览）计划：在统一锁与 TOCTOU 保护下原子落盘。
pub(crate) struct DirectWritePlan {
    pub files: Vec<ExpectedWrite>,
    pub snapshot: Option<Value>,
    pub applied: Applied,
}

/// 直连断开时的单文件还原动作（`next == None` 表示删除原来不存在的文件）。
pub(crate) struct UnwireFileAction {
    pub path: PathBuf,
    pub next: Option<Vec<u8>>,
}

pub(crate) struct ConnectionSource {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) platform: String,
    pub(crate) kind: String,
    pub(crate) secret: Option<String>,
    pub(crate) base_url: Option<String>,
    pub(crate) protocol: Option<String>,
    pub(crate) supported_protocols: Vec<String>,
    pub(crate) protocol_urls: HashMap<String, String>,
    pub(crate) has_explicit_supported_protocols: bool,
    pub(crate) masked: String,
    pub(crate) status: String,
    pub(crate) model: Option<String>,
    pub(crate) models: Vec<String>,
}

pub(crate) fn load_source_list(conn: &Connection) -> Vec<ConnectionSource> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, name, platform, kind, secret, base_url, protocol, masked, status, model, models_json, supported_protocols_json, protocol_urls_json
         FROM connections
         ORDER BY created_ms ASC, id ASC",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        let platform: String = row.get(2)?;
        let kind: String = row.get(3)?;
        let base_url = crate::connections::normalized_base(&platform, &kind, row.get(5)?);
        let protocol: Option<String> = row.get(6)?;
        let default_model: Option<String> = row.get(9)?;
        let models_json: Option<String> = row.get(10)?;
        let sp_json: Option<String> = row.get(11)?;
        let pu_json: Option<String> = row.get(12)?;
        let has_explicit_supported_protocols = sp_json.as_deref().is_some_and(|s| !s.trim().is_empty());
        let supported_protocols = crate::connections::parse_supported_protocols(
            &platform,
            protocol.as_deref(),
            sp_json.as_deref(),
        );
        let protocol_urls = crate::connections::parse_protocol_urls(pu_json.as_deref());
        let mut models = Vec::new();
        if let Some(m) = default_model.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            models.push(m.to_string());
        }
        if let Some(raw) = models_json {
            if let Ok(parsed) = serde_json::from_str::<Vec<String>>(&raw) {
                for item in parsed {
                    let trimmed = item.trim();
                    if !trimmed.is_empty() && !models.iter().any(|e| e == trimmed) {
                        models.push(trimmed.to_string());
                    }
                }
            }
        }
        Ok(ConnectionSource {
            id: row.get(0)?,
            name: row.get(1)?,
            platform,
            kind,
            secret: row.get(4)?,
            base_url,
            protocol,
            supported_protocols,
            protocol_urls,
            has_explicit_supported_protocols,
            masked: row.get(7)?,
            status: row.get(8)?,
            model: default_model,
            models,
        })
    }) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok).collect()
}

pub(crate) fn load_source_by_id(conn: &Connection, connection_id: &str) -> Result<ConnectionSource, String> {
    load_source_list(conn)
        .into_iter()
        .find(|s| s.id == connection_id)
        .ok_or_else(|| "所选连接不存在".to_string())
}

/// 列出 9 款可直连 Agent 的全部有效 API 供应商与自身官方订阅，按激活 -> native -> bridge -> 不可用置底排序。
pub fn direct_candidates(conn: &Connection, agent: &str) -> Vec<DirectCandidate> {
    let sources = load_source_list(conn);
    super::direct_bridge::build_direct_candidates(conn, agent, &sources)
}

pub(super) fn read_optional_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match crate::steady::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("读取 {} 失败：{error}", path.display())),
    }
}

pub(super) fn codex_auth_path_for(toml_path: &Path) -> Result<PathBuf, String> {
    toml_path
        .parent()
        .map(|p| p.join("auth.json"))
        .or_else(|| crate::creds::codex_dir().map(|d| d.join("auth.json")))
        .ok_or_else(|| "未找到 Codex 配置目录".to_string())
}

pub(super) fn gemini_settings_path_for(env_path: &Path) -> Result<PathBuf, String> {
    env_path
        .parent()
        .map(|p| p.join("settings.json"))
        .or_else(gemini_opencode::gemini_settings_path)
        .ok_or_else(|| "未找到 Gemini 配置目录".to_string())
}

fn claude_home_files_for(settings_path: &Path) -> Option<(PathBuf, PathBuf)> {
    let claude_dir = settings_path.parent()?;
    let user_home = claude_dir.parent()?;
    Some((claude_dir.join(".credentials.json"), user_home.join(".claude.json")))
}

fn decode_prior_snapshot(prior_snapshot: Option<&str>) -> Result<Option<Value>, String> {
    let Some(raw) = prior_snapshot.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let val: Value = serde_json::from_str(raw).map_err(|error| format!("解析接线快照失败：{error}"))?;
    decrypt_snapshot_value(&val).map(Some)
}

/// 构建只包含当前直连供应商自身模型的 `ClaudeExtras`，不混入其他网关账号模型。
pub(super) fn build_direct_claude_extras(
    conn_models: &[String],
    chosen_model: Option<&str>,
    subagent_model: Option<&str>,
    tiers: Option<&TierModels>,
    previous: Option<&Applied>,
    model_meta: &dyn Fn(&str) -> Option<(Option<i64>, Option<i64>)>,
    long_context: &str,
    effort_level: Option<String>,
) -> claude::ClaudeExtras {
    let mut first = Vec::new();
    let push_bare = |target: &mut Vec<String>, m: Option<&str>| {
        if let Some(m) = m.map(str::trim).filter(|s| !s.is_empty()) {
            let (bare, _) = super::store::split_tier_value(m);
            let clean = bare.trim().trim_end_matches("[1m]").trim_end_matches("[1M]").trim();
            if !clean.is_empty() && !target.iter().any(|e| e == clean) {
                target.push(clean.to_string());
            }
        }
    };
    push_bare(&mut first, chosen_model);
    push_bare(&mut first, subagent_model);
    if let Some(t) = tiers {
        for slot in [t.opus.as_deref(), t.sonnet.as_deref(), t.haiku.as_deref(), t.fable.as_deref(), t.auto_mode.as_deref()] {
            push_bare(&mut first, slot);
        }
    }
    let mut all = first.clone();
    for m in conn_models {
        push_bare(&mut all, Some(m));
    }
    let capabilities = crate::gateway::escape::capabilities_declaration(&first, &all);
    let meta = chosen_model.and_then(model_meta);
    let context_window = meta.and_then(|(ctx, _)| ctx).filter(|v| *v > 0);
    claude::ClaudeExtras {
        max_output: meta.and_then(|(_, out)| out).filter(|v| *v > 0),
        context_window,
        compact_window: crate::gateway::escape::compact_window(long_context, context_window),
        capabilities,
        previous: previous.map(|a| a.extra_env.clone()).unwrap_or_default(),
        effort_level,
        previous_effort: previous.and_then(|a| a.effort_level.clone()),
    }
}

#[allow(clippy::too_many_arguments)]
fn plan_claude_api_direct(
    src: &ConnectionSource,
    secret: &str,
    resolved_base: Option<&str>,
    chosen_model: Option<String>,
    subagent_model: Option<&str>,
    tiers: Option<&TierModels>,
    long_context: &str,
    effort_level: Option<String>,
    reusable: Option<Value>,
    prior_applied: Option<&Applied>,
    model_meta: &dyn Fn(&str) -> Option<(Option<i64>, Option<i64>)>,
) -> Result<DirectWritePlan, String> {
    let effective_base = crate::connections::normalized_base(
        &src.platform,
        &src.kind,
        resolved_base.map(str::to_string),
    );
    let path = config_path("claude-code").ok_or("未找到用户目录")?;
    let orig_bytes = read_optional_bytes(&path)?;
    let orig_text = orig_bytes.as_deref().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
    let prev_values = prior_applied.map(Applied::written_values).unwrap_or_default();
    let computed_snap = (!orig_text.trim().is_empty()).then(|| {
        claude::claude_snapshot_direct(
            &orig_text,
            prior_applied.and_then(|a| a.model.as_deref()),
            prior_applied.and_then(|a| a.label.as_deref()),
            &prev_values,
            prior_applied.map(|a| a.base.as_str()),
            prior_applied.and_then(|a| a.token_hash.as_deref()),
        )
    }).flatten();
    let extras = build_direct_claude_extras(
        &src.models,
        chosen_model.as_deref(),
        subagent_model,
        tiers,
        prior_applied,
        model_meta,
        long_context,
        effort_level.clone(),
    );
    let next_text = claude::claude_wire_direct(
        &orig_text,
        effective_base.as_deref(),
        secret,
        chosen_model.as_deref(),
        None,
        None,
        subagent_model,
        tiers,
        &|_| (None, None),
        &extras,
    )?;
    let extra_env = chosen_model
        .as_deref()
        .map(|m| claude::claude_extra_env(m, &extras))
        .unwrap_or_default();
    Ok(DirectWritePlan {
        files: vec![ExpectedWrite { path, expected_before: orig_bytes, next: next_text.into_bytes() }],
        snapshot: reusable.or(computed_snap),
        applied: Applied {
            base: effective_base.clone().unwrap_or_default(),
            token: None,
            wiring_mode: Some(WiringMode::Direct),
            connection_id: Some(src.id.clone()),
            connection_name: Some(src.name.clone()),
            direct_kind: Some("api".into()),
            token_hash: Some(token_fingerprint(secret)),
            model: chosen_model,
            subagent_model: subagent_model.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
            tiers: tiers.cloned(),
            extra_env,
            effort_level,
            direct_upstream_protocol: Some("anthropic".into()),
            direct_caller_protocol: None,
            direct_base_url: effective_base,
            ..Default::default()
        },
    })
}

fn plan_claude_auth_direct(
    conn: &Connection,
    src: &ConnectionSource,
    secret: &str,
    check_runtime_env: bool,
) -> Result<DirectWritePlan, String> {
    if check_runtime_env
        && crate::cli_apply::CLAUDE_AUTH_OVERRIDES
            .iter()
            .any(|k| std::env::var(k).ok().is_some_and(|v| !v.trim().is_empty()))
    {
        return Err("当前进程存在 Claude 授权或服务环境覆盖，请清除覆盖并重启应用后直连订阅".into());
    }
    let snap_bundle = crate::auth_snapshot::load(conn, &src.id, secret)?
        .ok_or("Claude 完整授权缺失或身份不一致，请重新同步后再直连")?;
    let saved_list = crate::auth_snapshot::claude_saved(conn)?;
    let prepared = crate::claude_auth::prepare_with_saved(saved_list)?;
    let changes = crate::cli_apply::plan_claude_auth(secret, &snap_bundle, &prepared.files)?;
    let auth_identity = snap_bundle
        .pointer("/oauthAccount/accountUuid")
        .and_then(Value::as_str)
        .map(str::to_string);
    let files = changes
        .into_iter()
        .map(|(path, expected_before, next)| ExpectedWrite { path, expected_before, next })
        .collect();
    Ok(DirectWritePlan {
        files,
        snapshot: None,
        applied: Applied {
            base: String::new(),
            token: None,
            wiring_mode: Some(WiringMode::Direct),
            connection_id: Some(src.id.clone()),
            connection_name: Some(src.name.clone()),
            direct_kind: Some("auth".into()),
            auth_identity,
            ..Default::default()
        },
    })
}

fn plan_codex_api_direct(
    src: &ConnectionSource,
    secret: &str,
    upstream_protocol: &str,
    resolved_base: Option<&str>,
    chosen_model: Option<String>,
    reusable: Option<Value>,
    prior_applied: Option<&Applied>,
    check_runtime_env: bool,
) -> Result<DirectWritePlan, String> {
    let effective_base = crate::connections::normalized_base(
        &src.platform,
        &src.kind,
        resolved_base.map(str::to_string),
    );
    if check_runtime_env {
        crate::cli_apply::validate_codex_environment(effective_base.as_deref(), |k| std::env::var(k).ok())?;
    }
    let toml_path = config_path("codex").ok_or("未找到 Codex 配置目录")?;
    let auth_path = codex_auth_path_for(&toml_path)?;
    let orig_toml_bytes = read_optional_bytes(&toml_path)?;
    let orig_auth_bytes = read_optional_bytes(&auth_path)?;
    let orig_toml = orig_toml_bytes
        .as_deref()
        .map(|b| std::str::from_utf8(b).map(str::to_string).map_err(|_| "config.toml 不是有效 UTF-8"))
        .transpose()?
        .unwrap_or_default();
    let orig_auth_str = orig_auth_bytes
        .as_deref()
        .map(|b| std::str::from_utf8(b).map(str::to_string).map_err(|_| "auth.json 不是有效 UTF-8"))
        .transpose()?;
    let mut auth_val: Value = match orig_auth_bytes.as_deref() {
        Some(b) if !b.is_empty() => serde_json::from_slice(b).map_err(|_| "auth.json 不是有效 JSON")?,
        _ => serde_json::json!({}),
    };
    let auth_obj = auth_val.as_object_mut().ok_or("auth.json 顶层不是对象")?;
    auth_obj.remove("tokens");
    auth_obj.remove("last_refresh");
    auth_obj.remove("auth_mode");
    auth_obj.insert("OPENAI_API_KEY".into(), Value::String(secret.to_string()));
    let next_auth_bytes = serde_json::to_vec_pretty(&auth_val).map_err(|e| e.to_string())?;
    let next_toml = codex::codex_direct_api_wire(&orig_toml, effective_base.as_deref(), chosen_model.as_deref())?;
    let computed_snap = codex::codex_direct_snapshot(
        &orig_toml,
        orig_auth_str.as_deref(),
        prior_applied.and_then(|a| a.provider.as_deref()),
        prior_applied.and_then(|a| a.model.as_deref()),
    );
    let target_provider = if effective_base.as_deref().is_some_and(|b| !b.trim().is_empty()) {
        "jolu"
    } else {
        "openai"
    };
    Ok(DirectWritePlan {
        files: vec![
            ExpectedWrite { path: auth_path, expected_before: orig_auth_bytes, next: next_auth_bytes },
            ExpectedWrite { path: toml_path, expected_before: orig_toml_bytes, next: next_toml.into_bytes() },
        ],
        snapshot: reusable.or(computed_snap),
        applied: Applied {
            base: effective_base.clone().unwrap_or_default(),
            token: None,
            wiring_mode: Some(WiringMode::Direct),
            connection_id: Some(src.id.clone()),
            connection_name: Some(src.name.clone()),
            direct_kind: Some("api".into()),
            token_hash: Some(token_fingerprint(secret)),
            provider: Some(target_provider.to_string()),
            model: chosen_model,
            direct_upstream_protocol: Some(upstream_protocol.to_string()),
            direct_caller_protocol: None,
            direct_base_url: effective_base,
            ..Default::default()
        },
    })
}

fn plan_codex_auth_direct(
    conn: &Connection,
    src: &ConnectionSource,
    secret: &str,
    check_runtime_env: bool,
) -> Result<DirectWritePlan, String> {
    if check_runtime_env {
        crate::cli_apply::validate_codex_environment(None, |k| std::env::var(k).ok())?;
    }
    let toml_path = config_path("codex").ok_or("未找到 Codex 配置目录")?;
    let auth_path = codex_auth_path_for(&toml_path)?;
    let snap_bundle = crate::auth_snapshot::load(conn, &src.id, secret)?;
    let changes = crate::cli_apply::plan_codex_auth(&auth_path, &toml_path, secret, snap_bundle.as_ref())?;
    let auth_identity = changes
        .first()
        .and_then(|(_, _, next)| serde_json::from_slice::<Value>(next).ok())
        .and_then(|v| v.pointer("/tokens/account_id").and_then(Value::as_str).map(str::to_string));
    let files = changes
        .into_iter()
        .map(|(path, expected_before, next)| ExpectedWrite { path, expected_before, next })
        .collect();
    Ok(DirectWritePlan {
        files,
        snapshot: None,
        applied: Applied {
            base: String::new(),
            token: None,
            wiring_mode: Some(WiringMode::Direct),
            connection_id: Some(src.id.clone()),
            connection_name: Some(src.name.clone()),
            direct_kind: Some("auth".into()),
            provider: Some("openai".into()),
            auth_identity,
            ..Default::default()
        },
    })
}

fn plan_gemini_direct(
    src: &ConnectionSource,
    secret: &str,
    resolved_base: Option<&str>,
    chosen_model: Option<String>,
    reusable: Option<Value>,
    prior_applied: Option<&Applied>,
) -> Result<DirectWritePlan, String> {
    let env_path = config_path("gemini").ok_or("未找到 Gemini 配置目录")?;
    let settings_path = gemini_settings_path_for(&env_path)?;
    let orig_env_bytes = read_optional_bytes(&env_path)?;
    let orig_settings_bytes = read_optional_bytes(&settings_path)?;
    let orig_env = orig_env_bytes.as_deref().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
    let orig_settings = orig_settings_bytes.as_deref().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
    let effective_base = gemini_opencode::normalize_gemini_direct_base(resolved_base);
    let plan = gemini_opencode::gemini_plan_direct(
        &orig_env,
        &orig_settings,
        resolved_base,
        secret,
        chosen_model.as_deref(),
        prior_applied.map(|a| a.base.as_str()),
        prior_applied.and_then(|a| a.token_hash.as_deref()),
        prior_applied.and_then(|a| a.model.as_deref()),
    )?;
    Ok(DirectWritePlan {
        files: vec![
            ExpectedWrite { path: settings_path, expected_before: orig_settings_bytes, next: plan.settings.into_bytes() },
            ExpectedWrite { path: env_path, expected_before: orig_env_bytes, next: plan.env.into_bytes() },
        ],
        snapshot: reusable.or(Some(plan.snapshot)),
        applied: Applied {
            base: effective_base.clone().unwrap_or_default(),
            token: None,
            wiring_mode: Some(WiringMode::Direct),
            connection_id: Some(src.id.clone()),
            connection_name: Some(src.name.clone()),
            direct_kind: Some("api".into()),
            token_hash: Some(token_fingerprint(secret)),
            model: chosen_model,
            direct_upstream_protocol: Some("gemini".into()),
            direct_caller_protocol: None,
            direct_base_url: effective_base,
            ..Default::default()
        },
    })
}

fn plan_opencode_direct(
    src: &ConnectionSource,
    secret: &str,
    protocol: &str,
    resolved_base: Option<&str>,
    chosen_model: Option<String>,
    reusable: Option<Value>,
    prior_applied: Option<&Applied>,
) -> Result<DirectWritePlan, String> {
    let path = config_path("opencode").ok_or("未找到 OpenCode 配置目录")?;
    let orig_bytes = read_optional_bytes(&path)?;
    let orig_text = orig_bytes.as_deref().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
    let normalized_base = gemini_opencode::normalize_opencode_direct_base(protocol, resolved_base);
    let (next_text, computed_snap, written_model) = gemini_opencode::opencode_wire_direct(
        &orig_text,
        protocol,
        resolved_base,
        secret,
        &src.name,
        &src.models,
        chosen_model.as_deref(),
        prior_applied.and_then(|a| a.model.as_deref()),
    )?;
    Ok(DirectWritePlan {
        files: vec![ExpectedWrite { path, expected_before: orig_bytes, next: next_text.into_bytes() }],
        snapshot: reusable.or(computed_snap),
        applied: Applied {
            base: normalized_base.clone(),
            token: None,
            wiring_mode: Some(WiringMode::Direct),
            connection_id: Some(src.id.clone()),
            connection_name: Some(src.name.clone()),
            direct_kind: Some("api".into()),
            token_hash: Some(token_fingerprint(secret)),
            provider: Some(if protocol == "anthropic" { "@ai-sdk/anthropic".into() } else { "@ai-sdk/openai-compatible".into() }),
            model: written_model,
            direct_upstream_protocol: Some(protocol.to_string()),
            direct_caller_protocol: None,
            direct_base_url: Some(normalized_base),
            ..Default::default()
        },
    })
}

/// 生成直连或 `DirectBridge` 写入计划（原接口保持兼容，默认按 `12731` 端口生成）。
#[allow(clippy::too_many_arguments, dead_code)]
pub(crate) fn plan_wire_direct(
    conn: &Connection,
    agent: &str,
    connection_id: &str,
    model_override: Option<&str>,
    subagent_model: Option<&str>,
    tiers: Option<&TierModels>,
    effort_level: Option<String>,
    prior_snapshot: Option<&str>,
    prior_record: Option<&WiringRecord>,
    model_meta: &dyn Fn(&str) -> Option<(Option<i64>, Option<i64>)>,
    check_runtime_env: bool,
) -> Result<DirectWritePlan, String> {
    plan_wire_direct_with_bridge(
        conn,
        agent,
        connection_id,
        model_override,
        subagent_model,
        tiers,
        effort_level,
        prior_snapshot,
        prior_record,
        model_meta,
        check_runtime_env,
        12731,
        None,
    )
}

/// 生成直连 / `DirectBridge` 写入或预览计划（显式传入回环端口与可复用的本地桥接令牌）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_wire_direct_with_bridge(
    conn: &Connection,
    agent: &str,
    connection_id: &str,
    model_override: Option<&str>,
    subagent_model: Option<&str>,
    tiers: Option<&TierModels>,
    effort_level: Option<String>,
    prior_snapshot: Option<&str>,
    prior_record: Option<&WiringRecord>,
    model_meta: &dyn Fn(&str) -> Option<(Option<i64>, Option<i64>)>,
    check_runtime_env: bool,
    bridge_port: u16,
    bridge_token: Option<&str>,
) -> Result<DirectWritePlan, String> {
    plan_wire_direct_with_context(
        conn,
        agent,
        connection_id,
        model_override,
        subagent_model,
        tiers,
        "",
        effort_level,
        prior_snapshot,
        prior_record,
        model_meta,
        check_runtime_env,
        bridge_port,
        bridge_token,
    )
}

/// 生成直连 / `DirectBridge` 写入或预览计划（包含长对话压缩窗口设置 `long_context`）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_wire_direct_with_context(
    conn: &Connection,
    agent: &str,
    connection_id: &str,
    model_override: Option<&str>,
    subagent_model: Option<&str>,
    tiers: Option<&TierModels>,
    long_context: &str,
    effort_level: Option<String>,
    prior_snapshot: Option<&str>,
    prior_record: Option<&WiringRecord>,
    model_meta: &dyn Fn(&str) -> Option<(Option<i64>, Option<i64>)>,
    check_runtime_env: bool,
    bridge_port: u16,
    bridge_token: Option<&str>,
) -> Result<DirectWritePlan, String> {
    let direct_spec = spec(agent)
        .and_then(|s| s.direct)
        .ok_or_else(|| format!("{agent} 不支持直连单一供应商，请使用模型路由转发"))?;
    let src = load_source_by_id(conn, connection_id)?;
    let matched = super::direct_bridge::resolve_candidate_match(direct_spec.flavor, &src)
        .ok_or_else(|| format!("连接「{}」不适用于当前工具直连", src.name))?;
    if !matched.compatible {
        return Err(matched.reason.unwrap_or_else(|| "当前连接不可用于直连".into()));
    }
    let secret = src
        .secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("连接缺少可用凭证")?
        .to_string();
    let prior_applied = prior_record.and_then(|r| r.applied());
    let reusable = decode_prior_snapshot(prior_snapshot)?;
    let chosen_model = model_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| src.model.as_deref().map(str::trim).filter(|s| !s.is_empty()))
        .map(str::to_string);

    if matched.transport == "bridge" {
        let upstream_proto = matched.upstream_protocol.as_deref().unwrap_or("openai");
        let caller_proto = matched
            .caller_protocol
            .as_deref()
            .unwrap_or_else(|| super::direct_bridge::caller_protocol(direct_spec.flavor));
        let token = bridge_token
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| super::direct_bridge::generate_bridge_token(agent));
        return super::direct_bridge::plan_wire_bridge_with_context(
            direct_spec.flavor,
            agent,
            &src,
            upstream_proto,
            caller_proto,
            matched.resolved_base_url,
            bridge_port,
            &token,
            chosen_model,
            subagent_model,
            tiers,
            long_context,
            effort_level,
            reusable,
            prior_applied.as_ref(),
            model_meta,
            check_runtime_env,
        );
    }

    let upstream_proto = matched
        .upstream_protocol
        .as_deref()
        .unwrap_or_else(|| crate::connections::auth_protocol(&src.platform, src.protocol.as_deref()));
    let resolved_base = matched.resolved_base_url.as_deref();

    match (direct_spec.flavor, src.kind.as_str()) {
        (DirectFlavor::ClaudeCode, "api") => plan_claude_api_direct(
            &src, &secret, resolved_base, chosen_model, subagent_model, tiers, long_context, effort_level, reusable, prior_applied.as_ref(), model_meta,
        ),
        (DirectFlavor::ClaudeCode, "auth") => plan_claude_auth_direct(conn, &src, &secret, check_runtime_env),
        (DirectFlavor::Codex, "api") => plan_codex_api_direct(
            &src, &secret, upstream_proto, resolved_base, chosen_model, reusable, prior_applied.as_ref(), check_runtime_env,
        ),
        (DirectFlavor::Codex, "auth") => plan_codex_auth_direct(conn, &src, &secret, check_runtime_env),
        (DirectFlavor::Gemini, "api") => plan_gemini_direct(&src, &secret, resolved_base, chosen_model, reusable, prior_applied.as_ref()),
        (DirectFlavor::OpenCode, "api") => plan_opencode_direct(&src, &secret, upstream_proto, resolved_base, chosen_model, reusable, prior_applied.as_ref()),
        (DirectFlavor::OpenClaw, "api") => super::direct_extra::plan_openclaw_direct(&src, &secret, upstream_proto, resolved_base, chosen_model.as_deref(), reusable, model_meta, None),
        (DirectFlavor::Kimi, "api") => super::direct_extra::plan_kimi_direct(&src, &secret, upstream_proto, resolved_base, chosen_model.as_deref(), reusable, model_meta, None),
        (DirectFlavor::Pi, "api") => super::direct_extra::plan_pi_direct(&src, &secret, upstream_proto, resolved_base, chosen_model.as_deref(), reusable, model_meta, None),
        (DirectFlavor::Dsh, "api") => super::direct_extra::plan_dsh_direct(&src, &secret, upstream_proto, resolved_base, chosen_model.as_deref(), reusable, prior_applied.as_ref(), model_meta, None),
        (DirectFlavor::Qwen, "api") => super::direct_extra::plan_qwen_direct(&src, &secret, upstream_proto, resolved_base, chosen_model.as_deref(), reusable, prior_applied.as_ref(), model_meta, None),
        (DirectFlavor::AntigravityDesktop, "api") => super::antigravity_desktop::plan_direct(&src, &secret, upstream_proto, resolved_base, chosen_model.as_deref(), reusable, model_meta, None),
        _ => Err(format!("暂不支持该连接类型（{} / {}）直连 {}", src.platform, src.kind, agent)),
    }
}

pub(super) fn check_claude_direct(text: &str, applied: &Applied, kind: &str) -> bool {
    if kind == "auth" {
        if claude::claude_current_token(text).is_some_and(|v| !v.trim().is_empty())
            || claude::claude_current_base(text).is_some_and(|v| !v.trim().is_empty())
            || claude::claude_env(text, "ANTHROPIC_API_KEY").is_some_and(|v| !v.trim().is_empty())
        {
            return false;
        }
        let Some(settings_path) = config_path("claude-code") else { return false };
        let Some((creds_path, profile_path)) = claude_home_files_for(&settings_path) else { return false };
        let Ok(creds_val) = crate::steady::read_to_string(&creds_path).and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))) else {
            return false;
        };
        if !creds_val.pointer("/claudeAiOauth/accessToken").and_then(Value::as_str).is_some_and(|t| !t.trim().is_empty()) {
            return false;
        }
        if let Some(expected_uuid) = applied.auth_identity.as_deref() {
            let Ok(profile_val) = crate::steady::read_to_string(&profile_path).and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))) else {
                return false;
            };
            return profile_val.pointer("/oauthAccount/accountUuid").and_then(Value::as_str) == Some(expected_uuid);
        }
        return true;
    }
    let Some(expected_hash) = applied.token_hash.as_deref() else { return false };
    if !claude::claude_current_token(text).is_some_and(|t| token_fingerprint(t.trim()) == expected_hash) {
        return false;
    }
    if claude::claude_env(text, "ANTHROPIC_API_KEY").is_some_and(|v| !v.trim().is_empty()) {
        return false;
    }
    let expected_base = applied.base.trim().trim_end_matches('/');
    let current_base = claude::claude_current_base(text);
    if expected_base.is_empty() {
        current_base.as_deref().map(str::trim).is_none_or(str::is_empty)
    } else {
        current_base.as_deref().is_some_and(|b| b.trim().trim_end_matches('/') == expected_base)
    }
}

pub(super) fn check_codex_direct(text: &str, applied: &Applied, kind: &str) -> bool {
    let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else { return false };
    if doc.get("openai_base_url").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty()) {
        return false;
    }
    let Some(toml_path) = config_path("codex") else { return false };
    let Ok(auth_path) = codex_auth_path_for(&toml_path) else { return false };
    let Ok(auth_text) = crate::steady::read_to_string(&auth_path) else { return false };
    let Ok(auth_val) = serde_json::from_str::<Value>(&auth_text) else { return false };

    if kind == "auth" {
        if doc.get("model_provider").and_then(|v| v.as_str()).is_some_and(|p| p != "openai") {
            return false;
        }
        if !auth_val.pointer("/tokens/access_token").and_then(Value::as_str).is_some_and(|t| !t.trim().is_empty()) {
            return false;
        }
        return applied
            .auth_identity
            .as_deref()
            .is_none_or(|id| auth_val.pointer("/tokens/account_id").and_then(Value::as_str) == Some(id));
    }

    let Some(expected_hash) = applied.token_hash.as_deref() else { return false };
    let expected_provider = applied.provider.as_deref().unwrap_or("openai");
    if doc.get("model_provider").and_then(|v| v.as_str()) != Some(expected_provider) {
        return false;
    }
    if let Some(profile_name) = doc.get("profile").and_then(|v| v.as_str()) {
        let pmp = doc.get("profiles").and_then(|p| p.get(profile_name)).and_then(|p| p.get("model_provider")).and_then(|v| v.as_str());
        if pmp != Some(expected_provider) {
            return false;
        }
    }
    if expected_provider == "jolu"
        && codex::codex_provider_base(text, "jolu").as_deref().map(|s| s.trim().trim_end_matches('/'))
            != Some(applied.base.trim().trim_end_matches('/'))
    {
        return false;
    }
    auth_val.get("tokens").is_none()
        && auth_val.get("OPENAI_API_KEY").and_then(Value::as_str).is_some_and(|k| token_fingerprint(k.trim()) == expected_hash)
}

pub(super) fn check_gemini_direct(text: &str, applied: &Applied) -> bool {
    let Some(expected_hash) = applied.token_hash.as_deref() else { return false };
    if !gemini_opencode::gemini_current_token(text).is_some_and(|k| token_fingerprint(k.trim()) == expected_hash) {
        return false;
    }
    let expected_base = applied.base.trim().trim_end_matches('/');
    let current_base = gemini_opencode::gemini_current_base(text);
    let base_ok = if expected_base.is_empty() {
        current_base.as_deref().map(str::trim).is_none_or(str::is_empty)
    } else {
        current_base.as_deref().is_some_and(|b| b.trim().trim_end_matches('/') == expected_base)
    };
    if !base_ok {
        return false;
    }
    let Some(env_path) = config_path("gemini") else { return false };
    let Ok(settings_path) = gemini_settings_path_for(&env_path) else { return false };
    let settings_text = crate::steady::read_to_string(&settings_path).unwrap_or_default();
    gemini_opencode::gemini_selected_type(&settings_text).as_deref() == Some("gemini-api-key")
}

pub(super) fn check_opencode_direct(text: &str, applied: &Applied) -> bool {
    let Some(expected_hash) = applied.token_hash.as_deref() else { return false };
    let Ok(root) = serde_json::from_str::<Value>(text) else { return false };
    let Some(jolu) = root.pointer("/provider/jolu") else { return false };
    let token_ok = jolu.pointer("/options/apiKey").and_then(Value::as_str).is_some_and(|t| token_fingerprint(t.trim()) == expected_hash);
    let base_ok = jolu
        .pointer("/options/baseURL")
        .and_then(Value::as_str)
        .is_some_and(|b| b.trim().trim_end_matches('/') == applied.base.trim().trim_end_matches('/'));
    let npm_ok = applied.provider.as_deref().is_none_or(|p| jolu.get("npm").and_then(Value::as_str) == Some(p));
    token_ok && base_ok && npm_ok
}

/// 核对当前磁盘配置文件是否与 `agent_wiring` 的 Direct / DirectBridge 记录一致。
pub(crate) fn is_wired_direct(agent: &str, text: &str, record: &WiringRecord) -> bool {
    if record.is_direct_bridge() {
        return super::direct_bridge::is_wired_bridge(agent, text, record);
    }
    let Some(applied) = record.applied() else {
        return false;
    };
    let kind = applied.direct_kind.as_deref().unwrap_or("api");
    match agent {
        "claude-code" => check_claude_direct(text, &applied, kind),
        "codex" => check_codex_direct(text, &applied, kind),
        "gemini" if kind == "api" => check_gemini_direct(text, &applied),
        "opencode" if kind == "api" => check_opencode_direct(text, &applied),
        "openclaw" if kind == "api" => super::direct_extra::check_openclaw_direct(text, &applied),
        "kimi" if kind == "api" => super::direct_extra::check_kimi_direct(text, &applied),
        "pi" if kind == "api" => super::direct_extra::check_pi_direct(text, &applied),
        "dsh" if kind == "api" => super::direct_extra::check_dsh_direct(text, &applied),
        "qwen" if kind == "api" => super::direct_extra::check_qwen_direct(text, &applied),
        "antigravity-desktop" if kind == "api" => super::antigravity_desktop::check_direct(text, &applied),
        _ => false,
    }
}

fn unwire_codex_direct(path: &Path, original: &str, saved: Option<&Value>, applied: Option<&Applied>) -> Result<Vec<UnwireFileAction>, String> {
    let mut actions = Vec::new();
    let auth_path = codex_auth_path_for(path)?;
    if let Ok(auth_text) = crate::steady::read_to_string(&auth_path) {
        if let Ok(auth_val) = serde_json::from_str::<Value>(&auth_text) {
            let expected_hash = applied.and_then(|a| a.token_hash.as_deref());
            let cur_key = auth_val.get("OPENAI_API_KEY").and_then(Value::as_str);
            let auth_ours = auth_val.get("tokens").is_none()
                && expected_hash.is_some_and(|h| cur_key.is_some_and(|k| token_fingerprint(k.trim()) == h));
            if auth_ours {
                let existed = saved.and_then(|s| s.get("auth_existed")).and_then(Value::as_bool);
                let next_auth = if existed == Some(false) {
                    None
                } else {
                    saved.and_then(|s| s.get("auth_json")).and_then(Value::as_str).map(|s| s.as_bytes().to_vec())
                };
                if next_auth.is_some() || existed == Some(false) {
                    actions.push(UnwireFileAction { path: auth_path, next: next_auth });
                }
            }
        }
    }
    let next_toml = codex::codex_direct_api_restore(
        original,
        saved,
        applied.and_then(|a| a.provider.as_deref()),
        applied.and_then(|a| a.model.as_deref()),
    )?;
    actions.push(UnwireFileAction { path: path.to_path_buf(), next: Some(next_toml.into_bytes()) });
    Ok(actions)
}

/// 计算直连断开的文件还原计划（`Direct Auth` 返回空文件列表，仅解除托管不破坏登录状态）。
pub(crate) fn plan_unwire_direct_actions(
    agent: &str,
    path: &Path,
    original: &str,
    saved: Option<Value>,
    record: &WiringRecord,
) -> Result<Option<Vec<UnwireFileAction>>, String> {
    let applied = record.applied();
    if applied.as_ref().and_then(|a| a.direct_kind.as_deref()).unwrap_or("api") == "auth" {
        return Ok(Some(Vec::new()));
    }
    match agent {
        "claude-code" => {
            let next = claude::claude_restore_direct(
                original,
                saved.as_ref(),
                applied.as_ref().and_then(|a| a.model.as_deref()),
                applied.as_ref().and_then(|a| a.label.as_deref()),
                &applied.as_ref().map(Applied::written_values).unwrap_or_default(),
                applied.as_ref().and_then(|a| a.effort_level.as_deref()),
                applied.as_ref().map(|a| &a.extra_env),
                applied.as_ref().map(|a| a.base.as_str()),
                applied.as_ref().and_then(|a| a.token_hash.as_deref()),
            )?;
            Ok(Some(vec![UnwireFileAction { path: path.to_path_buf(), next: Some(next.into_bytes()) }]))
        }
        "codex" => Ok(Some(unwire_codex_direct(path, original, saved.as_ref(), applied.as_ref())?)),
        "gemini" => {
            let settings_path = gemini_settings_path_for(path)?;
            let settings_text = crate::steady::read_to_string(&settings_path).unwrap_or_default();
            let (next_env, next_settings) = gemini_opencode::gemini_restore_direct(
                original,
                &settings_text,
                saved.as_ref(),
                applied.as_ref().map(|a| a.base.as_str()),
                applied.as_ref().and_then(|a| a.token_hash.as_deref()),
                applied.as_ref().and_then(|a| a.model.as_deref()),
            );
            Ok(Some(vec![
                UnwireFileAction { path: settings_path, next: Some(next_settings.into_bytes()) },
                UnwireFileAction { path: path.to_path_buf(), next: Some(next_env.into_bytes()) },
            ]))
        }
        "opencode" => {
            let next = gemini_opencode::opencode_restore_direct(
                original,
                saved.as_ref(),
                applied.as_ref().and_then(|a| a.model.as_deref()),
            )?;
            Ok(Some(vec![UnwireFileAction { path: path.to_path_buf(), next: Some(next.into_bytes()) }]))
        }
        "openclaw" | "kimi" | "pi" | "dsh" | "qwen" => {
            super::direct_extra::plan_unwire_extra_direct(agent, path, original, saved, record)
        }
        "antigravity-desktop" => super::antigravity_desktop::plan_unwire_direct(path, original, saved, record),
        _ => Ok(None),
    }
}

/// 兼容 `mod.rs::plan_unwire` 与 `preview_wired` 的还原列表适配（文件删除在预览中按空字节 diff 呈现）。
pub(crate) fn plan_unwire_direct(
    agent: &str,
    path: &Path,
    original: &str,
    saved: Option<Value>,
    record: &WiringRecord,
) -> Result<Option<Vec<(PathBuf, Vec<u8>)>>, String> {
    Ok(
        plan_unwire_direct_actions(agent, path, original, saved, record)?.map(|actions| {
            actions
                .into_iter()
                .map(|a| (a.path, a.next.unwrap_or_default()))
                .collect()
        }),
    )
}
