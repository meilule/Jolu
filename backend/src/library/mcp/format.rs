use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::types::{McpAgentMeta, McpServerInput, McpServerRecord, McpTransport, MCP_AGENTS};
use crate::library::{agent_key, agents, install_note, mcp_config_path};

pub fn agent_label(agent: &str) -> &'static str {
    match agent {
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        "gemini" => "Gemini CLI",
        "opencode" => "OpenCode",
        "zcode" => "ZCode",
        "qoder" => "Qoder",
        "qoder-cn" => "Qoder CN",
        "workbuddy" => "WorkBuddy",
        "qwen" => "Qwen Code",
        "kimi" => "Kimi Code",
        "pi" => "Pi",
        "antigravity" => "Antigravity",
        _ => "Agent",
    }
}

/// 配置文件里写 `${VAR}` 时 Agent 会不会自己展开。Kimi Code 的 mcp.json 文档只有
/// `bearerTokenEnvVar`、没有变量展开（kimi-code docs/en/customization/mcp.md），
/// Antigravity 的 mcp_config.json 也没有变量语法（antigravity.google/docs/mcp），
/// magpie `envref.go` 的 refsOf 对这两家同样判为不支持。
pub fn supports_env_refs(agent: &str) -> bool {
    !matches!(agent, "zcode" | "kimi" | "antigravity")
}

/// Pi 明确拒绝 `sse`（pi-mono docs/mcp.md「Configuration rules」），Antigravity 只接受
/// Streamable HTTP（antigravity.google/docs/mcp「Remote servers」）。
pub fn supports_sse(agent: &str) -> bool {
    !matches!(agent, "codex" | "pi" | "antigravity")
}

/// 条目里能逐个屏蔽子工具的 Agent：Codex `disabled_tools`、Gemini / Qwen `excludeTools`、
/// OpenCode 顶层 `tools`、Kimi / Antigravity `disabledTools`、Pi `toolExposure: hidden`。
pub fn supports_direct_tool_disable(agent: &str) -> bool {
    matches!(agent, "codex" | "gemini" | "opencode" | "qwen" | "kimi" | "pi" | "antigravity")
}

pub fn project_approval_note(agent: &str) -> Option<&'static str> {
    match agent {
        "claude-code" => Some("Claude Code 首次加载项目级 .mcp.json 时需在终端确认批准"),
        "qoder" => Some("Qoder 首次加载项目级 MCP 配置时需手动确认信任；Qoder CN 读同一个文件"),
        "qwen" => Some("Qwen Code 首次加载项目级 MCP 时需在会话里批准；未信任的目录会跳过全部 MCP"),
        "kimi" => Some("只有新版 Kimi Code 读项目级 .kimi-code/mcp.json，首次启动需选择 Trust and continue"),
        "pi" => Some("Pi 只在授予项目信任后读取 .pi/mcp.json"),
        _ => None,
    }
}

/// 没有项目级 MCP 文件的 Agent，选项目范围时说明原因。
/// Qoder CN 的 qoderclicn 与 qodercli 都读项目里的 `.qoder/settings.json`
/// （magpie `project_mcp.go` 核对过两个包的 1.1.69 版本），两家共用一个文件，
/// 同一个条目只能由 Qoder 这一行写，避免两条记录争同一个文件。
pub fn project_unsupported_reason(agent: &str) -> Option<&'static str> {
    match agent {
        "workbuddy" => Some("WorkBuddy 没有项目级 MCP 配置文件，只能全局生效"),
        "qoder-cn" => Some("Qoder CN 读项目里的 .qoder/settings.json，与 Qoder 共用：项目范围请勾选 Qoder"),
        _ if !is_supported_agent(agent) => Some("该 Agent 暂不支持项目级 MCP"),
        _ => None,
    }
}

pub fn normalize_project_dir(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches(['/', '\\']);
    if trimmed.len() == 2 && trimmed.ends_with(':') {
        format!("{trimmed}/")
    } else {
        trimmed.replace('\\', "/")
    }
}

/// 各 Agent 读项目级 MCP 的文件。新增四家按官方文档：Qwen Code `.qwen/settings.json`、
/// Kimi Code `.kimi-code/mcp.json`、Pi `.pi/mcp.json`、Antigravity `.agents/mcp_config.json`。
/// WorkBuddy 与 Qoder CN 见 [`project_unsupported_reason`]。
pub fn project_config_path(agent: &str, project_dir: &str) -> Option<std::path::PathBuf> {
    let norm = normalize_project_dir(project_dir);
    if norm.is_empty() {
        return None;
    }
    let root = std::path::PathBuf::from(norm);
    Some(match agent {
        "claude-code" => root.join(".mcp.json"),
        "codex" => root.join(".codex").join("config.toml"),
        "gemini" => root.join(".gemini").join("settings.json"),
        "opencode" => root.join("opencode.json"),
        "zcode" => root.join(".zcode").join("config.json"),
        "qoder" => root.join(".qoder").join("settings.json"),
        "qwen" => root.join(".qwen").join("settings.json"),
        "kimi" => root.join(".kimi-code").join("mcp.json"),
        "pi" => root.join(".pi").join("mcp.json"),
        "antigravity" => root.join(".agents").join("mcp_config.json"),
        _ => return None,
    })
}

pub fn project_key(project_dir: &str) -> String {
    let canonical = normalize_project_dir(project_dir).to_ascii_lowercase();
    let digest = Sha256::digest(canonical.as_bytes());
    digest.iter().take(5).map(|b| format!("{b:02x}")).collect()
}

pub fn build_hub_record(agent: &str, port: u16, project_dir: Option<&str>) -> McpServerRecord {
    let suffix = match project_dir.map(normalize_project_dir).filter(|s| !s.is_empty()) {
        Some(dir) => format!("{agent}~{}", project_key(&dir)),
        None => agent.to_string(),
    };
    McpServerRecord {
        name: super::types::MCP_HUB_ENTRY_NAME.to_string(),
        transport: McpTransport::Http,
        command: String::new(),
        args: Vec::new(),
        cwd: String::new(),
        env: BTreeMap::new(),
        url: format!("http://127.0.0.1:{port}/mcp/jolu/hub/{suffix}"),
        headers: BTreeMap::new(),
        enabled: true,
        note: "Jolu 网关汇聚 MCP 入口".into(),
        source: "hub".into(),
        updated_ms: 0,
        disabled_tools: Vec::new(),
        hub_mode: "auto".into(),
        cached_tools: Vec::new(),
        tools_probed_ms: None,
    }
}

pub fn hub_tool_name(server: &str, tool: &str) -> String {
    let sanitize = |s: &str| -> String {
        let mut out = String::with_capacity(s.len());
        for ch in s.chars() {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                out.push(ch);
            } else {
                out.push('_');
            }
        }
        out
    };
    let candidate = format!("{}__{}", sanitize(server), sanitize(tool));
    if candidate.len() <= 64 {
        return candidate;
    }
    let digest = Sha256::digest(format!("{server}\0{tool}").as_bytes());
    let tag: String = digest.iter().take(4).map(|b| format!("{b:02x}")).collect();
    let mut prefix: String = candidate.chars().take(55).collect();
    while prefix.ends_with('_') {
        prefix.pop();
    }
    format!("{prefix}_{tag}")
}

pub fn is_supported_agent(agent: &str) -> bool {
    MCP_AGENTS.contains(&agent)
}

pub fn agent_meta_list(path_of: &impl Fn(&str) -> Option<std::path::PathBuf>) -> Vec<McpAgentMeta> {
    MCP_AGENTS
        .iter()
        .map(|agent| {
            let path = path_of(agent);
            let config_present = path.as_deref().is_some_and(crate::steady::exists);
            let config_path = path
                .as_deref()
                .map(crate::gateway::wiring_diff::display_path)
                .unwrap_or_default();
            McpAgentMeta {
                id: (*agent).to_string(),
                label: agent_label(agent).to_string(),
                config_path,
                config_present,
                supports_env_refs: supports_env_refs(agent),
                supports_sse: supports_sse(agent),
                supports_direct_tool_disable: supports_direct_tool_disable(agent),
                note: install_note(agent).map(str::to_string),
                project_approval_note: project_approval_note(agent).map(str::to_string),
                supports_project: project_unsupported_reason(agent).is_none(),
                project_note: project_unsupported_reason(agent).map(str::to_string),
                native_tool_search: super::on_demand::native_tool_search(agent),
            }
        })
        .collect()
}

pub fn is_valid_var_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else { return false };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn extract_env_refs(text: &str) -> Vec<String> {
    let mut vars = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len() {
        if bytes[i] == b'$' && bytes[i + 1] == b'{' {
            if let Some(rel_end) = text[i + 2..].find('}') {
                let candidate = &text[i + 2..i + 2 + rel_end];
                if is_valid_var_name(candidate) {
                    vars.push(candidate.to_string());
                }
                i = i + 2 + rel_end + 1;
                continue;
            }
        }
        i += 1;
    }
    vars
}

pub fn normalize_opencode_refs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("{env:") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 5..];
        if let Some(end) = after.find('}') {
            let var = &after[..end];
            if is_valid_var_name(var) {
                out.push_str("${");
                out.push_str(var);
                out.push('}');
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str("{env:");
        rest = after;
    }
    out.push_str(rest);
    out
}

fn to_opencode_refs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("${") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 2..];
        if let Some(end) = after.find('}') {
            let var = &after[..end];
            if is_valid_var_name(var) {
                out.push_str("{env:");
                out.push_str(var);
                out.push('}');
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str("${");
        rest = after;
    }
    out.push_str(rest);
    out
}

fn parse_pure_env_ref(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    let inner = trimmed.strip_prefix("${")?.strip_suffix('}')?;
    is_valid_var_name(inner).then_some(inner)
}

fn parse_bearer_env_ref(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    let rest = trimmed
        .strip_prefix("Bearer ")
        .or_else(|| trimmed.strip_prefix("bearer "))?;
    parse_pure_env_ref(rest)
}

pub fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    ["key", "token", "secret", "password", "passwd", "auth", "credential", "cookie", "session"]
        .iter()
        .any(|needle| lower.contains(needle))
}

pub fn looks_like_plaintext_secret(key: &str, value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    let refs = extract_env_refs(trimmed);
    if !refs.is_empty() {
        let stripped = remove_env_refs(trimmed);
        let cleaned = stripped
            .trim()
            .strip_prefix("Bearer")
            .or_else(|| stripped.trim().strip_prefix("bearer"))
            .or_else(|| stripped.trim().strip_prefix("Basic"))
            .unwrap_or(&stripped)
            .trim();
        return !cleaned.is_empty() && looks_like_raw_token(cleaned);
    }
    if is_secret_key(key) {
        return true;
    }
    looks_like_raw_token(trimmed)
}

fn remove_env_refs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("${") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 2..];
        if let Some(end) = after.find('}') {
            let var = &after[..end];
            if is_valid_var_name(var) {
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str("${");
        rest = after;
    }
    out.push_str(rest);
    out
}

fn looks_like_raw_token(value: &str) -> bool {
    if !crate::gateway::mask::sensitive_spans(value, &["APIKEY", "PRIVATEKEY", "TOKEN"]).is_empty() {
        return true;
    }
    let lower = value.to_ascii_lowercase();
    lower.starts_with("sk-")
        || lower.starts_with("ghp_")
        || lower.starts_with("gho_")
        || lower.starts_with("github_pat_")
        || lower.starts_with("xox")
        || lower.starts_with("bearer ")
        || lower.starts_with("aiza")
        || lower.starts_with("ctx7sk-")
}

pub fn server_uses_env_refs(server: &McpServerRecord) -> bool {
    server.env.values().any(|v| !extract_env_refs(v).is_empty())
        || server.headers.values().any(|v| !extract_env_refs(v).is_empty())
        || server.args.iter().any(|v| !extract_env_refs(v).is_empty())
        || !extract_env_refs(&server.url).is_empty()
}

pub fn validate_server_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("MCP 名称不能为空".into());
    }
    if trimmed.len() > 64 {
        return Err("MCP 名称不能超过 64 个字符".into());
    }
    let mut chars = trimmed.chars();
    let first = chars.next().unwrap();
    if !first.is_ascii_alphanumeric() {
        return Err("MCP 名称需以字母或数字开头".into());
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return Err("MCP 名称仅支持字母、数字、-、_ 和 .".into());
    }
    Ok(trimmed.to_string())
}

pub fn validate_server_input(input: &McpServerInput) -> Result<McpServerRecord, String> {
    let name = validate_server_name(&input.name)?;
    let command = input.command.trim().to_string();
    let url = input.url.trim().to_string();
    let cwd = input.cwd.trim().to_string();
    let note = input.note.trim().to_string();
    let args: Vec<String> = input
        .args
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    match input.transport {
        McpTransport::Stdio => {
            if command.is_empty() {
                return Err("本地命令（stdio）必须填写启动命令".into());
            }
        }
        McpTransport::Http | McpTransport::Sse => {
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err("远程服务地址必须以 http:// 或 https:// 开头".into());
            }
        }
    }

    let mut env = BTreeMap::new();
    for (raw_k, raw_v) in &input.env {
        let k = raw_k.trim();
        if k.is_empty() {
            continue;
        }
        let v = raw_v.trim();
        if looks_like_plaintext_secret(k, v) {
            return Err(format!(
                "环境变量「{k}」包含明文密钥，请改用 ${{{}}} 环境变量引用",
                suggested_var_name(k)
            ));
        }
        env.insert(k.to_string(), v.to_string());
    }

    let mut headers = BTreeMap::new();
    for (raw_k, raw_v) in &input.headers {
        let k = raw_k.trim();
        if k.is_empty() {
            continue;
        }
        let v = raw_v.trim();
        if looks_like_plaintext_secret(k, v) {
            return Err(format!(
                "请求头「{k}」包含明文密钥，请改用 ${{{}}} 环境变量引用",
                suggested_var_name(k)
            ));
        }
        headers.insert(k.to_string(), v.to_string());
    }

    let hub_mode = match input.hub_mode.trim().to_ascii_lowercase().as_str() {
        "direct" => "direct".to_string(),
        _ => "auto".to_string(),
    };
    let mut disabled_tools: Vec<String> = input
        .disabled_tools
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    disabled_tools.sort();
    disabled_tools.dedup();

    Ok(McpServerRecord {
        name,
        transport: input.transport,
        command,
        args,
        cwd,
        env,
        url,
        headers,
        enabled: input.enabled,
        note,
        source: "jolu".into(),
        updated_ms: chrono::Utc::now().timestamp_millis(),
        disabled_tools,
        hub_mode,
        cached_tools: Vec::new(),
        tools_probed_ms: None,
    })
}

pub fn suggested_var_name(key: &str) -> String {
    let mut out = String::new();
    for ch in key.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() || trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("MCP_{trimmed}")
    } else if trimmed == "AUTHORIZATION" {
        "MCP_API_KEY".to_string()
    } else {
        trimmed
    }
}

pub fn check_agent_compatibility(agent: &str, server: &McpServerRecord) -> Result<(), String> {
    if !is_supported_agent(agent) {
        return Err(format!("{agent} 不在已验证 Agent 范围内"));
    }
    if server.transport == McpTransport::Sse && !supports_sse(agent) {
        return Err(format!("{} 不支持 SSE 传输方式", agent_label(agent)));
    }
    if server_uses_env_refs(server) && !supports_env_refs(agent) {
        return Err(format!(
            "{} 的配置文件不支持环境变量引用，为防写入明文已禁止下发",
            agent_label(agent)
        ));
    }
    // Pi 的 server 名只认字母、数字、_ 和 -，其余条目会被它跳过（pi-mono docs/mcp.md）
    if agent == "pi" && !server.name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')) {
        return Err("Pi 的 MCP 名称只能包含字母、数字、_ 和 -".into());
    }
    Ok(())
}

pub fn format_entry_value(agent: &str, server: &McpServerRecord) -> Result<Value, String> {
    check_agent_compatibility(agent, server)?;
    match agent {
        "codex" => Ok(format_codex_value(server)),
        "opencode" => Ok(format_opencode_value(server)),
        // Qwen Code 是 Gemini CLI 的分支，条目形状相同：httpUrl / url(SSE) / excludeTools
        "gemini" | "qwen" => Ok(format_gemini_value(server)),
        "claude-code" | "zcode" | "workbuddy" => Ok(format_typed_json_value(server, true)),
        "qoder" | "qoder-cn" => Ok(format_typed_json_value(server, false)),
        "kimi" => Ok(format_kimi_value(server)),
        "pi" => Ok(format_pi_value(server)),
        "antigravity" => Ok(format_antigravity_value(server)),
        _ => Err(format!("不支持的 Agent：{agent}")),
    }
}

fn insert_stdio_fields(obj: &mut Map<String, Value>, server: &McpServerRecord) {
    obj.insert("command".into(), Value::String(server.command.clone()));
    obj.insert("args".into(), string_list_value(&server.args));
    if !server.cwd.is_empty() {
        obj.insert("cwd".into(), Value::String(server.cwd.clone()));
    }
    if !server.env.is_empty() {
        obj.insert("env".into(), string_map_value(&server.env));
    }
}

fn insert_headers(obj: &mut Map<String, Value>, server: &McpServerRecord) {
    if !server.headers.is_empty() {
        obj.insert("headers".into(), string_map_value(&server.headers));
    }
}

/// Kimi Code（kimi-code docs/en/customization/mcp.md）：有 url 没有 transport 就是 HTTP，
/// SSE 必须写 `transport: "sse"`；旧版 kimi-cli 读同样的形状。
fn format_kimi_value(server: &McpServerRecord) -> Value {
    let mut obj = Map::new();
    match server.transport {
        McpTransport::Stdio => insert_stdio_fields(&mut obj, server),
        McpTransport::Http | McpTransport::Sse => {
            if server.transport == McpTransport::Sse {
                obj.insert("transport".into(), Value::String("sse".into()));
            }
            obj.insert("url".into(), Value::String(server.url.clone()));
            insert_headers(&mut obj, server);
        }
    }
    if !server.disabled_tools.is_empty() {
        obj.insert("disabledTools".into(), string_list_value(&server.disabled_tools));
    }
    Value::Object(obj)
}

/// Pi 自带的 MCP（pi-mono docs/mcp.md）：`type` 可省，command 走 stdio、url 走
/// Streamable HTTP；屏蔽单个工具用 `toolExposure.<tool> = "hidden"`。
fn format_pi_value(server: &McpServerRecord) -> Value {
    let mut obj = Map::new();
    match server.transport {
        McpTransport::Stdio => insert_stdio_fields(&mut obj, server),
        McpTransport::Http | McpTransport::Sse => {
            obj.insert("url".into(), Value::String(server.url.clone()));
            insert_headers(&mut obj, server);
        }
    }
    if !server.disabled_tools.is_empty() {
        let hidden: Map<String, Value> = server
            .disabled_tools
            .iter()
            .map(|tool| (tool.clone(), Value::String("hidden".into())))
            .collect();
        obj.insert("toolExposure".into(), Value::Object(hidden));
    }
    Value::Object(obj)
}

/// Antigravity 的 mcp_config.json（antigravity.google/docs/mcp）：远程地址写 `serverUrl`，
/// 屏蔽单个工具用 `disabledTools`。
fn format_antigravity_value(server: &McpServerRecord) -> Value {
    let mut obj = Map::new();
    match server.transport {
        McpTransport::Stdio => insert_stdio_fields(&mut obj, server),
        McpTransport::Http | McpTransport::Sse => {
            obj.insert("serverUrl".into(), Value::String(server.url.clone()));
            insert_headers(&mut obj, server);
        }
    }
    if !server.disabled_tools.is_empty() {
        obj.insert("disabledTools".into(), string_list_value(&server.disabled_tools));
    }
    Value::Object(obj)
}

fn format_typed_json_value(server: &McpServerRecord, include_stdio_type: bool) -> Value {
    let mut obj = Map::new();
    match server.transport {
        McpTransport::Stdio => {
            if include_stdio_type {
                obj.insert("type".into(), Value::String("stdio".into()));
            }
            obj.insert("command".into(), Value::String(server.command.clone()));
            obj.insert("args".into(), Value::Array(server.args.iter().cloned().map(Value::String).collect()));
            if !server.cwd.is_empty() {
                obj.insert("cwd".into(), Value::String(server.cwd.clone()));
            }
            if !server.env.is_empty() {
                obj.insert("env".into(), string_map_value(&server.env));
            }
        }
        McpTransport::Http | McpTransport::Sse => {
            obj.insert("type".into(), Value::String(server.transport.as_str().into()));
            obj.insert("url".into(), Value::String(server.url.clone()));
            if !server.headers.is_empty() {
                obj.insert("headers".into(), string_map_value(&server.headers));
            }
        }
    }
    Value::Object(obj)
}

fn format_gemini_value(server: &McpServerRecord) -> Value {
    let mut obj = Map::new();
    match server.transport {
        McpTransport::Stdio => {
            obj.insert("command".into(), Value::String(server.command.clone()));
            obj.insert("args".into(), Value::Array(server.args.iter().cloned().map(Value::String).collect()));
            if !server.cwd.is_empty() {
                obj.insert("cwd".into(), Value::String(server.cwd.clone()));
            }
            if !server.env.is_empty() {
                obj.insert("env".into(), string_map_value(&server.env));
            }
        }
        McpTransport::Http => {
            obj.insert("httpUrl".into(), Value::String(server.url.clone()));
            if !server.headers.is_empty() {
                obj.insert("headers".into(), string_map_value(&server.headers));
            }
        }
        McpTransport::Sse => {
            obj.insert("url".into(), Value::String(server.url.clone()));
            if !server.headers.is_empty() {
                obj.insert("headers".into(), string_map_value(&server.headers));
            }
        }
    }
    if !server.disabled_tools.is_empty() {
        obj.insert(
            "excludeTools".into(),
            Value::Array(server.disabled_tools.iter().cloned().map(Value::String).collect()),
        );
    }
    Value::Object(obj)
}

fn format_opencode_value(server: &McpServerRecord) -> Value {
    let mut obj = Map::new();
    match server.transport {
        McpTransport::Stdio => {
            let mut cmd = vec![Value::String(server.command.clone())];
            cmd.extend(server.args.iter().map(|a| Value::String(to_opencode_refs(a))));
            obj.insert("type".into(), Value::String("local".into()));
            obj.insert("command".into(), Value::Array(cmd));
            if !server.env.is_empty() {
                let mut env_obj = Map::new();
                for (k, v) in &server.env {
                    env_obj.insert(k.clone(), Value::String(to_opencode_refs(v)));
                }
                obj.insert("environment".into(), Value::Object(env_obj));
            }
            obj.insert("enabled".into(), Value::Bool(true));
        }
        McpTransport::Http | McpTransport::Sse => {
            obj.insert("type".into(), Value::String("remote".into()));
            obj.insert("url".into(), Value::String(to_opencode_refs(&server.url)));
            if !server.headers.is_empty() {
                let mut hdr_obj = Map::new();
                for (k, v) in &server.headers {
                    hdr_obj.insert(k.clone(), Value::String(to_opencode_refs(v)));
                }
                obj.insert("headers".into(), Value::Object(hdr_obj));
            }
            obj.insert("enabled".into(), Value::Bool(true));
        }
    }
    Value::Object(obj)
}

fn format_codex_value(server: &McpServerRecord) -> Value {
    let mut obj = Map::new();
    match server.transport {
        McpTransport::Stdio => {
            obj.insert("command".into(), Value::String(server.command.clone()));
            obj.insert("args".into(), Value::Array(server.args.iter().cloned().map(Value::String).collect()));
            if !server.cwd.is_empty() {
                obj.insert("cwd".into(), Value::String(server.cwd.clone()));
            }
            let mut env_vars = Vec::new();
            let mut static_env = Map::new();
            for (k, v) in &server.env {
                if parse_pure_env_ref(v) == Some(k.as_str()) {
                    env_vars.push(Value::String(k.clone()));
                } else {
                    static_env.insert(k.clone(), Value::String(v.clone()));
                }
            }
            if !env_vars.is_empty() {
                obj.insert("env_vars".into(), Value::Array(env_vars));
            }
            if !static_env.is_empty() {
                obj.insert("env".into(), Value::Object(static_env));
            }
        }
        McpTransport::Http | McpTransport::Sse => {
            obj.insert("url".into(), Value::String(server.url.clone()));
            let mut env_http_headers = Map::new();
            let mut http_headers = Map::new();
            for (k, v) in &server.headers {
                if k.eq_ignore_ascii_case("authorization") {
                    if let Some(var) = parse_bearer_env_ref(v) {
                        obj.insert("bearer_token_env_var".into(), Value::String(var.to_string()));
                        continue;
                    }
                }
                if let Some(var) = parse_pure_env_ref(v) {
                    env_http_headers.insert(k.clone(), Value::String(var.to_string()));
                } else {
                    http_headers.insert(k.clone(), Value::String(v.clone()));
                }
            }
            if !env_http_headers.is_empty() {
                obj.insert("env_http_headers".into(), Value::Object(env_http_headers));
            }
            if !http_headers.is_empty() {
                obj.insert("http_headers".into(), Value::Object(http_headers));
            }
        }
    }
    if !server.disabled_tools.is_empty() {
        obj.insert(
            "disabled_tools".into(),
            Value::Array(server.disabled_tools.iter().cloned().map(Value::String).collect()),
        );
    }
    Value::Object(obj)
}

fn string_list_value(items: &[String]) -> Value {
    Value::Array(items.iter().cloned().map(Value::String).collect())
}

fn string_map_value(map: &BTreeMap<String, String>) -> Value {
    let mut out = Map::new();
    for (k, v) in map {
        out.insert(k.clone(), Value::String(v.clone()));
    }
    Value::Object(out)
}

fn canonicalize_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted = Map::new();
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for key in keys {
                sorted.insert(key.clone(), canonicalize_value(&map[key]));
            }
            Value::Object(sorted)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalize_value).collect()),
        other => other.clone(),
    }
}

pub fn entry_hash_from_value(value: &Value) -> String {
    let text = serde_json::to_string(&canonicalize_value(value)).unwrap_or_default();
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn entry_hash_for_server(agent: &str, server: &McpServerRecord) -> Result<String, String> {
    let value = format_entry_value(agent, server)?;
    Ok(entry_hash_from_value(&value))
}

pub fn render_file_upsert(path: &Path, existing_text: Option<&str>, agent: &str, server: &McpServerRecord) -> Result<String, String> {
    let key = agent_key(agent).ok_or_else(|| format!("{agent} 暂不支持 MCP 配置"))?;
    let entry_val = format_entry_value(agent, server)?;
    let text = existing_text.unwrap_or("");
    if agent == "codex" {
        return render_toml_upsert(path, text, key, &server.name, &entry_val);
    }
    let mut root = agents::parse_lenient_json_or_empty(text, path)?;
    agents::object_at_mut(&mut root, key, path)?.insert(server.name.clone(), entry_val);
    if agent == "opencode" {
        sync_opencode_disabled_tools(&mut root, &server.name, &server.disabled_tools);
    }
    let mut pretty = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    pretty.push('\n');
    Ok(pretty)
}

fn sync_opencode_disabled_tools(root: &mut Value, server_name: &str, disabled_tools: &[String]) {
    let prefix = format!("{server_name}_");
    if let Some(tools) = root.get_mut("tools").and_then(Value::as_object_mut) {
        tools.retain(|k, v| !(k.starts_with(&prefix) && v.as_bool() == Some(false)));
    }
    if !disabled_tools.is_empty() {
        if let Some(obj) = root.as_object_mut() {
            let tools = obj
                .entry("tools".to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            if let Some(map) = tools.as_object_mut() {
                for tool in disabled_tools {
                    map.insert(format!("{prefix}{tool}"), Value::Bool(false));
                }
            }
        }
    } else if root
        .get("tools")
        .and_then(Value::as_object)
        .is_some_and(Map::is_empty)
    {
        if let Some(obj) = root.as_object_mut() {
            obj.remove("tools");
        }
    }
}

pub fn render_file_remove(path: &Path, existing_text: Option<&str>, agent: &str, name: &str) -> Result<Option<String>, String> {
    let Some(text) = existing_text else { return Ok(None) };
    let key = agent_key(agent).ok_or_else(|| format!("{agent} 暂不支持 MCP 配置"))?;
    if agent == "codex" {
        let mut doc = text
            .parse::<toml_edit::DocumentMut>()
            .map_err(|e| format!("{} 格式无效：{e}", path.display()))?;
        let removed = doc
            .get_mut(key)
            .and_then(|item| item.as_table_mut())
            .is_some_and(|table| table.remove(name).is_some());
        return Ok(removed.then(|| doc.to_string()));
    }
    let mut root = agents::parse_lenient_json(text, path)?;
    if agents::object_at(&root, key).is_none_or(|object| !object.contains_key(name)) {
        return Ok(None);
    }
    agents::object_at_mut(&mut root, key, path)?.remove(name);
    if agent == "opencode" {
        sync_opencode_disabled_tools(&mut root, name, &[]);
    }
    let segments: Vec<&str> = key.split('.').collect();
    for depth in (1..=segments.len()).rev() {
        let (parent, last) = (segments[..depth - 1].join("."), segments[depth - 1]);
        let holder = if parent.is_empty() {
            root.as_object_mut()
        } else {
            agents::object_at_mut(&mut root, &parent, path).ok()
        };
        let Some(holder) = holder else { break };
        if holder.get(last).and_then(|v| v.as_object()).is_some_and(|o| o.is_empty()) {
            holder.remove(last);
        } else {
            break;
        }
    }
    let mut pretty = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    pretty.push('\n');
    Ok(Some(pretty))
}

fn render_toml_upsert(path: &Path, text: &str, key: &str, name: &str, entry_val: &Value) -> Result<String, String> {
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| format!("{} 格式无效：{e}", path.display()))?;
    if !doc.contains_key(key) {
        doc[key] = toml_edit::Item::Table(toml_edit::Table::new());
    }
    let table = doc[key]
        .as_table_mut()
        .ok_or_else(|| format!("{} 的 [{key}] 不是表", path.display()))?;
    let mut sub = toml_edit::Table::new();
    if let Some(obj) = entry_val.as_object() {
        for (field, val) in obj {
            match val {
                Value::String(s) => {
                    sub[field.as_str()] = toml_edit::value(s.clone());
                }
                Value::Bool(b) => {
                    sub[field.as_str()] = toml_edit::value(*b);
                }
                Value::Array(arr) => {
                    let mut out = toml_edit::Array::new();
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            out.push(s.to_string());
                        }
                    }
                    sub[field.as_str()] = toml_edit::value(out);
                }
                Value::Object(nested) => {
                    let mut inline = toml_edit::InlineTable::new();
                    for (nk, nv) in nested {
                        if let Some(s) = nv.as_str() {
                            inline.insert(nk, toml_edit::Value::from(s));
                        }
                    }
                    sub[field.as_str()] = toml_edit::value(inline);
                }
                _ => {}
            }
        }
    }
    table.insert(name, toml_edit::Item::Table(sub));
    Ok(doc.to_string())
}

pub fn default_config_path(agent: &str) -> Option<std::path::PathBuf> {
    mcp_config_path(agent)
}
