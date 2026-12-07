import { invoke } from "@tauri-apps/api/core"
import { isTauri } from "./api"
import {
  demoMcpDelete,
  demoMcpHubPreview,
  demoMcpHubSet,
  demoMcpImportApply,
  demoMcpImportScan,
  demoMcpOverview,
  demoMcpPreviewDiff,
  demoMcpProbeTools,
  demoMcpResolveTarget,
  demoMcpRestartProcess,
  demoMcpSave,
  demoMcpSaveProjects,
  demoMcpSetEnabled,
  demoMcpStartGateway,
} from "@/mock/mcp"

export type McpTransport = "stdio" | "http" | "sse"
export type McpScope = "global" | "project"
export type McpHubMode = "auto" | "direct"

export interface McpDiffLineDto {
  op: "+" | "-" | " " | "…"
  text: string
}

export interface McpFileDiffDto {
  path: string
  existed: boolean
  keys: number
  lines: McpDiffLineDto[]
}

export interface McpToolInfoDto {
  name: string
  description: string
  input_schema?: unknown
}

export interface McpAgentMetaDto {
  id: string
  label: string
  config_path: string
  config_present: boolean
  supports_env_refs: boolean
  supports_sse: boolean
  supports_direct_tool_disable: boolean
  note: string | null
  project_approval_note: string | null
  /** 有没有项目级 MCP 文件；没有时 project_note 说明原因 */
  supports_project: boolean
  project_note: string | null
  /** Agent 自己会按需搜索 MCP 工具，汇聚时始终拿完整列表 */
  native_tool_search: boolean
}

/** 汇聚给 Agent 的工具怎么出现：完整列表 / 只给 find_tools + call_tool / Agent 自己搜索 */
export type McpDiscoveryMode = "all" | "on_demand" | "native"

export interface McpTargetViewDto {
  agent: string
  selected: boolean
  status:
    | "synced"
    | "pending"
    | "pending_remove"
    | "user_modified"
    | "foreign_conflict"
    | "incompatible"
    | "disabled_preserved"
    | "unselected"
    | "hub_offline"
    | "error"
  detail: string | null
  path: string
  env_ref_blocked: boolean
  transport_blocked: boolean
  via_hub: boolean
}

export interface McpServerViewDto {
  name: string
  transport: McpTransport
  command: string
  args: string[]
  cwd: string
  env: Record<string, string>
  url: string
  headers: Record<string, string>
  enabled: boolean
  note: string
  source: string
  updated_ms: number
  disabled_tools: string[]
  hub_mode: McpHubMode
  cached_tools: McpToolInfoDto[]
  tools_probed_ms: number | null
  builtin: boolean
  uses_env_refs: boolean
  scope: McpScope
  project_dirs: string[]
  effective_mode: "hub" | "direct"
  targets: McpTargetViewDto[]
  synced_count: number
  attention_count: number
  runtime_running: boolean
  runtime_calls_today: number
  runtime_error: string | null
}

export interface McpProjectEntryDto {
  path: string
  name: string
  source: string
  exists: boolean
}

export interface McpHubAgentStatusDto {
  agent: string
  label: string
  enabled: boolean
  state: "connected" | "gateway_offline" | "foreign_conflict" | "direct_only" | "needs_approval" | "pending" | "disabled" | "error"
  detail: string | null
  path: string
  /** 全局汇聚给它的工具数（按已知工具清单估算，已去掉屏蔽项） */
  tool_count: number
  discovery: McpDiscoveryMode
}

export interface McpProcessStatusDto {
  server: string
  transport: McpTransport
  running: boolean
  pid: number | null
  tool_count: number
  calls_today: number
  last_used_ms: number | null
  last_error: string | null
}

export interface McpHubStateDto {
  enabled: boolean
  gateway_running: boolean
  gateway_port: number
  lan_shared: boolean
  hub_url_template: string
  connected_agents: number
  running_processes: number
  /** 工具数超过它时，不会自己搜索工具的 Agent 改用按需发现 */
  on_demand_threshold: number
  agents: McpHubAgentStatusDto[]
  processes: McpProcessStatusDto[]
}

export interface McpOverviewDto {
  servers: McpServerViewDto[]
  agents: McpAgentMetaDto[]
  projects: McpProjectEntryDto[]
  hub: McpHubStateDto
  backup_dir: string
}

export interface McpServerInputDto {
  name: string
  transport: McpTransport
  command: string
  args: string[]
  cwd: string
  env: Record<string, string>
  url: string
  headers: Record<string, string>
  enabled: boolean
  note: string
  targets: string[]
  force_agents?: string[]
  scope: McpScope
  project_dirs: string[]
  hub_mode: McpHubMode
  disabled_tools: string[]
}

export interface McpAgentDiffDto {
  agent: string
  action: string
  reason: string | null
  diff: McpFileDiffDto | null
}

export interface McpDiffPlanDto {
  server_name: string
  changes: McpAgentDiffDto[]
  skipped: McpAgentDiffDto[]
  write_count: number
}

export interface McpAgentOutcomeDto {
  agent: string
  status: string
  message: string | null
}

export interface McpSyncOutcomeDto {
  server: McpServerViewDto
  outcomes: McpAgentOutcomeDto[]
}

export interface McpHubOutcomeDto {
  hub: McpHubStateDto
  outcomes: McpAgentOutcomeDto[]
}

export interface McpProbeOutcomeDto {
  server: string
  tools: McpToolInfoDto[]
  probed_ms: number
}

export interface McpImportSourceDto {
  agent: string
  path: string
  ownership: string
  scope: McpScope
  project_dir: string | null
}

export interface McpImportCandidateDto {
  id: string
  name: string
  transport: McpTransport
  command: string
  args: string[]
  cwd: string
  url: string
  env_refs: Record<string, string>
  header_refs: Record<string, string>
  plaintext_env_keys: string[]
  plaintext_header_keys: string[]
  sources: McpImportSourceDto[]
  status: "new" | "merged" | "exists_same" | "conflict" | "plaintext"
  conflict_reason: string | null
  already_in_library: boolean
  scope: McpScope
  project_dir: string | null
}

export interface McpImportPreviewDto {
  candidates: McpImportCandidateDto[]
  failures: [string, string][]
  scanned_agents: number
}

export interface McpImportChoiceDto {
  candidate_id: string
  target_name?: string | null
  convert_secrets_to_env_refs: boolean
}

export interface McpImportOutcomeDto {
  imported: string[]
  skipped: [string, string][]
}

export const mcpApi = {
  overview: (): Promise<McpOverviewDto> =>
    isTauri ? invoke<McpOverviewDto>("mcp_overview") : Promise.resolve(demoMcpOverview()),

  previewDiff: (input: McpServerInputDto): Promise<McpDiffPlanDto> =>
    isTauri ? invoke<McpDiffPlanDto>("mcp_preview_diff", { input }) : Promise.resolve(demoMcpPreviewDiff(input)),

  save: (input: McpServerInputDto): Promise<McpSyncOutcomeDto> =>
    isTauri ? invoke<McpSyncOutcomeDto>("mcp_save", { input }) : Promise.resolve(demoMcpSave(input)),

  setEnabled: (name: string, enabled: boolean): Promise<McpSyncOutcomeDto> =>
    isTauri ? invoke<McpSyncOutcomeDto>("mcp_set_enabled", { name, enabled }) : Promise.resolve(demoMcpSetEnabled(name, enabled)),

  remove: (name: string): Promise<McpAgentOutcomeDto[]> =>
    isTauri ? invoke<McpAgentOutcomeDto[]>("mcp_delete", { name }) : Promise.resolve(demoMcpDelete(name)),

  resolveTarget: (name: string, agent: string, action: "overwrite" | "release"): Promise<McpSyncOutcomeDto> =>
    isTauri
      ? invoke<McpSyncOutcomeDto>("mcp_resolve_target", { name, agent, action })
      : Promise.resolve(demoMcpResolveTarget(name, agent, action)),

  importScan: (): Promise<McpImportPreviewDto> =>
    isTauri ? invoke<McpImportPreviewDto>("mcp_import_scan") : Promise.resolve(demoMcpImportScan()),

  importApply: (choices: McpImportChoiceDto[]): Promise<McpImportOutcomeDto> =>
    isTauri
      ? invoke<McpImportOutcomeDto>("mcp_import_apply", { choices })
      : Promise.resolve(demoMcpImportApply(choices)),

  hubPreview: (enabled: boolean, agents?: string[]): Promise<McpDiffPlanDto> =>
    isTauri
      ? invoke<McpDiffPlanDto>("mcp_hub_preview", { enabled, agents: agents ?? null })
      : Promise.resolve(demoMcpHubPreview(enabled, agents)),

  hubSet: (enabled: boolean, agents?: string[]): Promise<McpHubOutcomeDto> =>
    isTauri
      ? invoke<McpHubOutcomeDto>("mcp_hub_set", { enabled, agents: agents ?? null })
      : Promise.resolve(demoMcpHubSet(enabled, agents)),

  probeTools: (name: string): Promise<McpProbeOutcomeDto> =>
    isTauri ? invoke<McpProbeOutcomeDto>("mcp_probe_tools", { name }) : Promise.resolve(demoMcpProbeTools(name)),

  restartProcess: (name: string): Promise<void> =>
    isTauri ? invoke<void>("mcp_restart_process", { name }) : Promise.resolve(demoMcpRestartProcess(name)),

  saveProjects: (projects: string[]): Promise<McpProjectEntryDto[]> =>
    isTauri ? invoke<McpProjectEntryDto[]>("mcp_save_projects", { projects }) : Promise.resolve(demoMcpSaveProjects(projects)),

  pickFolder: (): Promise<string | null> =>
    isTauri ? invoke<string | null>("skills_pick_folder") : Promise.resolve("D:/develop/demo-app"),

  startGateway: async (): Promise<void> => {
    if (isTauri) {
      await invoke("gateway_set_mode", { mode: "relay" })
    } else {
      demoMcpStartGateway()
    }
  },
}
