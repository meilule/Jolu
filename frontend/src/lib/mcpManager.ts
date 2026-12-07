import type { McpHubAgentStatusDto, McpServerViewDto, McpTransport } from "./mcpApi"
import { i18nKey, t } from "../i18n/core.ts"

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
  { value: "all", label: i18nKey("全部方式") },
  { value: "stdio", label: i18nKey("本地命令") },
  { value: "http", label: i18nKey("远程 HTTP") },
  { value: "sse", label: i18nKey("远程 SSE") },
  { value: "builtin", label: i18nKey("仅内置") },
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
  if (item.discovery === "native") return t("自带工具搜索")
  if (item.discovery === "on_demand") return t("{count} 个工具 · 按需发现", { count: item.tool_count })
  return item.tool_count > 0 ? t("{count} 个工具", { count: item.tool_count }) : null
}

export function projectShortName(dir: string): string {
  const norm = dir.replace(/\\/g, "/").replace(/\/+$/, "")
  const parts = norm.split("/")
  return parts[parts.length - 1] || norm
}

export function mcpTransportLabel(server: Pick<McpServerViewDto, "builtin" | "transport">): string {
  if (server.builtin) return t("内置")
  if (server.transport === "http") return t("远程 HTTP")
  if (server.transport === "sse") return t("远程 SSE")
  return t("本地命令")
}

export function mcpScopeSummary(server: Pick<McpServerViewDto, "scope" | "project_dirs">): {
  isProject: boolean
  label: string
} {
  if (server.scope !== "project" || server.project_dirs.length === 0) {
    return { isProject: false, label: t("全局") }
  }
  const first = projectShortName(server.project_dirs[0])
  if (server.project_dirs.length === 1) {
    return { isProject: true, label: t("项目 · {name}", { name: first }) }
  }
  return { isProject: true, label: t("{name} 等 {count} 个", { name: first, count: server.project_dirs.length }) }
}

export function mcpToolsSummary(server: Pick<McpServerViewDto, "cached_tools" | "disabled_tools" | "effective_mode">): {
  text: string
  highlighted: boolean
} {
  const total = server.cached_tools.length
  const blocked = server.disabled_tools.length
  if (total === 0) {
    if (blocked > 0) return { text: t("已屏蔽 {count} 项", { count: blocked }), highlighted: true }
    return { text: server.effective_mode === "direct" ? t("直连") : t("未检测", undefined, "mcp.tools"), highlighted: false }
  }
  const active = Math.max(0, total - blocked)
  if (blocked > 0) {
    return { text: t("{active} / {total}（{blocked} 屏蔽）", { active, total, blocked }), highlighted: true }
  }
  return { text: t("{active} / {total} 启用", { active, total }), highlighted: false }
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
    ? t("全部目标配置均保持一致")
    : attentionList.length === 1
      ? t("{agent} 有状态或改动待确认", { agent: attentionList[0] })
      : t("{agents} 等 {count} 处待确认", { agents: attentionList.slice(0, 2).join(t("、")), count: attentionCount })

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
  actionKind: "config" | "resolve" | "tools"
  actionLabel: string
} {
  if (!server.enabled) {
    return { tone: "muted", label: t("已停用"), actionKind: "config", actionLabel: t("配置") }
  }
  if (server.targets.some((tgt) => tgt.status === "hub_offline")) {
    return { tone: "warning", label: t("网关离线"), actionKind: "config", actionLabel: t("配置") }
  }
  if (server.attention_count > 0) {
    const hasModified = server.targets.some((tgt) => tgt.status === "user_modified")
    const hasForeign = server.targets.some((tgt) => tgt.status === "foreign_conflict")
    return {
      tone: "warning",
      label: hasModified ? t("有手动改动") : hasForeign ? t("同名冲突") : t("待处理", undefined, "mcp.row"),
      actionKind: "resolve",
      actionLabel: t("处理"),
    }
  }
  const selected = server.targets.filter((tgt) => tgt.selected)
  if (selected.length === 0) {
    return { tone: "neutral", label: t("未分发"), actionKind: "config", actionLabel: t("配置") }
  }
  if (server.effective_mode === "hub" && server.synced_count > 0) {
    return {
      tone: "success",
      label: server.runtime_running ? t("运行中") : t("已汇聚"),
      actionKind: server.disabled_tools.length > 0 ? "tools" : "config",
      actionLabel: server.disabled_tools.length > 0 ? t("工具") : t("配置"),
    }
  }
  if (server.synced_count > 0) {
    return { tone: server.hub_mode === "direct" ? "info" : "success", label: t("已同步"), actionKind: "config", actionLabel: t("配置") }
  }
  return { tone: "neutral", label: t("待同步"), actionKind: "config", actionLabel: t("配置") }
}

export function mcpTargetSummary(server: McpServerViewDto): {
  dots: string[]
  text: string
  muted: boolean
} {
  const selected = server.targets.filter((tgt) => tgt.selected)
  if (selected.length === 0) {
    return { dots: [], text: t("尚未勾选目标"), muted: true }
  }
  if (!server.enabled) {
    return { dots: [], text: t("已记住 {count} 个目标", { count: selected.length }), muted: true }
  }
  const active = selected.filter((tgt) => tgt.status !== "incompatible")
  const list = active.length > 0 ? active : selected
  const first = mcpAgentShortLabel(list[0].agent)
  const text = list.length === 1 ? first : t("{name} 等 {count} 个", { name: first, count: list.length })
  return {
    dots: list.slice(0, 3).map((tgt) => mcpAgentDotClass(tgt.agent)),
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
