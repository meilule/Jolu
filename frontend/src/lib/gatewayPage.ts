import type { GatewayMode, GatewayStatusDto, WiringStatusDto } from "./gatewayApi"
import { i18nKey, t } from "../i18n/core.ts"

/**
 * 网关页面的纯逻辑（画板 161–166；测试见 `gatewayPage.test.mjs`）。
 *
 * 纪律：未知 / 不支持 / 失败 / 空 分别表达，不合并成一句「无数据」——
 * 与 AGENTS.md「未知值、真实的零、能力不支持、查询失败、数据过期要分别表达」一致。
 */

/** 接入工具的展示名（与 providerCatalog / AgentBadge 的全量 Agent 列表对齐）。 */
export const AGENT_LABELS: Readonly<Record<string, string>> = {
  "claude-code": "Claude Code",
  codex: "Codex",
  zcode: "ZCode",
  gemini: "Gemini CLI",
  opencode: "OpenCode",
  openclaw: "OpenClaw",
  kimi: "Kimi Code",
  dsh: "DeepSeek Harness",
  pi: "Pi",
  pencil: "Pencil",
  qoder: "Qoder",
  "qoder-cn": "Qoder CN",
  qwen: "Qwen Code",
  antigravity: "Antigravity",
  workbuddy: "WorkBuddy",
  vscode: "VS Code",
  continue: "Continue",
  cline: "Cline",
  copilot: "GitHub Copilot",
  gateway: i18nKey("模型路由"),
}

export function agentLabel(agent: string): string {
  const label = AGENT_LABELS[agent]
  return label ? t(label) : agent
}

export type Tone = "on" | "muted" | "danger"

export interface StatusLine {
  text: string
  tone: Tone
}

/** 网关运行状态行：启用 / 关闭 / 模式未知 三种情况各自成句。 */
export function gatewayRunLine(status: GatewayStatusDto | null): StatusLine {
  if (!status) return { text: t("读取中…"), tone: "muted" }
  if (status.mode === "relay") {
    return status.enabled
      ? { text: t("模型转发已开启"), tone: "on" }
      : { text: t("模型转发未启动，请重新开启"), tone: "danger" }
  }
  if (status.mode === "observe") return { text: t("未开启模型转发"), tone: "muted" }
  return { text: t("暂时无法确认运行状态，请刷新"), tone: "danger" }
}

/** 是否处于经网关中转（Relay）接线状态（兼容未带细分字段的旧 DTO）。 */
export function isRelayWired(entry: WiringStatusDto): boolean {
  return entry.is_relay_wired ?? (entry.wired && entry.wiring_mode !== "direct")
}

/** 是否处于直连（Direct）接线状态。 */
export function isDirectWired(entry: WiringStatusDto): boolean {
  return entry.is_direct_wired ?? (entry.wired && entry.wiring_mode === "direct")
}

/** 某个工具的接线摘要：直连 / 已接入网关 / 未接入 / 无法接入（附原因）。 */
export function wiringLine(entry: WiringStatusDto): StatusLine {
  if (isDirectWired(entry)) {
    const target = entry.direct_connection_name || entry.direct_connection_id || ""
    return { text: target ? t("直连 · {name}", { name: target }) : t("已直连"), tone: "on" }
  }
  if (entry.wired) {
    return { text: t("已接入网关"), tone: "on" }
  }
  if (entry.reason) {
    return { text: t(entry.reason), tone: "muted" }
  }
  return { text: t("未接入"), tone: "muted" }
}

/** 已接入模型路由（Relay）的工具数；直连工具不依赖本地路由，不计入中转阻断计数。 */
export function relayWiredCount(status: GatewayStatusDto | null): number {
  if (!status) return 0
  return status.wiring.filter(isRelayWired).length
}

/** 已直连的工具数。 */
export function directWiredCount(status: GatewayStatusDto | null): number {
  if (!status) return 0
  return status.wiring.filter(isDirectWired).length
}

/** 已接入中转的工具数（页签与停止/改端口确认用）。 */
export function wiredCount(status: GatewayStatusDto | null): number {
  return relayWiredCount(status)
}

/** 模式切换目标：已启用 relay 时可以切回 observe，其余情况切到 relay。 */
export function nextMode(status: GatewayStatusDto | null): GatewayMode {
  return status?.mode === "relay" ? "observe" : "relay"
}

/** 逃生门是否可用：只有 relay 模式下才有意义。 */
export function canEscape(status: GatewayStatusDto | null): boolean {
  return status?.mode === "relay"
}

/** 熔断说明：关闭自动逃生时必须明确告诉用户「不会自动切回」。 */
export function circuitText(status: GatewayStatusDto | null): string {
  if (!status) return ""
  const base = t("连续失败 {count} 次后自动切回直连", { count: status.circuit_threshold })
  return status.auto_escape ? base : t("{base}（当前已关闭自动逃生，只能手动切回）", { base })
}

/** 来源选择不等于调用就绪；授权与适配状态单独展示，不能把开关永久锁死。 */
export function canToggleSource(_serving: boolean, busy: boolean, _capability?: { can_serve: boolean }): boolean {
  return !busy
}

/**
 * 同一次请求的多次尝试（分组成员失败转移）：给每行标「第 k/n 次」。只有一次尝试的不标。
 * 只有持久请求身份相同的流水才可以确认属于同一次请求。
 */
export function attemptLabels(rows: readonly { id?: number; ts: number; request_uid?: number | null }[]): Map<number, string> {
  const groups = new Map<number, { id: number; ts: number }[]>()
  for (const row of rows) {
    if (typeof row.request_uid !== "number" || typeof row.id !== "number") continue
    const list = groups.get(row.request_uid) ?? []
    list.push({ id: row.id, ts: row.ts })
    groups.set(row.request_uid, list)
  }
  const labels = new Map<number, string>()
  for (const list of groups.values()) {
    if (list.length < 2) continue
    list.sort((a, b) => a.id - b.id)
    list.forEach((row, index) => labels.set(row.id, t("第 {index}/{total} 次", { index: index + 1, total: list.length })))
  }
  return labels
}
