#![allow(unused_imports)]
//! 接线层：把各 agent 的配置指向本机网关。

use std::path::{Path, PathBuf};

pub(crate) mod adapters;
pub(crate) mod antigravity;
pub(crate) mod antigravity_desktop;
pub(crate) mod claude;
pub(crate) mod codex;
pub mod diff;
pub mod direct;
pub(crate) mod direct_bridge;
pub(crate) mod dsh;
pub(crate) mod direct_extra;
pub(crate) mod extra;
pub(crate) mod files;
pub(crate) mod gemini_opencode;
pub(crate) mod kimi;
pub(crate) mod openclaw;
pub(crate) mod pi;
pub(crate) mod qwen;
pub(crate) mod specs;
pub mod store;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_direct;
#[cfg(test)]
mod tests_user_edits;
pub(crate) mod workbuddy;
pub(crate) mod zcode;

use store::{Applied, TierModels, WiringRecord};

pub(crate) use claude::{
    claude_capabilities, claude_current_base, claude_current_token, claude_extra_env,
    claude_read_model, ClaudeExtras, CLAUDE_AUTO_MODE_SERVER, CLAUDE_COMPACT_WINDOW,
    CLAUDE_MAX_CONTEXT, CLAUDE_MAX_OUTPUT, CLAUDE_MODEL_CAPABILITIES,
};
pub(crate) use claude::{
    claude_conflicts, claude_env, claude_env_keys, claude_restore, claude_restore_with_effort,
    claude_snapshot, claude_snapshot_is_structured, claude_tier_env, claude_wire,
    drop_our_effort, drop_our_extras, effective_effort, fit_effort, is_claude_family,
    is_fable_family, written_by_us, CLAUDE_ABOUT, CLAUDE_CLOUD_SWITCHES, CLAUDE_EXTRA_KEYS,
    CLAUDE_TIERS,
};
pub(crate) use codex::{
    codex_effective_base, codex_oauth_logged_in, codex_provider_base,
    codex_restore, codex_snapshot, codex_wire, CODEX_PROVIDER,
};
pub use files::{config_path_for, write_json_atomic_public};
pub(crate) use files::{
    backup, config_path, dotenv_get, foreign_marker, ours_with, parse_toml_document,
    points_at_gateway, prune_empty_table, token_for, verify_written, wire_dotenv,
    write_all_with_rollback, write_atomic,
};
#[cfg(test)]
pub(crate) use files::ours;
pub(crate) use gemini_opencode::{
    gemini_current_base, gemini_current_token, gemini_plan, gemini_restore, gemini_selected_type,
    gemini_settings_path, gemini_settings_text, opencode_current_base, opencode_current_token,
    opencode_restore, opencode_wire,
};
pub(crate) use kimi::{
    kimi_current_base, kimi_current_token, kimi_default_model_ours, kimi_default_ours, kimi_dir,
    kimi_dir_public, kimi_provider_read, kimi_restore, kimi_snapshot, kimi_wire,
    KIMI_DEFAULT_CONTEXT, KIMI_PROVIDER,
};
pub use zcode::ZcodeModel;
pub(crate) use zcode::{
    array_at, is_ours, object_path, parse_object, prune_empty_json_at, prune_empty_json_object,
    zcode_clean_legacy, zcode_config_restore, zcode_config_wire, zcode_current_base,
    zcode_current_token, zcode_dir, zcode_dir_public, zcode_rule, zcode_rules_restore,
    zcode_rules_snapshot, zcode_rules_wire, ZCODE_DEFAULT_CONTEXT, ZCODE_PROVIDER,
};

pub fn agents() -> &'static [&'static str] {
    specs::ids()
}

pub fn is_agent(agent: &str) -> bool {
    specs::spec(agent).is_some()
}

/// 某 agent 的接入状态。
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct WiringStatus {
    pub agent: String,
    /// 是否已接入（Gateway Relay 或 Direct 直连）
    pub wired: bool,
    /// 配置文件路径（展示用；不存在时为 None）
    pub config_path: Option<String>,
    /// 需要重启 agent 才生效时给出提示
    pub notice: Option<String>,
    /// 无法接线的原因（已安装但没有可写配置等）
    pub reason: Option<String>,
    /// 接线记录的阶段：idle / pending / wired；没有记录时为 None
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// 漂移：pending / removed / changed / foreign / model_changed / credential_outdated；正常或被接受后为 None
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drift: Option<String>,
    /// Codex 检测到的登录方式：oauth / provider；其他 agent 为 None
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codex_mode: Option<String>,
    /// B8a：Claude Code 配置里**现在**的主模型（回读 settings.json，`/model` 改的就是它）；
    /// 其他 agent 或读不到时为 None
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_model: Option<String>,
    /// B8b：`current_model` 是档位别名（opus / sonnet / haiku / fable / best / opusplan）时解析出的真实模型
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_resolved: Option<String>,
    /// 是否支持直连单一供应商模式
    pub supports_direct: bool,
    /// 当前接线模式：`"relay"` | `"direct"` | `"direct_bridge"` | None
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wiring_mode: Option<String>,
    /// 直连模式关联的连接 ID
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_connection_id: Option<String>,
    /// 直连模式关联的连接名称
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_connection_name: Option<String>,
    /// 直连模式类型：`"api"` | `"auth"`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_kind: Option<String>,
    /// 是否正在通过模型路由转发（Relay）接入
    pub is_relay_wired: bool,
    /// 是否正在通过直连或单连接路由（Direct / DirectBridge）接入
    pub is_direct_wired: bool,
    /// 是否正在通过原生直连（Direct）接入
    pub is_native_direct: bool,
    /// 是否正在通过单连接路由（DirectBridge）接入
    pub is_direct_bridge: bool,
    /// 直连传输方式：`"native"` | `"bridge"` | None
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_transport: Option<String>,
    /// 单连接路由上游协议（如 `"openai"` / `"anthropic"`）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_upstream_protocol: Option<String>,
    /// 单连接路由调用方协议（如 `"anthropic"` / `"openai_responses"` / `"gemini"` / `"openai"`）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_caller_protocol: Option<String>,
}

/* ─────────────────────────── 纯函数：各 agent 的配置读写 ─────────────────────────── */

/// 网关写入的地址 / token 特征：任何 127.0.0.1 / localhost 地址或 `jolu-*` 令牌。
pub(crate) fn is_gateway_value(value: &str) -> bool {
    let value = value.trim();
    value.starts_with("jolu-") || value.contains("127.0.0.1") || value.contains("localhost")
}

/// API 连接是否把本机 Jolu 网关当成了上游（自引用）：地址是回环，且密钥是 Jolu 签发的 `jolu-*` 令牌。
///
/// 为什么：有人把接线后的 Claude Code 配置（`127.0.0.1:<端口>` + `jolu-claude-code.<实例>`）当作自定义供应商填回来，
/// 网关拉这条连接的模型时会问自己，拿回已带 `来源/` 前缀的整份聚合清单再存成它的模型，下一轮再套一层，
/// 模型目录无限膨胀（实测 186 层、1676 条）；请求路由到它还会转回网关自己。
/// 三条同时满足才算：回环地址、`jolu-` 令牌、端口就是**本实例**网关的端口。不误伤本机 Ollama / LM Studio
/// 等回环上游、别台机器的局域网共享，也不误伤用端口转发映射到本机的别台 Jolu、或本机另一个 Jolu 实例（端口不同）。
pub(crate) fn is_self_upstream(base: &str, secret: &str) -> bool {
    is_self_upstream_at(base, secret, own_gateway_port())
}

/// 取原值快照时用的**严格**判定：这个值是不是 Jolu 网关写进去的（是就不收进快照）。
///
/// 深测 F1：以前快照用 [`is_gateway_value`]（任何 127.0.0.1 / localhost 都算网关），用户原本指向本机的
/// claude-code-router、LiteLLM、Ollama、本地 Gemini 代理都被当成网关值丢掉，断开后无法还原。
/// 现在只认：`jolu-` 令牌；指向本实例网关端口的回环地址；或者同一份配置里的令牌是 `jolu-`
/// （`token_is_ours`）时的任意回环地址——换过端口后残留的旧网关地址也认得出。
/// 断开时的还原守卫（「当前值还是我们的才还原」）仍用宽松的 [`is_gateway_value`]。
pub(crate) fn gateway_written(value: &str, token_is_ours: bool) -> bool {
    let value = value.trim();
    if value.starts_with("jolu-") {
        return true;
    }
    let loopback_port = reqwest::Url::parse(value).ok().and_then(|url| {
        let loopback = match url.host() {
            Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
            None => false,
        };
        loopback.then(|| url.port_or_known_default())
    });
    match loopback_port {
        Some(port) => token_is_ours || port == Some(own_gateway_port()),
        None => false,
    }
}

/// 本实例网关端口：正在监听的优先，没在监听时取设置里的端口。
fn own_gateway_port() -> u16 {
    crate::gateway::escape::own_gateway_port()
}

pub(crate) fn is_self_upstream_at(base: &str, secret: &str, port: u16) -> bool {
    if !secret.trim().starts_with("jolu-") {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(base.trim()) else { return false };
    let loopback = match url.host() {
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        None => false,
    };
    loopback && url.port_or_known_default() == Some(port)
}

/// Claude Code 的模型档位（magpie `claudeTiers` 同款）。
/// 接线时各档**默认跟随主模型**（magpie 的 `Follows: "model"` 语义）：选一次主模型，
/// opus/sonnet/haiku/fable 与 small-fast 全部写成它；用户在 /model 里的切换不再被覆盖——
/// 因为 `ANTHROPIC_MODEL` 会被删掉（它压过 /model 的选择，写了它切换只在本会话生效）。

/// 工具配置里的令牌仍是这条接线记录写下的那个：文件还是我们接管的，只是端口对不上（端口改过）。
///
/// 深测 F2：端口变了以后 [`status_with`] 按新端口判为「未接线」，启动自愈会把记录当作「外部改动」清掉，
/// 原值快照随之丢失，逃生门与卸载也不再还原。令牌仍对得上时，这条记录必须保留、仍可断开还原。
pub(crate) fn token_still_ours(agent: &str, record: Option<&WiringRecord>) -> bool {
    let Some(expected) = record.and_then(|r| r.token.as_deref()).filter(|t| !t.trim().is_empty()) else { return false };
    let (Some(spec), Some(path), Some(home)) = (specs::spec(agent), config_path(agent), crate::creds::home()) else { return false };
    let Ok(text) = crate::steady::read_to_string(&path) else { return false };
    (spec.token)(&home, &text).is_some_and(|current| current.trim() == expected.trim())
}

pub fn status(agent: &str, port: u16) -> WiringStatus {
    status_with(agent, port, None)
}

fn file_stamp(path: &Path) -> Option<(u128, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((mtime, meta.len()))
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct WiringStatusCacheKey {
    agent: String,
    port: u16,
    path: PathBuf,
    record_state: Option<String>,
    record_owner: Option<String>,
    record_token: Option<String>,
    record_applied: Option<String>,
    primary: Option<(u128, u64)>,
    aux1: Option<(u128, u64)>,
    aux2: Option<(u128, u64)>,
}

struct CachedWiringStatus {
    status: WiringStatus,
    cached_at: std::time::Instant,
}

static WIRING_STATUS_CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<WiringStatusCacheKey, CachedWiringStatus>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

fn wiring_status_cache_key(
    agent: &str,
    port: u16,
    record: Option<&WiringRecord>,
) -> Option<WiringStatusCacheKey> {
    if agent == "antigravity" || !is_agent(agent) {
        return None;
    }
    let path = config_path(agent)?;
    let primary = file_stamp(&path);
    let (aux1, aux2) = match agent {
        "codex" => (
            crate::creds::codex_dir().and_then(|d| file_stamp(&d.join("auth.json"))),
            None,
        ),
        "gemini" => (
            gemini_settings_path().and_then(|p| file_stamp(&p)),
            None,
        ),
        "claude-code" => (
            path.parent().and_then(|d| file_stamp(&d.join(".credentials.json"))),
            path.parent().and_then(|d| d.parent()).and_then(|h| file_stamp(&h.join(".claude.json"))),
        ),
        "antigravity-desktop" => (
            crate::creds::home().and_then(|h| file_stamp(&antigravity_desktop::legacy_config_path(&h))),
            None,
        ),
        _ => (None, None),
    };
    Some(WiringStatusCacheKey {
        agent: agent.to_string(),
        port,
        path,
        record_state: record.map(|r| r.state.clone()),
        record_owner: record.map(|r| r.owner.clone()),
        record_token: record.and_then(|r| r.token.clone()),
        record_applied: record.and_then(|r| r.applied_json.clone()),
        primary,
        aux1,
        aux2,
    })
}

/// 带接线记录的探测：pending 要单独说明，不能当成「已接线」。
/// 通过目标配置文件与关联凭证文件的 `(mtime, len)` 缓存结果，外部修改立即可见、未变动时零读盘解析。
pub fn status_with(agent: &str, port: u16, record: Option<&WiringRecord>) -> WiringStatus {
    if let Some(key) = wiring_status_cache_key(agent, port, record) {
        let missing_primary = key.primary.is_none();
        if let Ok(guard) = WIRING_STATUS_CACHE.lock() {
            if let Some(entry) = guard.get(&key) {
                if !missing_primary || entry.cached_at.elapsed() < std::time::Duration::from_secs(3) {
                    return entry.status.clone();
                }
            }
        }
        let computed = status_with_uncached(agent, port, record);
        if let Ok(mut guard) = WIRING_STATUS_CACHE.lock() {
            if guard.len() > 128 {
                guard.clear();
            }
            guard.insert(
                key,
                CachedWiringStatus {
                    status: computed.clone(),
                    cached_at: std::time::Instant::now(),
                },
            );
        }
        return computed;
    }
    status_with_uncached(agent, port, record)
}

fn status_with_uncached(agent: &str, port: u16, record: Option<&WiringRecord>) -> WiringStatus {
    let codex_mode = (agent == "codex").then(|| {
        if codex_oauth_logged_in() { "oauth" } else { "provider" }.to_string()
    });
    let supports_direct = specs::spec(agent).and_then(|spec| spec.direct).is_some();
    let direct_rec = record.filter(|r| r.is_direct() && r.state != "idle");
    let direct_applied = direct_rec.and_then(|r| r.applied());
    let direct_connection_id = direct_applied.as_ref().and_then(|a| a.connection_id.clone());
    let direct_connection_name = direct_applied.as_ref().and_then(|a| a.connection_name.clone());
    let direct_kind = direct_applied.as_ref().and_then(|a| a.direct_kind.clone());
    let direct_upstream_protocol = direct_applied.as_ref().and_then(|a| a.direct_upstream_protocol.clone());
    let direct_caller_protocol = direct_applied.as_ref().and_then(|a| a.direct_caller_protocol.clone());

    if !is_agent(agent) {
        return WiringStatus {
            agent: agent.into(),
            wired: false,
            config_path: None,
            notice: None,
            reason: Some("该工具不在接线范围".into()),
            state: record.map(|r| r.state.clone()),
            codex_mode,
            supports_direct,
            ..Default::default()
        };
    }
    let Some(path) = config_path(agent) else {
        return WiringStatus {
            agent: agent.into(),
            wired: false,
            config_path: None,
            notice: None,
            reason: Some("未找到用户目录".into()),
            state: record.map(|r| r.state.clone()),
            codex_mode,
            supports_direct,
            direct_connection_id,
            direct_connection_name,
            direct_kind,
            ..Default::default()
        };
    };
    let display = path.display().to_string();
    let installed = path.exists()
        || (specs::spec(agent)
            .is_some_and(|spec| spec.extra == specs::WiredExtra::GeminiApiKey)
            && gemini_settings_path().is_some_and(|p| p.exists()))
        || (specs::spec(agent)
            .is_some_and(|spec| spec.extra == specs::WiredExtra::AntigravityModel)
            && crate::creds::home().is_some_and(|home| crate::agents::wiring::antigravity::installed(&home)))
        || (specs::spec(agent)
            .is_some_and(|spec| spec.extra == specs::WiredExtra::AntigravityDesktop)
            && crate::creds::home().is_some_and(|home| crate::agents::wiring::antigravity_desktop::installed(&home)));
    if !installed {
        let can_create_direct = !record.is_some_and(|r| r.state != "idle")
            && supports_direct
            && crate::agent_discovery::has_cli(agent);
        if !can_create_direct {
            return WiringStatus {
                agent: agent.into(),
                wired: false,
                config_path: Some(display),
                notice: None,
                reason: Some("尚未安装或未生成配置文件".into()),
                state: record.map(|r| r.state.clone()),
                drift: direct_rec.map(|_| "removed".to_string()),
                codex_mode,
                supports_direct,
                direct_connection_id,
                direct_connection_name,
                direct_kind,
                direct_upstream_protocol,
                direct_caller_protocol,
                ..Default::default()
            };
        }
    }
    let text = if installed {
        crate::steady::read_to_string(&path).unwrap_or_default()
    } else {
        String::new()
    };
    if record.is_some_and(|r| r.state == "pending") {
        return WiringStatus {
            agent: agent.into(),
            wired: false,
            config_path: Some(display),
            notice: Some(restart_notice(agent).to_string()),
            reason: Some("上次接线未完成；启动时会按配置文件的实际内容修复".into()),
            state: Some("pending".into()),
            drift: Some("pending".into()),
            codex_mode,
            supports_direct,
            direct_connection_id,
            direct_connection_name,
            direct_kind,
            direct_upstream_protocol,
            direct_caller_protocol,
            ..Default::default()
        };
    }
    if let Some(rec) = direct_rec {
        return direct_status_with(
            agent,
            &text,
            display,
            codex_mode,
            supports_direct,
            rec,
            direct_applied,
        );
    }
    // 状态以文件里实际写下的值为准；旧版记录（无实例后缀）按本机网关端口判断。
    let instance = record.map(|r| r.instance_id.chars().take(8).collect::<String>()).unwrap_or_default();
    let kept = record.and_then(|r| r.applied()).and_then(|a| a.token);
    let wired = ours_with(agent, &text, port, &instance, kept.as_deref());
    let drift = if !wired && record.is_some_and(|r| r.state != "idle") {
        Some(
            if foreign_marker(agent, &text, &instance).is_some() {
                "foreign"
            } else if text.trim().is_empty() {
                "removed"
            } else {
                "changed"
            }
            .to_string(),
        )
    } else {
        None
    };
    // B8a：回读 Claude Code 现在的主模型；和上次接线写的不一致 = 用户在 Claude Code 里 /model 换过
    let (current_model, current_resolved) = match (agent, wired) {
        ("claude-code", true) => claude_read_model(&text).map_or((None, None), |(raw, resolved)| (Some(raw), resolved)),
        // Antigravity 的模型选择在 settings.json 的 `model`（`jolu/<模型>`），没有别的回读入口。
        ("antigravity", true) => crate::agents::wiring::antigravity::current_model(&text).map_or((None, None), |model| (Some(model), None)),
        ("antigravity-desktop", true) => crate::agents::wiring::antigravity_desktop::current_model(&text).map_or((None, None), |model| (Some(model), None)),
        _ => (None, None),
    };
    let applied_model = record.and_then(|r| r.applied()).and_then(|a| a.model);
    let drift = drift.or_else(|| {
        let now = current_resolved.as_deref().or(current_model.as_deref())?;
        let written = applied_model.as_deref()?;
        (model_key(now) != model_key(written)).then(|| "model_changed".to_string())
    });
    let notice = if agent == "antigravity-desktop" {
        match antigravity_desktop::conflict_notice() {
            Some(warn) => Some(format!("{}；{warn}", restart_notice(agent))),
            None => Some(restart_notice(agent).to_string()),
        }
    } else {
        Some(restart_notice(agent).to_string())
    };
    WiringStatus {
        agent: agent.into(),
        wired,
        config_path: Some(display),
        notice,
        reason: None,
        state: record.map(|r| r.state.clone()),
        drift,
        codex_mode,
        current_model,
        current_resolved,
        supports_direct,
        wiring_mode: wired.then(|| "relay".to_string()),
        direct_connection_id: None,
        direct_connection_name: None,
        direct_kind: None,
        is_relay_wired: wired,
        is_direct_wired: false,
        is_native_direct: false,
        is_direct_bridge: false,
        direct_transport: None,
        direct_upstream_protocol: None,
        direct_caller_protocol: None,
    }
}

fn direct_status_with(
    agent: &str,
    text: &str,
    display: String,
    codex_mode: Option<String>,
    supports_direct: bool,
    rec: &WiringRecord,
    direct_applied: Option<Applied>,
) -> WiringStatus {
    let is_bridge_rec = rec.is_direct_bridge();
    let is_direct_wired = direct_is_wired(agent, text, rec);
    let is_native_direct = is_direct_wired && !is_bridge_rec;
    let is_direct_bridge = is_direct_wired && is_bridge_rec;
    let drift = if !is_direct_wired {
        Some(if text.trim().is_empty() { "removed" } else { "changed" }.to_string())
    } else {
        None
    };
    let (current_model, current_resolved) = match (agent, is_direct_wired) {
        ("claude-code", true) => claude_read_model(text).map_or((None, None), |(raw, resolved)| (Some(raw), resolved)),
        _ => (None, None),
    };
    let applied_model = direct_applied.as_ref().and_then(|a| a.model.as_deref());
    let drift = drift.or_else(|| {
        let now = current_resolved.as_deref().or(current_model.as_deref())?;
        let written = applied_model?;
        (model_key(now) != model_key(written)).then(|| "model_changed".to_string())
    });
    WiringStatus {
        agent: agent.into(),
        wired: is_direct_wired,
        config_path: Some(display),
        notice: Some(restart_notice(agent).to_string()),
        reason: None,
        state: Some(rec.state.clone()),
        drift,
        codex_mode,
        current_model,
        current_resolved,
        supports_direct,
        wiring_mode: is_direct_wired.then(|| {
            if is_bridge_rec { "direct_bridge" } else { "direct" }.to_string()
        }),
        direct_connection_id: direct_applied.as_ref().and_then(|a| a.connection_id.clone()),
        direct_connection_name: direct_applied.as_ref().and_then(|a| a.connection_name.clone()),
        direct_kind: direct_applied.as_ref().and_then(|a| a.direct_kind.clone()),
        is_relay_wired: false,
        is_direct_wired,
        is_native_direct,
        is_direct_bridge,
        direct_transport: is_direct_wired.then(|| {
            if is_bridge_rec { "bridge" } else { "native" }.to_string()
        }),
        direct_upstream_protocol: direct_applied.as_ref().and_then(|a| a.direct_upstream_protocol.clone()),
        direct_caller_protocol: direct_applied.as_ref().and_then(|a| a.direct_caller_protocol.clone()),
    }
}

fn direct_bridge_ours(agent: &str, record: Option<&WiringRecord>) -> bool {
    let Some(rec) = record.filter(|r| r.is_direct_bridge()) else {
        return false;
    };
    let Some(path) = config_path(agent) else {
        return false;
    };
    let Ok(text) = crate::steady::read_to_string(&path) else {
        return false;
    };
    direct_bridge::is_bridge_ours_any_port(agent, &text, rec)
}

fn direct_is_wired(agent: &str, text: &str, record: &WiringRecord) -> bool {
    direct::is_wired_direct(agent, text, record)
}

fn direct_plan_unwire(
    agent: &str,
    path: &Path,
    original: &str,
    saved: Option<serde_json::Value>,
    record: &WiringRecord,
) -> Result<Option<Vec<(PathBuf, Vec<u8>)>>, String> {
    direct::plan_unwire_direct(agent, path, original, saved, record)
}

/// 比较两个模型名时忽略 `[1m]` 标记与 `:effort` 后缀和大小写。
pub(crate) fn model_key(model: &str) -> String {
    let (bare, _) = crate::agents::wiring::store::split_tier_value(model.trim());
    bare.trim().trim_end_matches("[1m]").trim_end_matches("[1M]").to_ascii_lowercase()
}

/// 回读 Claude Code 现在用的主模型（magpie `claudeMain` 的优先级链）：
/// 顶层 `model`（`/model` 写这里）→ `env.ANTHROPIC_MODEL` → `env.ANTHROPIC_DEFAULT_SONNET_MODEL`（默认档）。
/// 返回（原值，别名解析结果）：原值是档位别名时按对应档位 env 解析成真实模型（B8b），
/// `best` 按 opus、`opusplan` 按 opus 解析；档位 env 没写就没有解析结果。

pub(crate) fn restart_notice(agent: &str) -> &'static str {
    specs::spec(agent)
        .map(|spec| spec.notice)
        .unwrap_or("需重启后生效")
}

/// 重新接入时能否沿用接线记录里的旧快照（深测 F6）。
///
/// 只有配置文件**仍是我们写下的**，旧快照才代表「用户接入前的原值」：已接线、端口改过但令牌仍是
/// 我们的（F2），或上次停在 pending 但文件其实已写好。文件被外部改走（漂移）时，用户后来换的上游
/// 才是断开要还原的值——必须按当前文件重新取快照，否则断开会把它改回最早的旧值。
pub(crate) fn reusable_snapshot<'a>(agent: &str, port: u16, record: Option<&'a WiringRecord>) -> Option<&'a str> {
    let record = record?;
    let snapshot = record.original_json.as_deref()?;
    let still_ours = match record.state.as_str() {
        "pending" => reconcile_pending(agent, port, record) == "wired",
        "idle" => false,
        _ => {
            status_with(agent, port, Some(record)).wired
                || token_still_ours(agent, Some(record))
                || direct_bridge_ours(agent, Some(record))
        }
    };
    still_ours.then_some(snapshot)
}

/// 重新应用时优先沿用旧快照；只有第一次接线才使用当前文件算出的值。
pub(crate) fn effective_snapshot(prior: Option<&str>, computed: Option<serde_json::Value>) -> Option<String> {
    prior.map(str::to_string).or_else(|| computed.map(|s| s.to_string()))
}

/// 落盘一份接线计划：备份 → `before_write`（调用方先写 pending 记录）→ 多文件原子写（失败回滚）。
pub(crate) fn commit_plan(
    plan: WirePlan,
    backup_dir: &Path,
    before_write: impl FnOnce(Option<&str>, &Applied) -> Result<(), String>,
) -> Result<(Option<String>, Applied), String> {
    for (file, _) in &plan.files {
        backup(file, backup_dir)?;
    }
    before_write(plan.snapshot.as_deref(), &plan.applied)?;
    write_all_with_rollback(&plan.files)?;
    Ok((plan.snapshot, plan.applied))
}

/// 接线要写的全部文件与记账（只算不写）：[`wire`] 与接入前的「写入预览」共用。
pub(crate) struct WirePlan {
    pub files: Vec<(PathBuf, Vec<u8>)>,
    pub snapshot: Option<String>,
    pub applied: Applied,
}

/// 一次接线请求的全部输入。字段按「谁用」分组，每家工具只读自己需要的：
/// 通用字段在 `WireContext` 本身，选模型相关在 [`ModelChoice`]，Claude Code 专属在
/// [`ClaudeInput`]。
///
/// 为什么不再用位置参数：原来 16 个参数里每家只用到 3-4 个，而第 9 与第 12 格都是
/// `Option<&str>`——填错位置编译器不报错，运行时才发现「Claude 的档位写进了 Kimi」。
/// 详情见 `docs/plans/2026-11-20-agent-wiring-refactor-plan.md`。
pub(crate) struct WireContext<'a> {
    pub agent: &'a str,
    /// 网关根地址（`http://127.0.0.1:<port>`）。**拥有所有权**而不是 `&str`：
    /// 调用方原本写 `base: &format!(...)`，靠临时值生命周期延长才能编译，
    /// 一旦 ctx 需要跨语句存活就失效——这类脆弱性不值得省一次分配。
    pub base: String,
    /// 归属令牌（`jolu-<agent>.<实例8位>`）。同样拥有所有权（理由同 `base`）。
    /// Claude Code 的 keyHolds 会在 `plan_wire` 里把它换成保留的命名 Key。
    pub token: String,
    pub instance_short: &'a str,
    /// 网关模型目录：写进对方配置的模型清单来自这里（zcode / kimi / dsh / pi / extra 用）
    pub catalog: &'a [ZcodeModel],
    /// 上一次接线保存的原值：重新应用时用它，不能拿当前文件重新快照——
    /// 当前文件里可能已经是我们写进去的网关地址，重算会把用户的真实上游弄丢
    pub prior_snapshot: Option<&'a str>,
    pub chosen: ModelChoice<'a>,
    /// 只有 Claude Code 会读；其它家传 `None`
    pub claude: Option<ClaudeInput<'a>>,
}

/// 「选哪个模型」相关的输入。
/// `model` 只对 Claude Code 生效：网关按 `<来源>/<模型>` 选路，不写模型映射工具就会发自带别名；
/// 其它家用 `catalog` 的第一个或工具自己上次的选择。
pub(crate) struct ModelChoice<'a> {
    pub model: Option<&'a str>,
    pub label: Option<&'a str>,
    pub description: Option<&'a str>,
    /// 上一次接线写下的模型映射（取自接线记录的 applied），重新接线时用来把它
    /// 从「用户原值」里排除——否则断开接线会把用户的模型名还原成网关来源名
    pub prior_model: Option<&'a str>,
    pub prior_label: Option<&'a str>,
    pub prior_values: &'a [String],
    pub subagent_model: Option<&'a str>,
    pub tiers: Option<&'a TierModels>,
}

/// Claude Code 专属输入。
pub(crate) struct ClaudeInput<'a> {
    /// 档位「关于」：按写入值查 models.dev，给 /model 菜单用
    pub tier_about: &'a dyn Fn(&str) -> (Option<String>, Option<String>),
    pub extras: &'a ClaudeExtras,
    /// keyHolds：Claude Code 里已是网关认的命名客户端 Key 时保留它——那把 Key
    /// 带着用户设的每日上限与并发，换成 Jolu 的令牌就把这些约束丢了
    pub holds: &'a dyn Fn(&str) -> bool,
}

/// 接入的计划：读原值 → 拒绝别的实例 → 算出要写的文件与记账（只算不写；落盘见 [`commit_plan`]）。
pub(crate) fn plan_wire(ctx: &WireContext) -> Result<WirePlan, String> {
    let spec = specs::spec(ctx.agent).ok_or("该工具不在接线范围")?;
    let path = config_path(ctx.agent).ok_or("未找到用户目录")?;
    let original = if crate::steady::exists(&path) {
        crate::steady::read_to_string(&path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))?
    } else {
        String::new()
    };
    if let Some(suffix) = foreign_marker(ctx.agent, &original, ctx.instance_short) {
        return Err(format!("该工具已被另一个 Jolu 实例接管（尾号 {suffix}）；请先在那个实例里断开，或手动改回直连"));
    }
    let edits = (spec.wire)(ctx, &original)?;
    let mut files = edits.extra_files;
    files.push((path, edits.next.into_bytes()));
    Ok(WirePlan { files, snapshot: effective_snapshot(ctx.prior_snapshot, edits.snapshot), applied: edits.applied })
}

/// Gemini 接入前的固定提醒（深测 F8）。前端经 `translateDynamic` 出英文（`locales/en/dynamic.ts`），
/// 改这段文字必须同步改那边的键。
pub(crate) const GEMINI_DOTENV_NOTICE: &str = "Gemini CLI 只加载最先找到的一个 .env（从当前目录向上找到项目根，再到 ~/.gemini/.env），不会合并：在自带 .env 或 .gemini/.env 的项目目录里运行时，它读不到 ~/.gemini/.env 里的网关地址与 Key，接线在这些项目里不生效。另外，接入会把登录方式（security.auth.selectedType）改为 API Key，接线期间不再使用原来的 Google 登录，在上述项目里 Gemini 可能无法登录；断开后恢复原登录方式。";

/// 接线前要让用户知道的事（只读，不改文件）：
/// - Claude Code 的顶层 `model` 与 `env.ANTHROPIC_MODEL` 同时设了——接线会移除后者（它压过 /model 的选择），断开时还原；
/// - Gemini（深测 F8）：项目目录里的 `.env` 会让写在 `~/.gemini/.env` 的接线失效，且接入会把登录方式切到 API Key。
///   负责人选定的方案是不改接线方式、只在接入前说明。
pub fn preflight_notices(agent: &str) -> Vec<String> {
    if agent == "gemini" {
        return vec![GEMINI_DOTENV_NOTICE.to_string()];
    }
    if agent != "claude-code" {
        return Vec::new();
    }
    let Some(text) = config_path(agent).and_then(|path| crate::steady::read_to_string(path).ok()) else { return Vec::new() };
    claude_conflicts(&text)
}


pub(crate) fn unwire(agent: &str, port: u16, record: Option<&WiringRecord>) -> Result<bool, String> {
    let Some(files) = plan_unwire(agent, port, record)? else { return Ok(false) };
    write_all_with_rollback(&files)?;
    if let (Some(cleanup), Some(home)) = (specs::spec(agent).and_then(|spec| spec.after_unwire), crate::creds::home()) {
        cleanup(&home);
    }
    Ok(true)
}

/// 断开要写回的文件（只算不写）。None = 不是我们的配置，什么都不做。
/// 已接入时的「写入的改动」预览用它：还原后的内容 → 现在的内容 = Jolu 改了什么。
pub(crate) fn plan_unwire(agent: &str, port: u16, record: Option<&WiringRecord>) -> Result<Option<Vec<(PathBuf, Vec<u8>)>>, String> {
    let path = config_path(agent).ok_or("未找到用户目录")?;
    let spec = specs::spec(agent).ok_or("该工具不在接线范围")?;
    if !crate::steady::exists(&path) && !spec.unwire_without_main {
        return Ok(None);
    }
    let original = if crate::steady::exists(&path) {
        crate::steady::read_to_string(&path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))?
    } else {
        String::new()
    };
    let instance = record.map(|r| r.instance_id.chars().take(8).collect::<String>()).unwrap_or_default();
    // 别的实例写的配置不能由我们还原；没有记录（旧版升级）时不做这层判断。
    if !instance.is_empty() && foreign_marker(agent, &original, &instance).is_some() {
        return Ok(None);
    }
    // 记录里存的是接线前的原值（直连快照经加密保存）；没有记录时按「原来没有该键」处理。
    let saved: Option<serde_json::Value> = match record.and_then(|r| r.original_json.as_deref()) {
        Some(s) => match serde_json::from_str::<serde_json::Value>(s) {
            Ok(val) => Some(files::decrypt_snapshot_value(&val)?),
            Err(_) => None,
        },
        None => None,
    };
    if let Some(rec) = record.filter(|r| r.is_direct()) {
        return direct_plan_unwire(agent, &path, &original, saved, rec);
    }
    let input = adapters::UnwireInput { path, original, saved, port, record };
    (spec.unwire)(agent, &input)
}

/// 已接入时「写入的改动」：每个文件按「断开会还原成的内容 → 现在的内容」对比，即 Jolu 改了什么。
/// 不是我们的配置时返回空列表。
pub(crate) fn preview_wired(agent: &str, port: u16, record: Option<&WiringRecord>) -> Result<Vec<crate::agents::wiring::diff::FileDiff>, String> {
    let Some(files) = plan_unwire(agent, port, record)? else { return Ok(Vec::new()) };
    Ok(files
        .iter()
        .map(|(path, restored)| {
            let current = crate::steady::read_optional(path).ok().flatten().unwrap_or_default();
            let restored = String::from_utf8_lossy(restored);
            crate::agents::wiring::diff::diff_file(path, Some(&restored), &current)
        })
        .collect())
}

/// 接入前「写入预览」：现在的内容 → 将要写成的内容。
pub(crate) fn preview_plan(plan: &WirePlan) -> Vec<crate::agents::wiring::diff::FileDiff> {
    plan.files
        .iter()
        .map(|(path, next)| {
            let current = crate::steady::read_optional(path).ok().flatten();
            crate::agents::wiring::diff::diff_file(path, current.as_deref(), &String::from_utf8_lossy(next))
        })
        .collect()
}

/// 启动时修复 pending：文件里确实是我们写下的值 → 直接标 wired；否则标 idle。
/// 不在启动时重写配置文件：用户可能正是在两个版本之间手动改回了直连。
pub(crate) fn reconcile_pending(agent: &str, port: u16, record: &WiringRecord) -> &'static str {
    if record.state != "pending" {
        return "unchanged";
    }
    let Some(path) = config_path(agent) else { return "idle" };
    let Ok(text) = crate::steady::read_to_string(&path) else { return "idle" };
    if record.is_direct() {
        return if direct_is_wired(agent, &text, record)
            || (record.is_direct_bridge() && direct_bridge::is_bridge_ours_any_port(agent, &text, record))
        {
            "wired"
        } else {
            "idle"
        };
    }
    let applied = record.applied();
    let wrote = applied
        .as_ref()
        .map(|applied| {
            let base = applied.base.trim();
            let expected_port = base.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()).unwrap_or(port);
            ours_with(agent, &text, expected_port, &record.instance_id.chars().take(8).collect::<String>(), applied.token.as_deref())
        })
        .unwrap_or(false);
    if wrote { "wired" } else { "idle" }
}
