import type {
  McpAgentMetaDto,
  McpAgentOutcomeDto,
  McpDiffPlanDto,
  McpHubAgentStatusDto,
  McpHubOutcomeDto,
  McpHubStateDto,
  McpImportChoiceDto,
  McpImportOutcomeDto,
  McpImportPreviewDto,
  McpOverviewDto,
  McpProbeOutcomeDto,
  McpProjectEntryDto,
  McpServerInputDto,
  McpServerViewDto,
  McpSyncOutcomeDto,
  McpTargetViewDto,
  McpToolInfoDto,
} from "@/lib/mcpApi"
import { hasEnvRef, looksLikePlaintextSecret, mcpAgentLabel, projectShortName, suggestEnvVarName } from "@/lib/mcpManager"

type DemoAgentInput = Omit<McpAgentMetaDto, "supports_project" | "project_note" | "native_tool_search"> &
  Partial<Pick<McpAgentMetaDto, "supports_project" | "project_note" | "native_tool_search">>

function demoAgent(input: DemoAgentInput): McpAgentMetaDto {
  return { supports_project: true, project_note: null, native_tool_search: false, ...input }
}

const DEMO_AGENTS: McpAgentMetaDto[] = [
  demoAgent({ id: "claude-code", label: "Claude Code", config_path: "~/.claude.json", config_present: true, supports_env_refs: true, supports_sse: true, supports_direct_tool_disable: false, note: null, project_approval_note: "Claude Code 首次加载项目级 .mcp.json 时需在终端确认批准", native_tool_search: true }),
  demoAgent({ id: "codex", label: "Codex", config_path: "~/.codex/config.toml", config_present: true, supports_env_refs: true, supports_sse: false, supports_direct_tool_disable: true, note: null, project_approval_note: null, native_tool_search: true }),
  demoAgent({ id: "gemini", label: "Gemini CLI", config_path: "~/.gemini/settings.json", config_present: true, supports_env_refs: true, supports_sse: true, supports_direct_tool_disable: true, note: null, project_approval_note: null }),
  demoAgent({ id: "opencode", label: "OpenCode", config_path: "~/.config/opencode/opencode.json", config_present: true, supports_env_refs: true, supports_sse: true, supports_direct_tool_disable: true, note: null, project_approval_note: null }),
  demoAgent({ id: "zcode", label: "ZCode", config_path: "~/.zcode/cli/config.json", config_present: true, supports_env_refs: false, supports_sse: true, supports_direct_tool_disable: false, note: null, project_approval_note: null }),
  demoAgent({ id: "qoder", label: "Qoder", config_path: "~/.qoder/settings.json", config_present: true, supports_env_refs: true, supports_sse: true, supports_direct_tool_disable: false, note: "写入的是 Qoder CLI 的配置（qodercli / qoderclicn）", project_approval_note: "Qoder 首次加载项目级 MCP 配置时需手动确认信任；Qoder CN 读同一个文件" }),
  demoAgent({ id: "qoder-cn", label: "Qoder CN", config_path: "~/.qoder-cn/settings.json", config_present: false, supports_env_refs: true, supports_sse: true, supports_direct_tool_disable: false, note: "写入的是 Qoder CLI 的配置（qodercli / qoderclicn）", project_approval_note: null, supports_project: false, project_note: "Qoder CN 读项目里的 .qoder/settings.json，与 Qoder 共用：项目范围请勾选 Qoder" }),
  demoAgent({ id: "workbuddy", label: "WorkBuddy", config_path: "~/.workbuddy/mcp.json", config_present: true, supports_env_refs: true, supports_sse: true, supports_direct_tool_disable: false, note: "WorkBuddy 只连接批准过的 server：装好后在 WorkBuddy 的 MCP 设置里打开一次", project_approval_note: null, supports_project: false, project_note: "WorkBuddy 没有项目级 MCP 配置文件，只能全局生效" }),
  demoAgent({ id: "qwen", label: "Qwen Code", config_path: "~/.qwen/settings.json", config_present: true, supports_env_refs: true, supports_sse: true, supports_direct_tool_disable: true, note: "写入 Qwen Code 的 settings.json；在未信任的目录里 Qwen Code 会跳过全部 MCP", project_approval_note: "Qwen Code 首次加载项目级 MCP 时需在会话里批准；未信任的目录会跳过全部 MCP" }),
  demoAgent({ id: "kimi", label: "Kimi Code", config_path: "~/.kimi-code/mcp.json", config_present: true, supports_env_refs: false, supports_sse: true, supports_direct_tool_disable: true, note: "新版 Kimi Code 读 ~/.kimi-code/mcp.json，旧版 kimi-cli 读 ~/.kimi/mcp.json；新建会话后生效", project_approval_note: "只有新版 Kimi Code 读项目级 .kimi-code/mcp.json，首次启动需选择 Trust and continue" }),
  demoAgent({ id: "pi", label: "Pi", config_path: "~/.pi/agent/mcp.json", config_present: false, supports_env_refs: true, supports_sse: false, supports_direct_tool_disable: true, note: "需要 Pi 0.99 及以上（自带 MCP）；装了 pi-mcp-adapter 等接管 /mcp 的扩展时，Pi 不再读这个文件", project_approval_note: "Pi 只在授予项目信任后读取 .pi/mcp.json", native_tool_search: true }),
  demoAgent({ id: "antigravity", label: "Antigravity", config_path: "~/.gemini/config/mcp_config.json", config_present: true, supports_env_refs: false, supports_sse: false, supports_direct_tool_disable: true, note: "写入 ~/.gemini/config/mcp_config.json，Antigravity CLI、App 与 IDE 共用", project_approval_note: null, native_tool_search: true }),
]

/** 与后端 `format::project_config_path` 一致的项目级文件（相对项目根目录） */
const PROJECT_REL: Record<string, string> = {
  "claude-code": ".mcp.json",
  codex: ".codex/config.toml",
  gemini: ".gemini/settings.json",
  opencode: "opencode.json",
  zcode: ".zcode/config.json",
  qoder: ".qoder/settings.json",
  qwen: ".qwen/settings.json",
  kimi: ".kimi-code/mcp.json",
  pi: ".pi/mcp.json",
  antigravity: ".agents/mcp_config.json",
}

/** 与后端 `on_demand::ON_DEMAND_OVER` 一致 */
const ON_DEMAND_THRESHOLD = 10

let hubEnabledState = false
let gatewayRunningState = true
let hubAgentsState: string[] = DEMO_AGENTS.map((a) => a.id)
let projectsState: McpProjectEntryDto[] = [
  { path: "D:/develop/Jolu", name: "Jolu", source: "session", exists: true },
  { path: "D:/develop/api-srv", name: "api-srv", source: "manual", exists: true },
]

function buildTargets(
  selected: string[],
  enabled: boolean,
  usesEnvRefs: boolean,
  transport: "stdio" | "http" | "sse",
  hubMode: "auto" | "direct",
  scope: "global" | "project",
  projectDirs: string[],
  overrides: Record<string, { status: McpTargetViewDto["status"]; detail: string }> = {},
): McpTargetViewDto[] {
  const set = new Set(selected)
  const hubSet = new Set(hubAgentsState)
  return DEMO_AGENTS.map((a) => {
    const isSel = set.has(a.id)
    const viaHub = hubEnabledState && hubMode === "auto" && hubSet.has(a.id)
    const envBlocked = !viaHub && usesEnvRefs && !a.supports_env_refs
    const sseBlocked = !viaHub && transport === "sse" && !a.supports_sse
    const projectRel = PROJECT_REL[a.id]
    const shownPath = scope === "project" && projectDirs[0] && projectRel ? `${projectDirs[0]}/${projectRel}` : a.config_path
    const ov = overrides[a.id]
    if (scope === "project" && !a.supports_project) {
      return { agent: a.id, selected: isSel, status: isSel ? "incompatible" : "unselected", detail: isSel ? a.project_note : null, path: shownPath, env_ref_blocked: envBlocked, transport_blocked: sseBlocked, via_hub: viaHub }
    }
    if (ov && !viaHub) {
      return { agent: a.id, selected: isSel, status: ov.status, detail: ov.detail, path: shownPath, env_ref_blocked: envBlocked, transport_blocked: sseBlocked, via_hub: false }
    }
    if (!isSel) {
      return { agent: a.id, selected: false, status: "unselected", detail: null, path: shownPath, env_ref_blocked: envBlocked, transport_blocked: sseBlocked, via_hub: viaHub }
    }
    if (viaHub) {
      if (!enabled) {
        return { agent: a.id, selected: true, status: "disabled_preserved", detail: "已停用，重新启用后立即生效", path: shownPath, env_ref_blocked: false, transport_blocked: false, via_hub: true }
      }
      if (!gatewayRunningState) {
        return { agent: a.id, selected: true, status: "hub_offline", detail: "模型路由网关未运行，汇聚工具暂不可用", path: shownPath, env_ref_blocked: false, transport_blocked: false, via_hub: true }
      }
      return { agent: a.id, selected: true, status: "synced", detail: null, path: shownPath, env_ref_blocked: false, transport_blocked: false, via_hub: true }
    }
    if (envBlocked) {
      return { agent: a.id, selected: true, status: "incompatible", detail: `${a.label} 的配置文件不支持环境变量引用，为防写入明文已禁止下发`, path: shownPath, env_ref_blocked: true, transport_blocked: sseBlocked, via_hub: false }
    }
    if (sseBlocked) {
      return { agent: a.id, selected: true, status: "incompatible", detail: `${a.label} 不支持 SSE 传输方式`, path: shownPath, env_ref_blocked: envBlocked, transport_blocked: true, via_hub: false }
    }
    if (!enabled) {
      return { agent: a.id, selected: true, status: "disabled_preserved", detail: "已停用，重新启用后自动恢复同步", path: shownPath, env_ref_blocked: false, transport_blocked: false, via_hub: false }
    }
    return { agent: a.id, selected: true, status: "synced", detail: null, path: shownPath, env_ref_blocked: false, transport_blocked: false, via_hub: false }
  })
}

function hydrate(server: Omit<McpServerViewDto, "synced_count" | "attention_count" | "effective_mode">): McpServerViewDto {
  const synced_count = server.targets.filter((t) => t.status === "synced").length
  const attention_count = server.targets.filter((t) => t.status === "user_modified" || t.status === "foreign_conflict" || t.status === "error" || t.status === "hub_offline").length
  const effective_mode: "hub" | "direct" = hubEnabledState && server.hub_mode === "auto" ? "hub" : "direct"
  return { ...server, synced_count, attention_count, effective_mode }
}

const PG_TOOLS: McpToolInfoDto[] = [
  { name: "query", description: "执行只读 SQL 查询并返回结果集" },
  { name: "list_tables", description: "列出当前数据库所有表与视图" },
  { name: "describe_table", description: "查看表字段类型、索引与外键结构" },
  { name: "explain_query", description: "查看 SQL 执行计划（只读）" },
  { name: "execute_write", description: "执行 INSERT / UPDATE 写入语句" },
  { name: "drop_table", description: "删除数据表（高风险操作）" },
]

const LINEAR_TOOLS: McpToolInfoDto[] = [
  { name: "list_issues", description: "按团队、状态或负责人列出 issue" },
  { name: "get_issue", description: "查看单个 issue 的详情与评论" },
  { name: "create_issue", description: "新建 issue" },
  { name: "update_issue", description: "修改 issue 的状态、负责人或优先级" },
  { name: "list_comments", description: "列出 issue 下的评论" },
  { name: "create_comment", description: "在 issue 下发表评论" },
  { name: "list_projects", description: "列出项目" },
  { name: "get_project", description: "查看项目详情与进度" },
  { name: "list_teams", description: "列出团队" },
  { name: "list_users", description: "列出成员" },
  { name: "list_issue_labels", description: "列出 issue 标签" },
  { name: "list_cycles", description: "列出迭代周期" },
  { name: "list_documents", description: "列出文档" },
  { name: "search_documentation", description: "搜索 Linear 使用文档" },
]

function initialServers(): McpServerViewDto[] {
  return [
    hydrate({
      name: "jolu-search",
      transport: "stdio",
      command: "C:\\Users\\demo\\AppData\\Local\\Jolu\\jolu.exe",
      args: ["--mcp-search"],
      cwd: "",
      env: {},
      url: "",
      headers: {},
      enabled: true,
      note: "Jolu 内置免费联网搜索，开箱即用",
      source: "builtin",
      updated_ms: Date.now() - 86_400_000,
      disabled_tools: [],
      hub_mode: "auto",
      cached_tools: [
        { name: "web_search", description: "联网搜索并返回网页结果列表" },
        { name: "web_fetch", description: "读取公网网页正文并转为纯文本" },
      ],
      tools_probed_ms: Date.now() - 3_600_000,
      builtin: true,
      uses_env_refs: false,
      scope: "global",
      project_dirs: [],
      targets: buildTargets(["claude-code", "codex", "opencode", "gemini"], true, false, "stdio", "auto", "global", []),
      runtime_running: true,
      runtime_calls_today: 12,
      runtime_error: null,
    }),
    hydrate({
      name: "context7",
      transport: "http",
      command: "",
      args: [],
      cwd: "",
      env: {},
      url: "https://mcp.context7.com/mcp",
      headers: { Authorization: "Bearer ${CONTEXT7_API_KEY}" },
      enabled: true,
      note: "实时拉取第三方库最新官方文档",
      source: "jolu",
      updated_ms: Date.now() - 3_600_000,
      disabled_tools: [],
      hub_mode: "auto",
      cached_tools: [
        { name: "resolve-library-id", description: "按名称解析第三方库 ID" },
        { name: "get-library-docs", description: "拉取指定版本库文档" },
      ],
      tools_probed_ms: Date.now() - 1_800_000,
      builtin: false,
      uses_env_refs: true,
      scope: "global",
      project_dirs: [],
      targets: buildTargets(["claude-code", "codex", "gemini", "opencode", "workbuddy"], true, true, "http", "auto", "global", []),
      runtime_running: true,
      runtime_calls_today: 7,
      runtime_error: null,
    }),
    hydrate({
      name: "linear",
      transport: "http",
      command: "",
      args: [],
      cwd: "",
      env: {},
      url: "https://mcp.linear.app/mcp",
      headers: {},
      enabled: true,
      note: "Linear 官方远程 MCP（OAuth 登录）",
      source: "jolu",
      updated_ms: Date.now() - 5_400_000,
      disabled_tools: [],
      hub_mode: "auto",
      cached_tools: LINEAR_TOOLS,
      tools_probed_ms: Date.now() - 2_400_000,
      builtin: false,
      uses_env_refs: false,
      scope: "global",
      project_dirs: [],
      targets: buildTargets(["claude-code", "gemini", "opencode", "qwen", "kimi", "antigravity"], true, false, "http", "auto", "global", []),
      runtime_running: true,
      runtime_calls_today: 3,
      runtime_error: null,
    }),
    hydrate({
      name: "postgres-readonly",
      transport: "stdio",
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-postgres"],
      cwd: "",
      env: { POSTGRES_URL: "${LOCAL_PG_URL}" },
      url: "",
      headers: {},
      enabled: true,
      note: "本地开发库只读查询与结构检查",
      source: "jolu",
      updated_ms: Date.now() - 7_200_000,
      disabled_tools: ["execute_write", "drop_table"],
      hub_mode: "auto",
      cached_tools: PG_TOOLS,
      tools_probed_ms: Date.now() - 900_000,
      builtin: false,
      uses_env_refs: true,
      scope: "project",
      project_dirs: ["D:/develop/Jolu"],
      targets: buildTargets(["claude-code", "codex", "opencode"], true, true, "stdio", "auto", "project", ["D:/develop/Jolu"], {
        codex: { status: "user_modified", detail: "本机配置中的该条目已被手动修改，自动同步会跳过以防覆盖" },
      }),
      runtime_running: false,
      runtime_calls_today: 0,
      runtime_error: null,
    }),
    hydrate({
      name: "filesystem-docs",
      transport: "stdio",
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-filesystem", "D:/develop/Jolu/docs"],
      cwd: "",
      env: {},
      url: "",
      headers: {},
      enabled: true,
      note: "依赖当前工作目录 · 保持直连挂载 docs/",
      source: "jolu",
      updated_ms: Date.now() - 172_800_000,
      disabled_tools: [],
      hub_mode: "direct",
      cached_tools: [],
      tools_probed_ms: null,
      builtin: false,
      uses_env_refs: false,
      scope: "project",
      project_dirs: ["D:/develop/Jolu"],
      targets: buildTargets(["claude-code", "gemini"], true, false, "stdio", "direct", "project", ["D:/develop/Jolu"]),
      runtime_running: false,
      runtime_calls_today: 0,
      runtime_error: null,
    }),
  ]
}

let serversState: McpServerViewDto[] = initialServers()

function rebuildServersState() {
  serversState = serversState.map((s) => {
    const selected = s.targets.filter((t) => t.selected).map((t) => t.agent)
    const preserved: Record<string, { status: McpTargetViewDto["status"]; detail: string }> = {}
    for (const t of s.targets) {
      if (t.status === "user_modified") preserved[t.agent] = { status: "user_modified", detail: t.detail ?? "已手动修改" }
    }
    return hydrate({
      ...s,
      targets: buildTargets(selected, s.enabled, s.uses_env_refs, s.transport, s.hub_mode, s.scope, s.project_dirs, preserved),
    })
  })
}

function buildHubState(): McpHubStateDto {
  const hubSet = new Set(hubAgentsState)
  const agents: McpHubAgentStatusDto[] = DEMO_AGENTS.map((a) => {
    const enabled = hubSet.has(a.id)
    let state: McpHubAgentStatusDto["state"] = "disabled"
    let detail: string | null = "直连模式"
    if (hubEnabledState) {
      if (!enabled) {
        state = "direct_only"
        detail = "已设为保持直连"
      } else if (!gatewayRunningState) {
        state = "gateway_offline"
        detail = "网关未运行，暂不可用"
      } else if (a.id === "workbuddy") {
        state = "needs_approval"
        detail = a.note
      } else {
        state = "connected"
        detail = null
      }
    }
    const tool_count = hubToolCount(a.id)
    const discovery: McpHubAgentStatusDto["discovery"] = a.native_tool_search
      ? "native"
      : tool_count > ON_DEMAND_THRESHOLD
        ? "on_demand"
        : "all"
    return { agent: a.id, label: a.label, enabled, state, detail, path: a.config_path, tool_count, discovery }
  })
  const connected_agents = agents.filter((a) => a.state === "connected" || a.state === "needs_approval" || a.state === "gateway_offline").length
  const processes = serversState
    .filter((s) => s.enabled && s.hub_mode === "auto")
    .map((s) => ({
      server: s.name,
      transport: s.transport,
      running: hubEnabledState && gatewayRunningState && s.runtime_running,
      pid: hubEnabledState && gatewayRunningState && s.runtime_running && s.transport === "stdio" ? 18420 : null,
      tool_count: s.cached_tools.length,
      calls_today: s.runtime_calls_today,
      last_used_ms: s.updated_ms,
      last_error: s.runtime_error,
    }))
  return {
    enabled: hubEnabledState,
    gateway_running: gatewayRunningState,
    gateway_port: 12731,
    lan_shared: false,
    hub_url_template: "http://127.0.0.1:12731/mcp/jolu/hub/<agent>",
    connected_agents,
    running_processes: processes.filter((p) => p.running).length,
    on_demand_threshold: ON_DEMAND_THRESHOLD,
    agents,
    processes,
  }
}

/** 与后端一致：只数全局汇聚给这个 Agent 的条目，按已知工具清单减去屏蔽项 */
function hubToolCount(agentId: string): number {
  return serversState
    .filter((s) => s.enabled && s.hub_mode === "auto" && s.scope === "global")
    .filter((s) => s.targets.some((t) => t.agent === agentId && t.selected))
    .reduce((sum, s) => sum + s.cached_tools.filter((t) => !s.disabled_tools.includes(t.name)).length, 0)
}

function usesEnv(input: Pick<McpServerInputDto, "env" | "headers" | "args" | "url">): boolean {
  return (
    Object.values(input.env).some(hasEnvRef) ||
    Object.values(input.headers).some(hasEnvRef) ||
    input.args.some(hasEnvRef) ||
    hasEnvRef(input.url)
  )
}

export function demoMcpOverview(): McpOverviewDto {
  rebuildServersState()
  return {
    servers: serversState.map((s) => ({ ...s, targets: s.targets.map((t) => ({ ...t })) })),
    agents: DEMO_AGENTS,
    projects: [...projectsState],
    hub: buildHubState(),
    backup_dir: "~/AppData/Roaming/com.jolu.app/gateway-backups",
  }
}

export function demoMcpPreviewDiff(input: McpServerInputDto): McpDiffPlanDto {
  const name = input.name.trim() || "new-mcp"
  const envUsed = usesEnv(input)
  const changes: McpDiffPlanDto["changes"] = []
  const skipped: McpDiffPlanDto["skipped"] = []
  const selected = new Set(input.targets)
  const hubSet = new Set(hubAgentsState)

  for (const agent of DEMO_AGENTS) {
    if (!selected.has(agent.id)) continue
    if (input.scope === "project" && !agent.supports_project) {
      skipped.push({ agent: agent.id, action: "incompatible", reason: agent.project_note, diff: null })
      continue
    }
    const viaHub = hubEnabledState && input.hub_mode === "auto" && hubSet.has(agent.id)
    if (viaHub) {
      skipped.push({ agent: agent.id, action: "unchanged", reason: "已由网关汇聚热更新生效，无需重写配置", diff: null })
      continue
    }
    if (envUsed && !agent.supports_env_refs) {
      skipped.push({ agent: agent.id, action: "incompatible", reason: `${agent.label} 的配置文件不支持环境变量引用，为防写入明文已禁止下发`, diff: null })
      continue
    }
    if (input.transport === "sse" && !agent.supports_sse) {
      skipped.push({ agent: agent.id, action: "incompatible", reason: `${agent.label} 不支持 SSE 传输方式`, diff: null })
      continue
    }
    const projectRel = PROJECT_REL[agent.id]
    const targetPath = input.scope === "project" && input.project_dirs[0] && projectRel ? `${input.project_dirs[0]}/${projectRel}` : agent.config_path
    const lines = agent.id === "codex"
      ? [
          { op: "+" as const, text: `[mcp_servers.${name}]` },
          ...(input.transport === "stdio"
            ? [{ op: "+" as const, text: `command = ${JSON.stringify(input.command || "npx")}` }]
            : [{ op: "+" as const, text: `url = ${JSON.stringify(input.url)}` }]),
          ...(input.disabled_tools.length > 0 ? [{ op: "+" as const, text: `disabled_tools = ${JSON.stringify(input.disabled_tools)}` }] : []),
        ]
      : [
          { op: "+" as const, text: `  "${name}": { "type": "${input.transport}", ${input.transport === "stdio" ? `"command": ${JSON.stringify(input.command)}` : `"url": ${JSON.stringify(input.url)}`} }` },
        ]
    changes.push({
      agent: agent.id,
      action: "update",
      reason: null,
      diff: { path: targetPath, existed: agent.config_present, keys: lines.length, lines },
    })
  }
  return { server_name: name, changes, skipped, write_count: changes.length }
}

export function demoMcpSave(input: McpServerInputDto): McpSyncOutcomeDto {
  for (const [k, v] of Object.entries(input.env)) {
    if (looksLikePlaintextSecret(k, v)) throw new Error(`环境变量「${k}」包含明文密钥，请改用 \${${suggestEnvVarName(k)}} 环境变量引用`)
  }
  for (const [k, v] of Object.entries(input.headers)) {
    if (looksLikePlaintextSecret(k, v)) throw new Error(`请求头「${k}」包含明文密钥，请改用 \${${suggestEnvVarName(k)}} 环境变量引用`)
  }
  const existing = serversState.find((s) => s.name === input.name)
  const envUsed = usesEnv(input)
  const preservedOverrides: Record<string, { status: McpTargetViewDto["status"]; detail: string }> = {}
  if (existing) {
    for (const t of existing.targets) {
      if (t.status === "user_modified" && !(input.force_agents ?? []).includes(t.agent)) {
        preservedOverrides[t.agent] = { status: "user_modified", detail: t.detail ?? "已手动修改" }
      }
    }
  }
  const next = hydrate({
    name: input.name.trim(),
    transport: existing?.builtin ? existing.transport : input.transport,
    command: existing?.builtin ? existing.command : input.command.trim(),
    args: existing?.builtin ? existing.args : input.args,
    cwd: existing?.builtin ? existing.cwd : input.cwd.trim(),
    env: existing?.builtin ? existing.env : input.env,
    url: existing?.builtin ? existing.url : input.url.trim(),
    headers: existing?.builtin ? existing.headers : input.headers,
    enabled: input.enabled,
    note: input.note.trim() || existing?.note || "",
    source: existing?.source ?? "jolu",
    updated_ms: Date.now(),
    disabled_tools: [...input.disabled_tools],
    hub_mode: input.hub_mode,
    cached_tools: existing?.cached_tools ?? [],
    tools_probed_ms: existing?.tools_probed_ms ?? null,
    builtin: existing?.builtin ?? false,
    uses_env_refs: existing?.builtin ? false : envUsed,
    scope: input.scope,
    project_dirs: [...input.project_dirs],
    targets: buildTargets(
      input.targets,
      input.enabled,
      existing?.builtin ? false : envUsed,
      existing?.builtin ? "stdio" : input.transport,
      input.hub_mode,
      input.scope,
      input.project_dirs,
      preservedOverrides,
    ),
    runtime_running: existing?.runtime_running ?? false,
    runtime_calls_today: existing?.runtime_calls_today ?? 0,
    runtime_error: existing?.runtime_error ?? null,
  })
  serversState = existing
    ? serversState.map((s) => (s.name === next.name ? next : s))
    : [...serversState, next]
  return { server: next, outcomes: input.targets.map((a) => ({ agent: a, status: "update", message: null })) }
}

export function demoMcpSetEnabled(name: string, enabled: boolean): McpSyncOutcomeDto {
  const existing = serversState.find((s) => s.name === name)
  if (!existing) throw new Error(`未找到 ${name}`)
  const selected = existing.targets.filter((t) => t.selected).map((t) => t.agent)
  const preserved: Record<string, { status: McpTargetViewDto["status"]; detail: string }> = {}
  for (const t of existing.targets) {
    if (t.status === "user_modified") preserved[t.agent] = { status: "user_modified", detail: t.detail ?? "已手动修改" }
  }
  const next = hydrate({
    ...existing,
    enabled,
    updated_ms: Date.now(),
    targets: buildTargets(selected, enabled, existing.uses_env_refs, existing.transport, existing.hub_mode, existing.scope, existing.project_dirs, preserved),
  })
  serversState = serversState.map((s) => (s.name === name ? next : s))
  return { server: next, outcomes: selected.map((a) => ({ agent: a, status: enabled ? "update" : "removed", message: null })) }
}

export function demoMcpDelete(name: string): McpAgentOutcomeDto[] {
  const existing = serversState.find((s) => s.name === name)
  if (existing?.builtin) throw new Error("内置条目 jolu-search 不可删除")
  serversState = serversState.filter((s) => s.name !== name)
  return [{ agent: "claude-code", status: "removed", message: null }]
}

export function demoMcpResolveTarget(name: string, agent: string, action: "overwrite" | "release"): McpSyncOutcomeDto {
  const existing = serversState.find((s) => s.name === name)
  if (!existing) throw new Error(`未找到 ${name}`)
  const nextTargets = existing.targets.map((t) => {
    if (t.agent !== agent) return t
    if (action === "overwrite") return { ...t, selected: true, status: "synced" as const, detail: null }
    return { ...t, selected: false, status: "unselected" as const, detail: null }
  })
  const next = hydrate({ ...existing, targets: nextTargets })
  serversState = serversState.map((s) => (s.name === name ? next : s))
  return { server: next, outcomes: [{ agent, status: action === "overwrite" ? "update" : "released", message: null }] }
}

export function demoMcpHubPreview(enabled: boolean, agents?: string[]): McpDiffPlanDto {
  const list = agents ?? hubAgentsState
  return {
    server_name: "jolu-hub",
    changes: list.slice(0, 3).map((agent) => ({
      agent,
      action: enabled ? "add" : "remove",
      reason: null,
      diff: {
        path: DEMO_AGENTS.find((a) => a.id === agent)?.config_path ?? "~/.claude.json",
        existed: true,
        keys: 1,
        lines: [{ op: enabled ? "+" : "-", text: `  "jolu-hub": { "type": "http", "url": "http://127.0.0.1:12731/mcp/jolu/hub/${agent}" }` }],
      },
    })),
    skipped: [],
    write_count: list.length,
  }
}

export function demoMcpHubSet(enabled: boolean, agents?: string[]): McpHubOutcomeDto {
  hubEnabledState = enabled
  if (agents) hubAgentsState = [...agents]
  rebuildServersState()
  return {
    hub: buildHubState(),
    outcomes: hubAgentsState.map((agent) => ({ agent, status: enabled ? "add" : "removed", message: null })),
  }
}

export function demoMcpProbeTools(name: string): McpProbeOutcomeDto {
  const existing = serversState.find((s) => s.name === name)
  const tools: McpToolInfoDto[] = existing?.cached_tools.length
    ? existing.cached_tools
    : [
        { name: "read_file", description: "读取指定路径的文件内容" },
        { name: "list_directory", description: "列出目录下的文件与子目录" },
        { name: "search_files", description: "按关键字搜索目录内文档" },
      ]
  const now = Date.now()
  serversState = serversState.map((s) =>
    s.name === name ? { ...s, cached_tools: tools, tools_probed_ms: now, runtime_running: true, runtime_error: null } : s,
  )
  return { server: name, tools, probed_ms: now }
}

export function demoMcpRestartProcess(name: string): void {
  serversState = serversState.map((s) => (s.name === name ? { ...s, runtime_running: true, runtime_error: null } : s))
}

export function demoMcpSaveProjects(projects: string[]): McpProjectEntryDto[] {
  projectsState = projects.map((p) => ({ path: p, name: projectShortName(p), source: "manual", exists: true }))
  return [...projectsState]
}

export function demoMcpStartGateway(): void {
  gatewayRunningState = true
  rebuildServersState()
}

export function demoMcpImportScan(): McpImportPreviewDto {
  const names = new Set(serversState.map((s) => s.name))
  return {
    scanned_agents: DEMO_AGENTS.length,
    failures: [],
    candidates: [
      {
        id: "playwright",
        name: "playwright",
        transport: "stdio",
        command: "npx",
        args: ["-y", "@playwright/mcp@latest"],
        cwd: "",
        url: "",
        env_refs: {},
        header_refs: {},
        plaintext_env_keys: [],
        plaintext_header_keys: [],
        sources: [{ agent: "claude-code", path: "~/.claude.json", ownership: "external", scope: "global", project_dir: null }],
        status: names.has("playwright") ? "exists_same" : "new",
        conflict_reason: null,
        already_in_library: names.has("playwright"),
        scope: "global",
        project_dir: null,
      },
      {
        id: "memory-graph",
        name: "memory-graph",
        transport: "stdio",
        command: "npx",
        args: ["-y", "@modelcontextprotocol/server-memory"],
        cwd: "",
        url: "",
        env_refs: {},
        header_refs: {},
        plaintext_env_keys: [],
        plaintext_header_keys: [],
        sources: [
          { agent: "claude-code", path: "D:/develop/Jolu/.mcp.json", ownership: "external", scope: "project", project_dir: "D:/develop/Jolu" },
        ],
        status: names.has("memory-graph") ? "exists_same" : "new",
        conflict_reason: null,
        already_in_library: names.has("memory-graph"),
        scope: "project",
        project_dir: "D:/develop/Jolu",
      },
      {
        id: "github#1",
        name: "github",
        transport: "stdio",
        command: "npx",
        args: ["-y", "@modelcontextprotocol/server-github"],
        cwd: "",
        url: "",
        env_refs: {},
        header_refs: {},
        plaintext_env_keys: ["GITHUB_PERSONAL_ACCESS_TOKEN"],
        plaintext_header_keys: [],
        sources: [{ agent: "claude-code", path: "~/.claude.json", ownership: "external", scope: "global", project_dir: null }],
        status: "plaintext",
        conflict_reason: "检测到明文密钥，需转为 ${ENV_VAR} 环境变量引用后再导入",
        already_in_library: names.has("github"),
        scope: "global",
        project_dir: null,
      },
    ],
  }
}

export function demoMcpImportApply(choices: McpImportChoiceDto[]): McpImportOutcomeDto {
  const preview = demoMcpImportScan()
  const imported: string[] = []
  const skipped: [string, string][] = []
  for (const ch of choices) {
    const cand = preview.candidates.find((c) => c.id === ch.candidate_id)
    if (!cand) {
      skipped.push([ch.candidate_id, "未找到候选项"])
      continue
    }
    const targetName = ch.target_name?.trim() || cand.name
    if (serversState.some((s) => s.name === targetName)) {
      skipped.push([targetName, "库中已存在同名条目"])
      continue
    }
    const hasPt = cand.plaintext_env_keys.length > 0 || cand.plaintext_header_keys.length > 0
    if (hasPt && !ch.convert_secrets_to_env_refs) {
      skipped.push([targetName, "含明文密钥，需先转为环境变量引用"])
      continue
    }
    const env = { ...cand.env_refs }
    if (ch.convert_secrets_to_env_refs) {
      for (const k of cand.plaintext_env_keys) env[k] = `\${${suggestEnvVarName(k)}}`
    }
    const envUsed = Object.values(env).some(hasEnvRef)
    serversState = [
      ...serversState,
      hydrate({
        name: targetName,
        transport: cand.transport,
        command: cand.command,
        args: cand.args,
        cwd: cand.cwd,
        env,
        url: cand.url,
        headers: { ...cand.header_refs },
        enabled: true,
        note: `从 ${cand.sources.map((s) => mcpAgentLabel(s.agent)).join(" / ")} 导入`,
        source: `imported:${cand.sources.map((s) => s.agent).join(",")}`,
        updated_ms: Date.now(),
        disabled_tools: [],
        hub_mode: "auto",
        cached_tools: [],
        tools_probed_ms: null,
        builtin: false,
        uses_env_refs: envUsed,
        scope: cand.scope,
        project_dirs: cand.project_dir ? [cand.project_dir] : [],
        targets: buildTargets([], true, envUsed, cand.transport, "auto", cand.scope, cand.project_dir ? [cand.project_dir] : []),
        runtime_running: false,
        runtime_calls_today: 0,
        runtime_error: null,
      }),
    ]
    imported.push(targetName)
  }
  return { imported, skipped }
}
