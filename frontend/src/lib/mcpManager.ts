import type { McpHubAgentStatusDto, McpServerViewDto, McpTransport } from "./mcpApi"

export interface McpFilters {
  scope: string
  agent: string
  transport: "all" | McpTransport | "builtin"
  search: string
}

export const EMPTY_MCP_FILTERS: McpFilters = {
  scope: "all",
  agent: "all",
  transport: "all",
  search: "",
}

export const MCP_TRANSPORT_FILTER_OPTIONS = [
  { value: "all", label: "全部方式" },
  { value: "stdio", label: "本地命令" },
  { value: "http", label: "远程 HTTP" },
  { value: "sse", label: "远程 SSE" },
  { value: "builtin", label: "仅内置" },
] as const

const AGENT_LABELS: Record<string, string> = {
  "claude-code": "Claude Code",
  codex: "Codex",
  gemini: "Gemini CLI",
  opencode: "OpenCode",
  zcode: "ZCode",
  qoder: "Qoder",
  "qoder-cn": "Qoder CN",
  workbuddy: "WorkBuddy",
  qwen: "Qwen Code",
  kimi: "Kimi Code",
  pi: "Pi",
  antigravity: "Antigravity",
}

const AGENT_SHORT_LABELS: Record<string, string> = {
  "claude-code": "Claude",
  codex: "Codex",
  gemini: "Gemini",
  opencode: "OpenCode",
  zcode: "ZCode",
  qoder: "Qoder",
  "qoder-cn": "Qoder CN",
  workbuddy: "WorkBuddy",
  qwen: "Qwen",
  kimi: "Kimi",
  pi: "Pi",
  antigravity: "Antigravity",
}

const AGENT_DOT_TONE: Record<string, string> = {
  "claude-code": "bg-jn-logo-claude",
  codex: "bg-jn-logo-codex",
  gemini: "bg-jn-logo-gemini",
  opencode: "bg-jn-primary",
  zcode: "bg-jn-info",
  qoder: "bg-jn-viz-2",
  "qoder-cn": "bg-jn-viz-3",
  workbuddy: "bg-jn-viz-4",
  qwen: "bg-jn-logo-qwen",
  kimi: "bg-jn-inverse",
  pi: "bg-jn-text-2",
  antigravity: "bg-jn-viz-1",
}

export function mcpAgentLabel(id: string): string {
  return AGENT_LABELS[id] ?? id
}

export function mcpAgentShortLabel(id: string): string {
  return AGENT_SHORT_LABELS[id] ?? id
}

export function mcpAgentDotClass(id: string): string {
  return AGENT_DOT_TONE[id] ?? "bg-jn-text-3"
}

/**
 * 汇聚弹窗里每个 Agent 的工具出现方式（第三期按需发现）。
 * 只在已接入汇聚时给出；工具数是按已知工具清单的估算。
 */
export function mcpDiscoveryHint(
  item: Pick<McpHubAgentStatusDto, "discovery" | "tool_count">,
): string | null {
  if (item.discovery === "native") return "自带工具搜索"
  if (item.discovery === "on_demand") return `${item.tool_count} 个工具 · 按需发现`
  return item.tool_count > 0 ? `${item.tool_count} 个工具` : null
}

export function projectShortName(dir: string): string {
  const norm = dir.replace(/\\/g, "/").replace(/\/+$/, "")
  const parts = norm.split("/")
  return parts[parts.length - 1] || norm
}

export function mcpTransportLabel(server: Pick<McpServerViewDto, "builtin" | "transport">): string {
  if (server.builtin) return "内置"
  if (server.transport === "http") return "远程 HTTP"
  if (server.transport === "sse") return "远程 SSE"
  return "本地命令"
}

export function mcpScopeSummary(server: Pick<McpServerViewDto, "scope" | "project_dirs">): {
  isProject: boolean
  label: string
} {
  if (server.scope !== "project" || server.project_dirs.length === 0) {
    return { isProject: false, label: "全局" }
  }
  const first = projectShortName(server.project_dirs[0])
  if (server.project_dirs.length === 1) {
    return { isProject: true, label: `项目 · ${first}` }
  }
  return { isProject: true, label: `${first} 等 ${server.project_dirs.length} 个` }
}

export function mcpToolsSummary(server: Pick<McpServerViewDto, "cached_tools" | "disabled_tools" | "effective_mode">): {
  text: string
  highlighted: boolean
} {
  const total = server.cached_tools.length
  const blocked = server.disabled_tools.length
  if (total === 0) {
    if (blocked > 0) return { text: `已屏蔽 ${blocked} 项`, highlighted: true }
    return { text: server.effective_mode === "direct" ? "直连" : "未检测", highlighted: false }
  }
  const active = Math.max(0, total - blocked)
  if (blocked > 0) {
    return { text: `${active} / ${total}（${blocked} 屏蔽）`, highlighted: true }
  }
  return { text: `${active} / ${total} 启用`, highlighted: false }
}

export function filterMcpServers(servers: readonly McpServerViewDto[], filters: McpFilters): McpServerViewDto[] {
  const query = filters.search.trim().toLowerCase()
  return servers.filter((server) => {
    if (filters.scope === "global" && server.scope !== "global") return false
    if (filters.scope !== "all" && filters.scope !== "global") {
      if (server.scope !== "project" || !server.project_dirs.some((d) => d.toLowerCase() === filters.scope.toLowerCase())) {
        return false
      }
    }
    if (filters.transport === "builtin" && !server.builtin) return false
    if (filters.transport !== "all" && filters.transport !== "builtin" && server.transport !== filters.transport) {
      return false
    }
    if (filters.agent !== "all") {
      const target = server.targets.find((t) => t.agent === filters.agent)
      if (!target || !target.selected) return false
    }
    if (query) {
      const hay = [
        server.name,
        server.note,
        server.command,
        server.url,
        ...server.project_dirs,
        ...server.cached_tools.map((t) => `${t.name} ${t.description}`),
        ...server.targets.filter((t) => t.selected).map((t) => mcpAgentLabel(t.agent)),
      ]
        .join(" ")
        .toLowerCase()
      if (!hay.includes(query)) return false
    }
    return true
  })
}

export function hasMcpFilters(filters: McpFilters): boolean {
  return filters.scope !== "all" || filters.agent !== "all" || filters.transport !== "all" || filters.search.trim().length > 0
}

export interface McpStats {
  total: number
  globalCount: number
  projectCount: number
  builtinCount: number
  customCount: number
  enabledCount: number
  hubCount: number
  directCount: number
  syncedAgentsCount: number
  availableToolsCount: number
  blockedToolsCount: number
  attentionCount: number
  attentionNote: string
}

export function mcpStats(servers: readonly McpServerViewDto[]): McpStats {
  let globalCount = 0
  let projectCount = 0
  let builtinCount = 0
  let enabledCount = 0
  let hubCount = 0
  let directCount = 0
  let availableToolsCount = 0
  let blockedToolsCount = 0
  let attentionCount = 0
  const syncedAgents = new Set<string>()
  const attentionAgents = new Set<string>()

  for (const s of servers) {
    if (s.scope === "project") projectCount++
    else globalCount++
    if (s.builtin) builtinCount++
    if (s.enabled) {
      enabledCount++
      if (s.effective_mode === "hub") hubCount++
      else directCount++
      const blocked = s.disabled_tools.length
      blockedToolsCount += blocked
      if (s.cached_tools.length > 0) {
        availableToolsCount += Math.max(0, s.cached_tools.length - blocked)
      }
    }
    for (const t of s.targets) {
      if (t.status === "synced") syncedAgents.add(t.agent)
      if (t.status === "user_modified" || t.status === "foreign_conflict" || t.status === "error" || t.status === "hub_offline") {
        attentionCount++
        attentionAgents.add(mcpAgentLabel(t.agent))
      }
    }
  }

  const attentionList = [...attentionAgents]
  const attentionNote = attentionCount === 0
    ? "全部目标配置均保持一致"
    : attentionList.length === 1
      ? `${attentionList[0]} 有状态或改动待确认`
      : `${attentionList.slice(0, 2).join("、")} 等 ${attentionCount} 处待确认`

  return {
    total: servers.length,
    globalCount,
    projectCount,
    builtinCount,
    customCount: servers.length - builtinCount,
    enabledCount,
    hubCount,
    directCount,
    syncedAgentsCount: syncedAgents.size,
    availableToolsCount,
    blockedToolsCount,
    attentionCount,
    attentionNote,
  }
}

export function mcpRowStatus(server: McpServerViewDto): {
  tone: "success" | "warning" | "info" | "muted" | "neutral"
  label: string
  actionLabel: "配置" | "处理" | "工具"
} {
  if (!server.enabled) {
    return { tone: "muted", label: "已停用", actionLabel: "配置" }
  }
  if (server.targets.some((t) => t.status === "hub_offline")) {
    return { tone: "warning", label: "网关离线", actionLabel: "配置" }
  }
  if (server.attention_count > 0) {
    const hasModified = server.targets.some((t) => t.status === "user_modified")
    const hasForeign = server.targets.some((t) => t.status === "foreign_conflict")
    return {
      tone: "warning",
      label: hasModified ? "有手动改动" : hasForeign ? "同名冲突" : "待处理",
      actionLabel: "处理",
    }
  }
  const selected = server.targets.filter((t) => t.selected)
  if (selected.length === 0) {
    return { tone: "neutral", label: "未分发", actionLabel: "配置" }
  }
  if (server.effective_mode === "hub" && server.synced_count > 0) {
    return {
      tone: "success",
      label: server.runtime_running ? "运行中" : "已汇聚",
      actionLabel: server.disabled_tools.length > 0 ? "工具" : "配置",
    }
  }
  if (server.synced_count > 0) {
    return { tone: server.hub_mode === "direct" ? "info" : "success", label: "已同步", actionLabel: "配置" }
  }
  return { tone: "neutral", label: "待同步", actionLabel: "配置" }
}

export function mcpTargetSummary(server: McpServerViewDto): {
  dots: string[]
  text: string
  muted: boolean
} {
  const selected = server.targets.filter((t) => t.selected)
  if (selected.length === 0) {
    return { dots: [], text: "尚未勾选目标", muted: true }
  }
  if (!server.enabled) {
    return { dots: [], text: `已记住 ${selected.length} 个目标`, muted: true }
  }
  const active = selected.filter((t) => t.status !== "incompatible")
  const list = active.length > 0 ? active : selected
  const first = mcpAgentShortLabel(list[0].agent)
  const text = list.length === 1 ? first : `${first} 等 ${list.length} 个`
  return {
    dots: list.slice(0, 3).map((t) => mcpAgentDotClass(t.agent)),
    text,
    muted: false,
  }
}

const ENV_REF_RE = /\$\{[A-Za-z_][A-Za-z0-9_]*\}/g
const SECRET_KEY_WORDS = ["key", "token", "secret", "password", "passwd", "auth", "credential", "cookie", "session"]
const RAW_TOKEN_PREFIXES = ["sk-", "ghp_", "gho_", "github_pat_", "xox", "bearer ", "aiza", "ctx7sk-"]

export function hasEnvRef(text: string): boolean {
  return /\$\{[A-Za-z_][A-Za-z0-9_]*\}/.test(text)
}

export function looksLikePlaintextSecret(key: string, value: string): boolean {
  const trimmed = value.trim()
  if (!trimmed) return false
  if (hasEnvRef(trimmed)) {
    const rest = trimmed.replace(ENV_REF_RE, "").replace(/^(Bearer|Basic)\s*/i, "").trim().toLowerCase()
    return rest.length > 0 && RAW_TOKEN_PREFIXES.some((p) => rest.startsWith(p))
  }
  const lowerKey = key.toLowerCase()
  if (SECRET_KEY_WORDS.some((w) => lowerKey.includes(w))) return true
  const lowerVal = trimmed.toLowerCase()
  return RAW_TOKEN_PREFIXES.some((p) => lowerVal.startsWith(p))
}

export function suggestEnvVarName(key: string): string {
  const upper = key.replace(/[^A-Za-z0-9]+/g, "_").replace(/^_+|_+$/g, "").toUpperCase()
  if (!upper || /^\d/.test(upper)) return `MCP_${upper || "TOKEN"}`
  if (upper === "AUTHORIZATION") return "MCP_API_KEY"
  return upper
}

export function parseArgsInput(raw: string): string[] {
  const out: string[] = []
  let current = ""
  let quote: '"' | "'" | null = null
  for (let i = 0; i < raw.length; i++) {
    const ch = raw[i]
    if (quote) {
      if (ch === quote) quote = null
      else current += ch
    } else if (ch === '"' || ch === "'") {
      quote = ch
    } else if (/\s/.test(ch)) {
      if (current) {
        out.push(current)
        current = ""
      }
    } else {
      current += ch
    }
  }
  if (current) out.push(current)
  return out
}

export function formatArgsInput(args: readonly string[]): string {
  return args.map((a) => (/\s/.test(a) ? `"${a}"` : a)).join(" ")
}
