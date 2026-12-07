use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::gateway::wiring_diff::FileDiff;

pub const MCP_AGENTS: &[&str] = &[
    "claude-code",
    "codex",
    "gemini",
    "opencode",
    "zcode",
    "qoder",
    "qoder-cn",
    "workbuddy",
    "qwen",
    "kimi",
    "pi",
    "antigravity",
];

pub const MCP_HUB_ENTRY_NAME: &str = "jolu-hub";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpTransport {
    Stdio,
    Http,
    Sse,
}

impl McpTransport {
    pub fn as_str(self) -> &'static str {
        match self {
            McpTransport::Stdio => "stdio",
            McpTransport::Http => "http",
            McpTransport::Sse => "sse",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "stdio" => Ok(McpTransport::Stdio),
            "http" => Ok(McpTransport::Http),
            "sse" => Ok(McpTransport::Sse),
            other => Err(format!("不支持的 MCP 传输方式：{other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpToolInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerRecord {
    pub name: String,
    pub transport: McpTransport,
    pub command: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: BTreeMap<String, String>,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub enabled: bool,
    pub note: String,
    pub source: String,
    pub updated_ms: i64,
    #[serde(default)]
    pub disabled_tools: Vec<String>,
    #[serde(default = "default_hub_mode")]
    pub hub_mode: String,
    #[serde(default)]
    pub cached_tools: Vec<McpToolInfo>,
    #[serde(default)]
    pub tools_probed_ms: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct McpServerInput {
    pub name: String,
    pub transport: McpTransport,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub targets: Vec<String>,
    #[serde(default)]
    pub force_agents: Vec<String>,
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default)]
    pub project_dirs: Vec<String>,
    #[serde(default = "default_hub_mode")]
    pub hub_mode: String,
    #[serde(default)]
    pub disabled_tools: Vec<String>,
}

fn default_true() -> bool {
    true
}

fn default_scope() -> String {
    "global".into()
}

fn default_hub_mode() -> String {
    "auto".into()
}

#[derive(Debug, Clone, Serialize)]
pub struct McpAgentMeta {
    pub id: String,
    pub label: String,
    pub config_path: String,
    pub config_present: bool,
    pub supports_env_refs: bool,
    pub supports_sse: bool,
    pub supports_direct_tool_disable: bool,
    pub note: Option<String>,
    pub project_approval_note: Option<String>,
    /// 有没有项目级 MCP 文件；没有时 `project_note` 说明原因
    pub supports_project: bool,
    pub project_note: Option<String>,
    /// Agent 自己会按需搜索 MCP 工具：汇聚时始终给完整列表，不走 find_tools / call_tool
    pub native_tool_search: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpTargetView {
    pub agent: String,
    pub selected: bool,
    pub status: String,
    pub detail: Option<String>,
    pub path: String,
    pub env_ref_blocked: bool,
    pub transport_blocked: bool,
    pub via_hub: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpServerView {
    #[serde(flatten)]
    pub server: McpServerRecord,
    pub builtin: bool,
    pub uses_env_refs: bool,
    pub scope: String,
    pub project_dirs: Vec<String>,
    pub effective_mode: String,
    pub targets: Vec<McpTargetView>,
    pub synced_count: usize,
    pub attention_count: usize,
    pub runtime_running: bool,
    pub runtime_calls_today: u64,
    pub runtime_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpProjectEntry {
    pub path: String,
    pub name: String,
    pub source: String,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpHubAgentStatus {
    pub agent: String,
    pub label: String,
    pub enabled: bool,
    pub state: String,
    pub detail: Option<String>,
    pub path: String,
    /// 全局汇聚给这个 Agent 的工具数（按已知工具清单估算，已去掉屏蔽项）
    pub tool_count: usize,
    /// all = 完整列表；on_demand = 只给 find_tools / call_tool；native = Agent 自己搜索
    pub discovery: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpProcessStatus {
    pub server: String,
    pub transport: McpTransport,
    pub running: bool,
    pub pid: Option<u32>,
    pub tool_count: usize,
    pub calls_today: u64,
    pub last_used_ms: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpHubState {
    pub enabled: bool,
    pub gateway_running: bool,
    pub gateway_port: u16,
    pub lan_shared: bool,
    pub hub_url_template: String,
    pub connected_agents: usize,
    pub running_processes: usize,
    /// 工具数超过这个值时，不会自己搜索工具的 Agent 改用按需发现
    pub on_demand_threshold: usize,
    pub agents: Vec<McpHubAgentStatus>,
    pub processes: Vec<McpProcessStatus>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpHubConfig {
    pub enabled: bool,
    pub gateway_running: bool,
    pub gateway_port: u16,
    pub lan_shared: bool,
    pub hub_agents: Vec<String>,
}

impl Default for McpHubConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            gateway_running: false,
            gateway_port: 12731,
            lan_shared: false,
            hub_agents: MCP_AGENTS.iter().map(|s| (*s).to_string()).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct McpOverview {
    pub servers: Vec<McpServerView>,
    pub agents: Vec<McpAgentMeta>,
    pub projects: Vec<McpProjectEntry>,
    pub hub: McpHubState,
    pub backup_dir: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpAgentDiff {
    pub agent: String,
    pub action: String,
    pub reason: Option<String>,
    pub diff: Option<FileDiff>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpDiffPlan {
    pub server_name: String,
    pub changes: Vec<McpAgentDiff>,
    pub skipped: Vec<McpAgentDiff>,
    pub write_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpAgentOutcome {
    pub agent: String,
    pub status: String,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpSyncOutcome {
    pub server: McpServerView,
    pub outcomes: Vec<McpAgentOutcome>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpHubOutcome {
    pub hub: McpHubState,
    pub outcomes: Vec<McpAgentOutcome>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpImportSource {
    pub agent: String,
    pub path: String,
    pub ownership: String,
    pub scope: String,
    pub project_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpImportCandidate {
    pub id: String,
    pub name: String,
    pub transport: McpTransport,
    pub command: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub url: String,
    pub env_refs: BTreeMap<String, String>,
    pub header_refs: BTreeMap<String, String>,
    pub plaintext_env_keys: Vec<String>,
    pub plaintext_header_keys: Vec<String>,
    pub sources: Vec<McpImportSource>,
    pub status: String,
    pub conflict_reason: Option<String>,
    pub already_in_library: bool,
    pub scope: String,
    pub project_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpImportPreview {
    pub candidates: Vec<McpImportCandidate>,
    pub failures: Vec<(String, String)>,
    pub scanned_agents: usize,
}

#[derive(Debug, Clone, Deserialize)]
pub struct McpImportChoice {
    pub candidate_id: String,
    pub target_name: Option<String>,
    #[serde(default)]
    pub convert_secrets_to_env_refs: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpImportOutcome {
    pub imported: Vec<String>,
    pub skipped: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpProbeOutcome {
    pub server: String,
    pub tools: Vec<McpToolInfo>,
    pub probed_ms: i64,
}
