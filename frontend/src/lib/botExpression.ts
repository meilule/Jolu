import { i18nKey, t } from "../i18n/core.ts"

/**
 * 胶囊灵动岛的 bot 表情（Jolu.pen 模块 A3-5 / A3-6，设计说明 §6.1）。
 * 表情只由真实状态推出，不随机出现；同一时刻只显示优先级最高的一个。
 */
export type BotExpr =
  | "idle" | "look" | "work" | "refresh" | "happy" | "surprise" | "greet" | "drag"
  | "peek" | "worry" | "sad" | "error" | "sleep" | "reset" | "wait" | "relay"

/** 一次性表情：触发后短暂停留，不回放已经错过的 */
export type BotShot = "happy" | "surprise" | "greet" | "reset"

/**
 * Rive 状态机 `expr` 输入的固定编号表（docs/specs/2026-11-24-island-rendering-tech.md §6.2）。
 * 新增表情时必须追加在末尾，保持已有编号稳定；`botExpression.test.mjs` 会校验两表一致。
 */
export const BOT_EXPR_ORDER: readonly BotExpr[] = [
  "idle", "look", "work", "refresh", "happy", "surprise", "greet", "drag",
  "peek", "worry", "sad", "error", "sleep", "reset", "wait", "relay",
] as const

export const BOT_EXPR_INDEX: Record<BotExpr, number> = Object.fromEntries(
  BOT_EXPR_ORDER.map((expr, index) => [expr, index]),
) as Record<BotExpr, number>

/** R2-I-05 道具编号表（§6.2 `prop` 输入）：0 无、1 礼物、2 充能、3 彩带、4 存钱罐、5 餐具、6 旗子、7 咖啡、8 奖章 */
export type BotProp = "none" | "gift" | "charge" | "confetti" | "piggy" | "utensils" | "flag" | "coffee" | "medal"

export const BOT_PROP_ORDER: readonly BotProp[] = [
  "none", "gift", "charge", "confetti", "piggy", "utensils", "flag", "coffee", "medal",
] as const

export const BOT_PROP_INDEX: Record<BotProp, number> = Object.fromEntries(
  BOT_PROP_ORDER.map((prop, index) => [prop, index]),
) as Record<BotProp, number>

/** §6.2 `eyeTone` 输入：0 白、1 绿（写入）、2 青（转发）、3 橙（预警 / 等待）、4 红（出错）、5 灰（睡着） */
export type BotEyeTone = "white" | "green" | "cyan" | "orange" | "red" | "gray"

export const BOT_EYE_TONE_INDEX: Record<BotEyeTone, number> = {
  white: 0,
  green: 1,
  cyan: 2,
  orange: 3,
  red: 4,
  gray: 5,
}

/** §6.2 `shotKind` 输入：与 `BotShot` 对应 */
export const BOT_SHOT_INDEX: Record<BotShot, number> = {
  happy: 1,
  surprise: 2,
  greet: 3,
  reset: 4,
}

/** 由表情与写入可信度推出眼睛色档（同时供 Rive `eyeTone` 与 SVG 兜底参考） */
export function botEyeTone(
  expr: BotExpr,
  certainty?: "confirmed" | "inferred" | "unknown" | "idle",
): BotEyeTone {
  if (expr === "error" || expr === "sad") return "red"
  if (expr === "worry" || expr === "wait") return "orange"
  if (expr === "sleep") return "gray"
  if (expr === "relay" || expr === "refresh") return "cyan"
  if (expr === "work") return certainty === "inferred" ? "cyan" : "green"
  if (expr === "reset") return "green"
  if (certainty === "unknown" && (expr === "idle" || expr === "look" || expr === "peek")) return "gray"
  return "white"
}

/** 告警类表情期间忽略戳一戳，避免覆盖真实告警（§6.4 / R2-I-06） */
export function isAlertExpr(expr: BotExpr): boolean {
  return expr === "worry" || expr === "sad" || expr === "error"
}

/** 硬件材质下边缘同色环境光档位（§5 光晕跟状态走） */
export type IslandAmbientGlow = "work" | "relay" | "warn" | "error" | "idle"

export function islandAmbientGlow(
  expr: BotExpr,
  certainty?: "confirmed" | "inferred" | "unknown" | "idle",
): IslandAmbientGlow {
  if (expr === "error" || expr === "sad") return "error"
  if (expr === "worry" || expr === "wait") return "warn"
  if (expr === "relay" || expr === "refresh") return "relay"
  if (expr === "work") return certainty === "inferred" ? "relay" : "work"
  if (expr === "reset" || expr === "happy") return "work"
  return "idle"
}

/** 无运行状态、无告警时 30 分钟没有写入就睡着 */
export const SLEEP_AFTER_MS = 30 * 60_000
/** 单段新增达到这个数就惊讶 */
export const SURPRISE_TOKENS = 50_000

/**
 * 表情的中文名与「怎么触发」的一句话说明。
 * `trigger` 给表情库预览面板（IslandExprLab）直接显示，避免文档、面板、代码三处各写一份。
 */
export const BOT_NAMES: Record<BotExpr, string> = {
  idle: i18nKey("空闲"), look: i18nKey("看向指针"), work: i18nKey("工作中"), refresh: i18nKey("刷新中"), happy: i18nKey("完成"),
  surprise: i18nKey("惊讶"), greet: i18nKey("打招呼"), drag: i18nKey("被拖动"), peek: i18nKey("贴边偷看"), worry: i18nKey("担心"), sad: i18nKey("沮丧"),
  error: i18nKey("出错"), sleep: i18nKey("睡着"), reset: i18nKey("额度重置"), wait: i18nKey("等待额度"), relay: i18nKey("转发中"),
}

/** 每个表情的触发条件（表情库预览面板的说明文字） */
export const BOT_TRIGGERS: Record<BotExpr, string> = {
  idle: i18nKey("没有会话写入 Token"),
  look: i18nKey("指针悬停在胶囊上"),
  work: i18nKey("有会话正在写入 Token"),
  refresh: i18nKey("手动或定时刷新额度"),
  happy: i18nKey("一段输出结束（增量提示收起）"),
  surprise: i18nKey("单段新增 ≥ 50k Token"),
  greet: i18nKey("双击展开胶囊"),
  drag: i18nKey("拖动窗口中"),
  peek: i18nKey("停靠在屏幕边缘且未展开"),
  worry: i18nKey("任一额度窗口 ≥ 80%，或网关拒绝请求"),
  sad: i18nKey("额度用尽（100%）"),
  error: i18nKey("额度查询失败或连接过期"),
  sleep: i18nKey("未连接，或 30 分钟内没有活动"),
  reset: i18nKey("额度窗口刚重置"),
  wait: i18nKey("自动化任务在等额度恢复"),
  relay: i18nKey("请求正在经模型入口转发"),
}

export interface BotInput {
  /** 有可用连接；false 表示未连接，bot 睡着 */
  connected: boolean
  /** 额度查询失败或连接过期 */
  queryFailed: boolean
  /** 各额度窗口的已用百分比；未知为 null，不当作 0 */
  quotaUsed: (number | null)[]
  dragging: boolean
  /** 自动化任务在等额度恢复 */
  waiting?: boolean
  refreshing: boolean
  /** 来源有可信运行状态，且有会话正在写入 Token */
  working: boolean
  /** 正在显示的一次性表情 */
  shot?: BotShot | null
  /** 距离最近一次会话写入或网关请求的毫秒数；未知按刚活跃处理 */
  inactiveMs?: number
  /** 停靠在屏幕边缘 */
  docked?: boolean
  hover?: boolean
  /** 模型入口：请求转发中 / 刚转发成功 / 被网关拒绝 */
  relay?: "in" | "ok" | "rejected" | null
  /** 额度预警阈值（R2-I-04，默认 80%） */
  warnThreshold?: number
}

export interface BotResult {
  expr: BotExpr
  reason: string
}

export function botExpression(input: BotInput): BotResult {
  const warnAt = input.warnThreshold ?? 80
  const known = input.quotaUsed.filter((value): value is number => value !== null)
  if (input.connected && input.queryFailed) return { expr: "error", reason: t("额度查询失败") }
  if (input.relay === "rejected") return { expr: "worry", reason: t("网关拒绝了请求") }
  if (known.some((value) => value >= 100)) return { expr: "sad", reason: t("额度用尽（100%）") }
  if (input.dragging) return { expr: "drag", reason: t("拖动窗口中") }
  if (known.some((value) => value >= warnAt)) return { expr: "worry", reason: t("任一额度窗口 ≥ {percent}%", { percent: warnAt }) }
  if (input.waiting) return { expr: "wait", reason: t("自动化任务在等额度恢复") }
  if (input.refreshing) return { expr: "refresh", reason: t("正在刷新额度") }
  if (input.relay === "in") return { expr: "relay", reason: t("请求正在经模型入口转发") }
  if (input.relay === "ok") return { expr: "happy", reason: t("转发成功") }
  if (input.working) return { expr: "work", reason: t("有会话正在写入 Token") }
  const shot = input.shot ?? null
  if (shot && shot !== "greet") return { expr: shot, reason: t(SHOT_REASON[shot]) }
  if (!input.connected) return { expr: "sleep", reason: t("未连接") }
  if ((input.inactiveMs ?? 0) >= SLEEP_AFTER_MS) return { expr: "sleep", reason: t("30 分钟内没有会话写入与网关请求") }
  if (shot) return { expr: shot, reason: t(SHOT_REASON[shot]) }
  if (input.docked) return { expr: "peek", reason: t("贴边停靠") }
  if (input.hover) return { expr: "look", reason: t("指针悬停在胶囊上") }
  return { expr: "idle", reason: t("没有会话写入 Token") }
}

const SHOT_REASON: Record<BotShot, string> = {
  happy: i18nKey("本段输出结束"),
  surprise: i18nKey("单段新增 ≥ 50k Token"),
  greet: i18nKey("双击展开"),
  reset: i18nKey("额度窗口刚重置"),
}

/** 一次性表情的停留时长 */
export const SHOT_MS: Record<BotShot, number> = { happy: 1200, surprise: 900, greet: 900, reset: 1400 }

/**
 * 额度窗口刚重置：已用比例从高位回到低位。
 * 两次读数都要是已知值，且按窗口标识对齐，新增或缺失的窗口不判定。
 */
export function quotaJustReset(prev: Record<string, number | null>, next: Record<string, number | null>): boolean {
  return Object.keys(next).some((key) => {
    const before = prev[key], after = next[key]
    return before != null && after != null && before - after >= 40 && after <= 20
  })
}
