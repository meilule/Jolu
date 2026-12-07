/**
 * 批次 G 的运维项展示逻辑（纯函数，供设置页与 node 测试共用）。
 *
 * 对应后端：
 * - `agent_version::AgentVersion`：版本检测只读，不自动升级
 * - `otlp::metrics_url`：端点在保存前就补好 `/v1/metrics`
 * - `warmup::should_fire`：每天一次，失败不算已发
 */
import type { WarmupOutcomeDto } from "./events.ts"
import { i18nKey, t } from "../i18n/core.ts"

export interface AgentVersionRow {
  agent: string
  name: string
  found: boolean
  version: string | null
  raw: string | null
  latest_version?: string | null
  has_update?: boolean
  install_via?: string | null
  can_update?: boolean
  update_command: string | null
  update_note: string
  binary_path?: string | null
  check_error?: string | null
  pending?: boolean
}

export interface AgentUpdateResultDto {
  agent: string
  name: string
  before_version: string | null
  after_version: string | null
  latest_version: string | null
  updated: boolean
  via: string
  command: string
  output: string
}

/**
 * 一个字幕化版本摘要：命令在不在、版本读没读到，必须分开说。
 *
 * 「未安装」和「装了但读出版本」是两回事；都不能笼统写成「未知」。
 */
export function versionLabel(row: Pick<AgentVersionRow, "found" | "version">): string {
  if (!row.found) return t("未安装")
  return row.version ? `v${row.version}` : t("已安装 · 版本未能读取")
}

/** 更新命令是不是可以复制执行的完整命令（不是说明文字）。 */
export function hasRunnableUpdate(row: Pick<AgentVersionRow, "update_command">): boolean {
  return typeof row.update_command === "string" && row.update_command.trim() !== ""
}

/** 该 Agent 是否检测到可用的官方新版本。 */
export function isAgentUpdateAvailable(
  row: Pick<AgentVersionRow, "found" | "has_update" | "latest_version"> | null | undefined,
): boolean {
  return Boolean(row && row.found && row.has_update && row.latest_version)
}

/** 该 Agent 是否可以在 Jolu 内直接点击执行更新。 */
export function canRunAgentUpdate(
  row: Pick<AgentVersionRow, "found" | "can_update" | "update_command"> | null | undefined,
): boolean {
  return Boolean(row && row.found && row.can_update && hasRunnableUpdate(row))
}

/** 规范化显示版本号（补齐前导 v）。 */
export function formatVersionTag(version: string | null | undefined): string | null {
  const value = (version ?? "").trim()
  if (!value) return null
  return value.startsWith("v") || value.startsWith("V") ? value : `v${value}`
}

/** 内置更新完成后的结果提示文案。 */
export function formatAgentUpdateToast(result: AgentUpdateResultDto): string {
  const before = formatVersionTag(result.before_version)
  const after = formatVersionTag(result.after_version)
  if (result.updated && before && after) {
    return t("{name} 已更新：{before} → {after}", { name: result.name, before, after })
  }
  if (result.updated && after) {
    return t("{name} 已更新到 {after}", { name: result.name, after })
  }
  if (after) {
    return t("{name} 已执行更新，当前版本 {after}", { name: result.name, after })
  }
  return t("{name} 更新命令已执行完成", { name: result.name })
}

/**
 * warm-up 的当前状态文案。
 *
 * 优先级：未开启 → 今天已跑 → 等待今天的时间点 → 到点待跑。
 * `lastDate` 用本地日期字符串比较，不做时区换算（后端也用本地日期）。
 */
export function warmupStateText(
  enabled: boolean, lastDate: string | null | undefined, today: string,
  last: WarmupOutcomeDto | null = null,
): string {
  if (!enabled) return t("未开启（开启后会真实消耗额度）")
  if (lastDate === today) return t("今天已完成")
  // 失败 / 跳过不会记日期、会在下一次检查重试：只说今天这次尝试，昨天的不提
  if (last && last.status !== "ok" && localDate(last.finished_ms) === today) {
    const at = localTime(last.finished_ms)
    return last.status === "failed"
      ? t("今天 {time} 尝试失败：{detail}，下一次检查时会重试", { time: at, detail: last.detail })
      : t("今天 {time} 跳过：{detail}", { time: at, detail: last.detail })
  }
  return t("等待今天的时间点")
}

/** 本地日期 `YYYY-MM-DD`（与设置页的 `today` 同一口径） */
function localDate(ms: number): string {
  return new Date(ms).toLocaleDateString("sv-SE")
}

/** 本地时刻 `HH:MM` */
function localTime(ms: number): string {
  const date = new Date(ms)
  return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`
}

/** 该小时是否合法（后端按 0–23 截断）。 */
export function normalizeWarmupHour(value: number): number {
  if (!Number.isFinite(value)) return 9
  return Math.min(23, Math.max(0, Math.trunc(value)))
}

/**
 * OTLP 端点的展示与校验提示。
 *
 * 后端保存时会补 `/v1/metrics`；这里给用户看补好之后的样子，避免「我填的」和
 * 「实际请求的」不一致。空串表示未开启导出。
 */
export function otlpEndpointHint(endpoint: string | null | undefined): string {
  const value = (endpoint ?? "").trim()
  if (value === "") return t("未配置：用量不会离开本机")
  if (!/^https?:\/\//i.test(value)) return t("端点必须以 http:// 或 https:// 开头")
  return value.endsWith("/v1/metrics") ? value : `${value.replace(/\/+$/, "")}/v1/metrics`
}

/** OTLP 导出只包含聚合值，这一点必须在界面上写明，避免用户以为是全量日志。 */
export const OTLP_SCOPE_NOTICE = i18nKey(
  "只导出按「平台 + 模型」聚合的 token 计数与请求数，不含会话 ID、连接标识、Key 或任何请求正文。",
)
