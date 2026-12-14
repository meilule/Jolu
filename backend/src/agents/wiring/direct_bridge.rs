//! `DirectBridge`（单连接路由）的协议真值表、候选排序、9 家 CLI 桥接写盘计划与归属核对。
//!
//! 兼容性判定统一调用 [`crate::gateway::direct_bridge::supports_bridge_str`]，
//! 确保候选列表展示与运行时 HTTP 协议转换矩阵永不分叉。

use std::collections::HashMap;

use rusqlite::Connection;
use serde_json::Value;

use super::direct::{
    build_direct_claude_extras, codex_auth_path_for, gemini_settings_path_for, read_optional_bytes,
    ConnectionSource, DirectCandidate, DirectWritePlan,
};
use super::direct_extra::{
    check_dsh_direct, check_kimi_direct, check_openclaw_direct, check_pi_direct, check_qwen_direct,
    plan_dsh_direct, plan_kimi_direct, plan_openclaw_direct, plan_pi_direct, plan_qwen_direct,
    BridgeTargetMeta,
};
use super::files::{config_path, dotenv_get, ExpectedWrite};
use super::specs::{spec, DirectFlavor};
use super::store::{self, token_fingerprint, Applied, TierModels, WiringMode, WiringRecord};
use super::{antigravity_desktop, claude, codex, dsh, gemini_opencode, kimi, openclaw, pi, qwen};

/// 6 款内置客户端专属订阅平台（永不进入直连 / 单连接路由候选）。
const EXCLUDED_PLATFORMS: &[&str] = &[
    "trae",
    "workbuddy",
    "qoder",
    "qoder-cn",
    "antigravity",
    "croli",
];

/// 某直连 CLI 原生支持的协议列表（按默认优选顺序排列）。
pub(crate) fn native_protocols(flavor: DirectFlavor) -> &'static [&'static str] {
    match flavor {
        DirectFlavor::ClaudeCode => &["anthropic"],
        DirectFlavor::Codex => &["openai_responses"],
        DirectFlavor::Gemini => &["gemini"],
        DirectFlavor::OpenCode | DirectFlavor::Kimi | DirectFlavor::Dsh => &["openai", "anthropic"],
        DirectFlavor::OpenClaw | DirectFlavor::Pi => &["openai", "anthropic", "gemini"],
        DirectFlavor::Qwen => &["openai"],
        DirectFlavor::AntigravityDesktop => &["openai", "gemini"],
    }
}

/// 某直连 CLI 对外发请求时固定使用的调用方协议。
pub(crate) fn caller_protocol(flavor: DirectFlavor) -> &'static str {
    match flavor {
        DirectFlavor::ClaudeCode => "anthropic",
        DirectFlavor::Codex => "openai_responses",
        DirectFlavor::Gemini => "gemini",
        DirectFlavor::OpenCode
        | DirectFlavor::OpenClaw
        | DirectFlavor::Kimi
        | DirectFlavor::Pi
        | DirectFlavor::Dsh
        | DirectFlavor::Qwen
        | DirectFlavor::AntigravityDesktop => "openai",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CandidateMatch {
    /// `"native"` | `"bridge"` | `"none"`
    pub transport: &'static str,
    pub compatible: bool,
    pub reason: Option<String>,
    /// 命中的上游协议（`native` 与 `bridge` 均填写，`auth` 或不支持时为 `None`）
    pub upstream_protocol: Option<String>,
    /// `bridge` 模式下工具侧调用方协议
    pub caller_protocol: Option<String>,
    /// 已解析的上游端点覆盖（优先 `protocol_urls[proto]`，其次 `base_url`）
    pub resolved_base_url: Option<String>,
}

/// 推导连接的有效支持协议列表（显式多选优先；旧数据按平台补齐隐含原生协议）。
pub(crate) fn effective_supported_protocols(src: &ConnectionSource) -> Vec<String> {
    let mut list = src.supported_protocols.clone();
    if !src.has_explicit_supported_protocols && src.kind == "api" {
        if src.platform == "gemini" && !list.iter().any(|p| p == "gemini") {
            list.push("gemini".to_string());
        }
        if src.platform == "codex"
            && src.base_url.is_none()
            && !list.iter().any(|p| p == "openai_responses")
        {
            list.push("openai_responses".to_string());
        }
    }
    if list.is_empty() {
        list.push(crate::connections::auth_protocol(&src.platform, src.protocol.as_deref()).to_string());
    }
    list
}

fn push_unique_proto(order: &mut Vec<String>, proto: &str) {
    if !proto.is_empty() && !order.iter().any(|p| p == proto) {
        order.push(proto.to_string());
    }
}

/// 解析候选连接对目标 CLI 的适配结论（`None` 表示属于排除平台或非本工具的 `auth` 订阅）。
pub(crate) fn resolve_candidate_match(
    flavor: DirectFlavor,
    src: &ConnectionSource,
) -> Option<CandidateMatch> {
    if EXCLUDED_PLATFORMS.contains(&src.platform.as_str()) {
        return None;
    }

    if src.kind == "auth" {
        let own_auth = matches!(
            (flavor, src.platform.as_str()),
            (DirectFlavor::ClaudeCode, "claude") | (DirectFlavor::Codex, "codex")
        );
        if !own_auth {
            return None;
        }
        let (compatible, reason) = health_check(src);
        return Some(CandidateMatch {
            transport: "native",
            compatible,
            reason,
            upstream_protocol: None,
            caller_protocol: None,
            resolved_base_url: None,
        });
    }

    if src.kind != "api" {
        return None;
    }

    let supported = effective_supported_protocols(src);
    let native_list = native_protocols(flavor);
    let primary = crate::connections::auth_protocol(&src.platform, src.protocol.as_deref());

    // 1. 优先匹配原生直连（主协议在原生集合内优先，否则按 CLI 原生优选顺序；并优先有显式覆盖 URL 的协议）
    let mut native_candidates: Vec<String> = Vec::new();
    if native_list.contains(&primary) && supported.iter().any(|p| p == primary) {
        push_unique_proto(&mut native_candidates, primary);
    }
    for &p in native_list {
        if supported.iter().any(|s| s == p) {
            push_unique_proto(&mut native_candidates, p);
        }
    }
    if !native_candidates.is_empty() {
        let chosen = native_candidates
            .iter()
            .find(|p| src.protocol_urls.contains_key(p.as_str()))
            .unwrap_or(&native_candidates[0])
            .clone();
        let resolved_base_url = crate::connections::resolve_protocol_url(
            &chosen,
            src.base_url.as_deref(),
            &src.protocol_urls,
        );
        let (compatible, reason) = health_check(src);
        return Some(CandidateMatch {
            transport: "native",
            compatible,
            reason,
            upstream_protocol: Some(chosen),
            caller_protocol: None,
            resolved_base_url,
        });
    }

    // 2. 匹配 DirectBridge 单连接协议转换（统一查 M2 转换矩阵真值表）
    let caller = caller_protocol(flavor);
    let mut probe_order: Vec<String> = Vec::new();
    if supported.iter().any(|p| p == primary) {
        push_unique_proto(&mut probe_order, primary);
    }
    for p in &supported {
        push_unique_proto(&mut probe_order, p);
    }

    let mut bridge_upstream: Option<String> = None;
    let mut first_refusal: Option<String> = None;
    for upstream in &probe_order {
        match crate::gateway::direct_bridge::supports_bridge_str(caller, upstream) {
            Ok(_) => {
                bridge_upstream = Some(upstream.clone());
                break;
            }
            Err(msg) => {
                if first_refusal.is_none() {
                    first_refusal = Some(msg);
                }
            }
        }
    }

    if let Some(upstream) = bridge_upstream {
        let resolved_base_url = crate::connections::resolve_protocol_url(
            &upstream,
            src.base_url.as_deref(),
            &src.protocol_urls,
        );
        let (compatible, reason) = health_check(src);
        return Some(CandidateMatch {
            transport: "bridge",
            compatible,
            reason,
            upstream_protocol: Some(upstream),
            caller_protocol: Some(caller.to_string()),
            resolved_base_url,
        });
    }

    // 3. 暂不支持的协议组合：仍然保留在列表底部并附中文拒绝原因
    let refusal = first_refusal.unwrap_or_else(|| "暂不支持当前协议转换".to_string());
    Some(CandidateMatch {
        transport: "none",
        compatible: false,
        reason: Some(refusal.clone()),
        upstream_protocol: None,
        caller_protocol: Some(caller.to_string()),
        resolved_base_url: None,
    })
}

fn health_check(src: &ConnectionSource) -> (bool, Option<String>) {
    if src.status == "paused" {
        return (false, Some("连接已暂停，请先恢复连接".into()));
    }
    let has_secret = src.secret.as_deref().is_some_and(|s| !s.trim().is_empty());
    if !has_secret {
        return (false, Some("连接缺少可用凭证".into()));
    }
    (true, None)
}

/// 生成供前端展示的直连 / 单连接路由候选列表（已激活置顶 -> native -> bridge -> 不可用置底）。
pub(crate) fn build_direct_candidates(
    conn: &Connection,
    agent: &str,
    sources: &[ConnectionSource],
) -> Vec<DirectCandidate> {
    let Some(direct_spec) = spec(agent).and_then(|s| s.direct) else {
        return Vec::new();
    };
    let active_conn_id = store::load(conn, agent)
        .filter(|r| r.state != "idle" && r.is_direct())
        .and_then(|r| r.applied())
        .and_then(|a| a.connection_id);

    let mut out = Vec::new();
    for src in sources {
        let Some(m) = resolve_candidate_match(direct_spec.flavor, src) else {
            continue;
        };
        let supported = effective_supported_protocols(src);
        let protocol = (src.kind == "api").then(|| {
            m.upstream_protocol
                .clone()
                .unwrap_or_else(|| crate::connections::auth_protocol(&src.platform, src.protocol.as_deref()).to_string())
        });
        let display_base = m
            .resolved_base_url
            .clone()
            .or_else(|| src.base_url.clone());
        let active = active_conn_id.as_deref() == Some(src.id.as_str());
        let bridge_reason = (m.transport == "none").then(|| m.reason.clone()).flatten();

        out.push(DirectCandidate {
            connection_id: src.id.clone(),
            name: src.name.clone(),
            platform: src.platform.clone(),
            kind: src.kind.clone(),
            protocol,
            supported_protocols: if src.kind == "api" { supported } else { Vec::new() },
            protocol_urls: if src.kind == "api" { src.protocol_urls.clone() } else { HashMap::new() },
            base_url: display_base,
            masked: (!src.masked.trim().is_empty()).then_some(src.masked.clone()),
            default_model: src.model.clone(),
            models: src.models.clone(),
            compatible: m.compatible,
            reason: m.reason,
            transport: m.transport.to_string(),
            bridge_upstream_protocol: (m.transport == "bridge").then_some(m.upstream_protocol).flatten(),
            bridge_caller_protocol: m.caller_protocol,
            bridge_reason,
            active,
        });
    }

    out.sort_by(|a, b| {
        let tier = |c: &DirectCandidate| -> u8 {
            if !c.compatible {
                2
            } else if c.transport == "native" {
                0
            } else {
                1
            }
        };
        b.active
            .cmp(&a.active)
            .then_with(|| tier(a).cmp(&tier(b)))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.connection_id.cmp(&b.connection_id))
    });
    out
}

/// 一次性读取 `connections` 并批量计算多个 Agent 的直连候选列表（前端切换零等待预热）。
pub fn direct_candidates_batch(
    conn: &Connection,
    agents: &[String],
) -> HashMap<String, Vec<DirectCandidate>> {
    let sources = super::direct::load_source_list(conn);
    let mut map = HashMap::with_capacity(agents.len());
    for agent in agents {
        map.insert(agent.clone(), build_direct_candidates(conn, agent, &sources));
    }
    map
}

/// 生成本地单连接桥接专用随机访问令牌：`jolu-bridge-<agent>-<16hex>`。
pub(crate) fn generate_bridge_token(agent: &str) -> String {
    let mut bytes = [0u8; 8];
    if getrandom::getrandom(&mut bytes).is_err() {
        let now = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default() as u64;
        bytes = now.to_le_bytes();
    }
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("jolu-bridge-{agent}-{hex}")
}

/// 为 CLI 构造写进磁盘配置的本地 `DirectBridge` 地址。
pub(crate) fn bridge_base_for_agent(agent: &str, port: u16) -> String {
    match agent {
        "claude-code" | "codex" | "gemini" => format!("http://127.0.0.1:{port}/direct/{agent}"),
        _ => format!("http://127.0.0.1:{port}/direct/{agent}/v1"),
    }
}

/// 判断给定 URL 是否指向本机回环的 `/direct/{agent}`（忽略具体端口号，用于端口漂移对账）。
pub(crate) fn is_bridge_loopback_base(agent: &str, raw_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw_url.trim()) else {
        return false;
    };
    let loopback = match url.host() {
        Some(url::Host::Domain(h)) => h.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    if !loopback || url.port().is_none() {
        return false;
    }
    let path = url.path().trim_end_matches('/');
    path == format!("/direct/{agent}") || path == format!("/direct/{agent}/v1")
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_wire_bridge_with_context(
    flavor: DirectFlavor,
    agent: &str,
    src: &ConnectionSource,
    upstream_protocol: &str,
    caller_protocol: &str,
    upstream_base_url: Option<String>,
    bridge_port: u16,
    bridge_token: &str,
    chosen_model: Option<String>,
    subagent_model: Option<&str>,
    tiers: Option<&TierModels>,
    long_context: &str,
    effort_level: Option<String>,
    reusable: Option<Value>,
    prior_applied: Option<&Applied>,
    model_meta: &dyn Fn(&str) -> Option<(Option<i64>, Option<i64>)>,
    check_runtime_env: bool,
) -> Result<DirectWritePlan, String> {
    let bridge_base = bridge_base_for_agent(agent, bridge_port);
    let bridge_hash = token_fingerprint(bridge_token);
    let meta = BridgeTargetMeta {
        caller_protocol,
        upstream_protocol,
        upstream_base: upstream_base_url.clone(),
    };

    match flavor {
        DirectFlavor::ClaudeCode => {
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
                &src.models, chosen_model.as_deref(), subagent_model, tiers, prior_applied, model_meta, long_context, effort_level.clone(),
            );
            let next_text = claude::claude_wire_direct(
                &orig_text, Some(&bridge_base), bridge_token, chosen_model.as_deref(), None, None,
                subagent_model, tiers, &|_| (None, None), &extras,
            )?;
            let extra_env = chosen_model.as_deref().map(|m| claude::claude_extra_env(m, &extras)).unwrap_or_default();
            Ok(DirectWritePlan {
                files: vec![ExpectedWrite { path, expected_before: orig_bytes, next: next_text.into_bytes() }],
                snapshot: reusable.or(computed_snap),
                applied: Applied {
                    base: bridge_base,
                    token: Some(bridge_token.to_string()),
                    wiring_mode: Some(WiringMode::DirectBridge),
                    connection_id: Some(src.id.clone()),
                    connection_name: Some(src.name.clone()),
                    direct_kind: Some("api".into()),
                    token_hash: Some(bridge_hash),
                    model: chosen_model,
                    subagent_model: subagent_model.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
                    tiers: tiers.cloned(),
                    extra_env,
                    effort_level,
                    direct_upstream_protocol: Some(upstream_protocol.to_string()),
                    direct_caller_protocol: Some(caller_protocol.to_string()),
                    direct_base_url: upstream_base_url,
                    ..Default::default()
                },
            })
        }
        DirectFlavor::Codex => {
            if check_runtime_env {
                crate::cli_apply::validate_codex_environment(Some(&bridge_base), |k| std::env::var(k).ok())?;
            }
            let toml_path = config_path("codex").ok_or("未找到 Codex 配置目录")?;
            let auth_path = codex_auth_path_for(&toml_path)?;
            let orig_toml_bytes = read_optional_bytes(&toml_path)?;
            let orig_auth_bytes = read_optional_bytes(&auth_path)?;
            let orig_toml = orig_toml_bytes.as_deref().map(|b| std::str::from_utf8(b).map(str::to_string).map_err(|_| "config.toml 不是有效 UTF-8")).transpose()?.unwrap_or_default();
            let orig_auth_str = orig_auth_bytes.as_deref().map(|b| std::str::from_utf8(b).map(str::to_string).map_err(|_| "auth.json 不是有效 UTF-8")).transpose()?;
            let mut auth_val: Value = match orig_auth_bytes.as_deref() {
                Some(b) if !b.is_empty() => serde_json::from_slice(b).map_err(|_| "auth.json 不是有效 JSON")?,
                _ => serde_json::json!({}),
            };
            let auth_obj = auth_val.as_object_mut().ok_or("auth.json 顶层不是对象")?;
            auth_obj.remove("tokens");
            auth_obj.remove("last_refresh");
            auth_obj.remove("auth_mode");
            auth_obj.insert("OPENAI_API_KEY".into(), Value::String(bridge_token.to_string()));
            let next_auth_bytes = serde_json::to_vec_pretty(&auth_val).map_err(|e| e.to_string())?;
            let next_toml = codex::codex_direct_api_wire(&orig_toml, Some(&bridge_base), chosen_model.as_deref())?;
            let computed_snap = codex::codex_direct_snapshot(
                &orig_toml, orig_auth_str.as_deref(), prior_applied.and_then(|a| a.provider.as_deref()), prior_applied.and_then(|a| a.model.as_deref()),
            );
            Ok(DirectWritePlan {
                files: vec![
                    ExpectedWrite { path: auth_path, expected_before: orig_auth_bytes, next: next_auth_bytes },
                    ExpectedWrite { path: toml_path, expected_before: orig_toml_bytes, next: next_toml.into_bytes() },
                ],
                snapshot: reusable.or(computed_snap),
                applied: Applied {
                    base: bridge_base,
                    token: Some(bridge_token.to_string()),
                    wiring_mode: Some(WiringMode::DirectBridge),
                    connection_id: Some(src.id.clone()),
                    connection_name: Some(src.name.clone()),
                    direct_kind: Some("api".into()),
                    token_hash: Some(bridge_hash),
                    provider: Some("jolu".to_string()),
                    model: chosen_model,
                    direct_upstream_protocol: Some(upstream_protocol.to_string()),
                    direct_caller_protocol: Some(caller_protocol.to_string()),
                    direct_base_url: upstream_base_url,
                    ..Default::default()
                },
            })
        }
        DirectFlavor::Gemini | DirectFlavor::OpenCode => plan_wire_bridge_gemini_or_opencode(
            flavor,
            src,
            upstream_protocol,
            caller_protocol,
            upstream_base_url,
            bridge_base,
            bridge_token,
            bridge_hash,
            chosen_model,
            reusable,
            prior_applied,
        ),
        DirectFlavor::OpenClaw => plan_openclaw_direct(src, bridge_token, "openai", Some(&bridge_base), chosen_model.as_deref(), reusable, model_meta, Some(&meta)),
        DirectFlavor::Kimi => plan_kimi_direct(src, bridge_token, "openai", Some(&bridge_base), chosen_model.as_deref(), reusable, model_meta, Some(&meta)),
        DirectFlavor::Pi => plan_pi_direct(src, bridge_token, "openai", Some(&bridge_base), chosen_model.as_deref(), reusable, model_meta, Some(&meta)),
        DirectFlavor::Dsh => plan_dsh_direct(src, bridge_token, "openai", Some(&bridge_base), chosen_model.as_deref(), reusable, prior_applied, model_meta, Some(&meta)),
        DirectFlavor::Qwen => plan_qwen_direct(src, bridge_token, "openai", Some(&bridge_base), chosen_model.as_deref(), reusable, prior_applied, model_meta, Some(&meta)),
        DirectFlavor::AntigravityDesktop => antigravity_desktop::plan_direct(src, bridge_token, "openai", Some(&bridge_base), chosen_model.as_deref(), reusable, model_meta, Some(&meta)),
    }
}

#[allow(clippy::too_many_arguments)]
fn plan_wire_bridge_gemini_or_opencode(
    flavor: DirectFlavor,
    src: &ConnectionSource,
    upstream_protocol: &str,
    caller_protocol: &str,
    upstream_base_url: Option<String>,
    bridge_base: String,
    bridge_token: &str,
    bridge_hash: String,
    chosen_model: Option<String>,
    reusable: Option<Value>,
    prior_applied: Option<&Applied>,
) -> Result<DirectWritePlan, String> {
    match flavor {
        DirectFlavor::Gemini => {
            let env_path = config_path("gemini").ok_or("未找到 Gemini 配置目录")?;
            let settings_path = gemini_settings_path_for(&env_path)?;
            let orig_env_bytes = read_optional_bytes(&env_path)?;
            let orig_settings_bytes = read_optional_bytes(&settings_path)?;
            let orig_env = orig_env_bytes.as_deref().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
            let orig_settings = orig_settings_bytes.as_deref().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
            let plan = gemini_opencode::gemini_plan_direct(
                &orig_env, &orig_settings, Some(&bridge_base), bridge_token, chosen_model.as_deref(),
                prior_applied.map(|a| a.base.as_str()), prior_applied.and_then(|a| a.token_hash.as_deref()), prior_applied.and_then(|a| a.model.as_deref()),
            )?;
            Ok(DirectWritePlan {
                files: vec![
                    ExpectedWrite { path: settings_path, expected_before: orig_settings_bytes, next: plan.settings.into_bytes() },
                    ExpectedWrite { path: env_path, expected_before: orig_env_bytes, next: plan.env.into_bytes() },
                ],
                snapshot: reusable.or(Some(plan.snapshot)),
                applied: Applied {
                    base: bridge_base,
                    token: Some(bridge_token.to_string()),
                    wiring_mode: Some(WiringMode::DirectBridge),
                    connection_id: Some(src.id.clone()),
                    connection_name: Some(src.name.clone()),
                    direct_kind: Some("api".into()),
                    token_hash: Some(bridge_hash),
                    model: chosen_model,
                    direct_upstream_protocol: Some(upstream_protocol.to_string()),
                    direct_caller_protocol: Some(caller_protocol.to_string()),
                    direct_base_url: upstream_base_url,
                    ..Default::default()
                },
            })
        }
        DirectFlavor::OpenCode => {
            let path = config_path("opencode").ok_or("未找到 OpenCode 配置目录")?;
            let orig_bytes = read_optional_bytes(&path)?;
            let orig_text = orig_bytes.as_deref().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
            let (next_text, computed_snap, written_model) = gemini_opencode::opencode_wire_direct(
                &orig_text, "openai", Some(&bridge_base), bridge_token, &src.name, &src.models,
                chosen_model.as_deref(), prior_applied.and_then(|a| a.model.as_deref()),
            )?;
            Ok(DirectWritePlan {
                files: vec![ExpectedWrite { path, expected_before: orig_bytes, next: next_text.into_bytes() }],
                snapshot: reusable.or(computed_snap),
                applied: Applied {
                    base: bridge_base,
                    token: Some(bridge_token.to_string()),
                    wiring_mode: Some(WiringMode::DirectBridge),
                    connection_id: Some(src.id.clone()),
                    connection_name: Some(src.name.clone()),
                    direct_kind: Some("api".into()),
                    token_hash: Some(bridge_hash),
                    provider: Some("@ai-sdk/openai-compatible".into()),
                    model: written_model,
                    direct_upstream_protocol: Some(upstream_protocol.to_string()),
                    direct_caller_protocol: Some(caller_protocol.to_string()),
                    direct_base_url: upstream_base_url,
                    ..Default::default()
                },
            })
        }
        _ => unreachable!(),
    }
}

/// 严格校验磁盘配置与 `DirectBridge` 记录（精确匹配端口与本地桥接令牌）。
pub(crate) fn is_wired_bridge(agent: &str, text: &str, record: &WiringRecord) -> bool {
    check_bridge_disk(agent, text, record, true)
}

/// 宽松核对磁盘配置是否仍为本实例写下的 `DirectBridge`（忽略端口，用于启动对账与 `reusable_snapshot`）。
pub(crate) fn is_bridge_ours_any_port(agent: &str, text: &str, record: &WiringRecord) -> bool {
    check_bridge_disk(agent, text, record, false)
}

fn check_bridge_disk(
    agent: &str,
    text: &str,
    record: &WiringRecord,
    require_exact_base: bool,
) -> bool {
    let Some(applied) = record.applied() else {
        return false;
    };
    if !applied.is_direct_bridge() {
        return false;
    }
    let Some(expected_hash) = applied.token_hash.as_deref() else {
        return false;
    };
    let expected_base = applied.base.trim().trim_end_matches('/');
    let base_ok = |actual: Option<String>| -> bool {
        let Some(b) = actual.map(|s| s.trim().trim_end_matches('/').to_string()).filter(|s| !s.is_empty()) else {
            return false;
        };
        if require_exact_base {
            b == expected_base
        } else {
            is_bridge_loopback_base(agent, &b)
        }
    };
    let tok_ok = |actual: Option<String>| -> bool {
        actual.is_some_and(|t| {
            let trimmed = t.trim();
            trimmed.starts_with("jolu-") && token_fingerprint(trimmed) == expected_hash
        })
    };

    if require_exact_base {
        return match agent {
            "claude-code" => super::direct::check_claude_direct(text, &applied, "api"),
            "codex" => super::direct::check_codex_direct(text, &applied, "api"),
            "gemini" => super::direct::check_gemini_direct(text, &applied),
            "opencode" => super::direct::check_opencode_direct(text, &applied),
            "openclaw" => check_openclaw_direct(text, &applied),
            "kimi" => check_kimi_direct(text, &applied),
            "pi" => check_pi_direct(text, &applied),
            "dsh" => check_dsh_direct(text, &applied),
            "qwen" => check_qwen_direct(text, &applied),
            "antigravity-desktop" => antigravity_desktop::check_direct(text, &applied),
            _ => false,
        };
    }

    match agent {
        "claude-code" => {
            tok_ok(claude::claude_current_token(text))
                && claude::claude_env(text, "ANTHROPIC_API_KEY").is_none_or(|v| v.trim().is_empty())
                && base_ok(claude::claude_current_base(text))
        }
        "codex" => {
            let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else { return false };
            if doc.get("openai_base_url").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty()) {
                return false;
            }
            if doc.get("model_provider").and_then(|v| v.as_str()) != Some("jolu") {
                return false;
            }
            if !base_ok(codex::codex_provider_base(text, "jolu")) {
                return false;
            }
            let Some(toml_path) = config_path("codex") else { return false };
            let Ok(auth_path) = codex_auth_path_for(&toml_path) else { return false };
            let Ok(auth_text) = crate::steady::read_to_string(&auth_path) else { return false };
            let Ok(auth_val) = serde_json::from_str::<Value>(&auth_text) else { return false };
            auth_val.get("tokens").is_none()
                && tok_ok(auth_val.get("OPENAI_API_KEY").and_then(Value::as_str).map(str::to_string))
        }
        "gemini" => {
            tok_ok(dotenv_get(text, "GEMINI_API_KEY"))
                && base_ok(dotenv_get(text, "GOOGLE_GEMINI_BASE_URL"))
                && config_path("gemini")
                    .and_then(|p| gemini_settings_path_for(&p).ok())
                    .and_then(|p| crate::steady::read_to_string(&p).ok())
                    .and_then(|s| gemini_opencode::gemini_selected_type(&s))
                    .as_deref()
                    == Some("gemini-api-key")
        }
        "opencode" => {
            let Ok(root) = serde_json::from_str::<Value>(text) else { return false };
            let Some(jolu) = root.pointer("/provider/jolu") else { return false };
            tok_ok(jolu.pointer("/options/apiKey").and_then(Value::as_str).map(str::to_string))
                && base_ok(jolu.pointer("/options/baseURL").and_then(Value::as_str).map(str::to_string))
        }
        "openclaw" => {
            tok_ok(openclaw::current_token(text))
                && base_ok(openclaw::current_base(text))
                && openclaw::selected_ours(text)
        }
        "kimi" => {
            tok_ok(kimi::kimi_current_token(text))
                && base_ok(kimi::kimi_current_base(text))
                && kimi::kimi_default_model_ours(text)
        }
        "pi" => {
            tok_ok(pi::current_token(text))
                && base_ok(pi::current_base(text))
                && config_path("pi")
                    .and_then(|p| super::direct_extra::pi_settings_path_for(&p).ok())
                    .and_then(|p| crate::steady::read_to_string(&p).ok())
                    .is_some_and(|s| pi::selected_ours(&s))
        }
        "dsh" => {
            let (_, items) = dsh::dsh_parse(text);
            dsh::dsh_default_model(&items).is_some()
                && base_ok(dsh::dsh_route_base(&items))
                && crate::creds::home().is_some_and(|h| tok_ok(dsh::current_token(&h)))
        }
        "qwen" => {
            tok_ok(qwen::current_token(text)) && base_ok(qwen::current_base(text))
        }
        "antigravity-desktop" => {
            antigravity_desktop::is_gateway_enabled(text)
                && tok_ok(antigravity_desktop::current_token(text))
                && base_ok(antigravity_desktop::current_base(text))
        }
        _ => false,
    }
}
