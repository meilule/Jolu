import type { IconName } from "@/icons"
import type { IslandHitRectDto } from "./api.ts"
import { i18nKey, t } from "../i18n/core.ts"

/**
 * 独立 Bot 圆球 360° 环形技能轮盘数据与几何计算（I-26）。
 *
 * 300×300 固定透明舞台零改窗：
 * - 收起态仅上报中心 76×76 圆形 HitRect（四周桌面完全穿透）；
 * - 轮盘 / 工具激活态上报 286×286 圆形 HitRect，无闪烁切换。
 */

export const ORB_STAGE_SIZE = 300
export const ORB_CENTER = ORB_STAGE_SIZE / 2
export const ORB_IDLE_HIT_DIAMETER = 76
export const ORB_WHEEL_HIT_DIAMETER = 286
export const WHEEL_RING_RADIUS = 104
export const WHEEL_INNER_DEADZONE = 36
export const WHEEL_OUTER_LIMIT = 146

export type OrbDeckId = "ai" | "pet" | "life"

export type OrbSkillId =
  // Deck 1: AI 效能主盘
  | "checkin"
  | "refresh"
  | "toggle_relay"
  | "open_session"
  | "new_automation"
  | "recall_orb"
  // Deck 2: 桌宠互动盘
  | "feed_coffee"
  | "cycle_accessory"
  | "breath_478"
  | "food_spinner"
  | "flip_confetti"
  | "toggle_nap"
  // Deck 3: 日常生活盘
  | "mirror"
  | "ring_timer"
  | "eyedropper"
  | "white_noise"
  | "quick_note"
  | "perch_taskbar"

export interface OrbSkillSlot {
  id: OrbSkillId
  label: string
  hint: string
  /** 对应 `@/icons` 的语义图标名 */
  icon: IconName
  accent?: "primary" | "info" | "warn" | "purple"
  active?: boolean
}

export interface OrbWheelDeck {
  id: OrbDeckId
  title: string
  badge: string
  slots: OrbSkillSlot[]
}

export const WHEEL_DECKS: readonly { id: OrbDeckId; title: string; badge: string }[] = [
  { id: "ai", title: i18nKey("AI 效能盘"), badge: "01" },
  { id: "pet", title: i18nKey("桌宠互动盘"), badge: "02" },
  { id: "life", title: i18nKey("日常生活盘"), badge: "03" },
]

export const DEFAULT_DECK_SKILL_IDS: Record<OrbDeckId, readonly OrbSkillId[]> = {
  ai: ["checkin", "refresh", "toggle_relay", "open_session", "new_automation", "recall_orb"],
  pet: ["feed_coffee", "cycle_accessory", "breath_478", "food_spinner", "flip_confetti", "toggle_nap"],
  life: ["mirror", "ring_timer", "eyedropper", "white_noise", "quick_note", "perch_taskbar"],
}

export interface OrbSkillContext {
  relayRunning: boolean
  napping: boolean
  noiseOn: boolean
  accessoryLabel?: string
  timerLabel?: string | null
}

export type OrbDeckCustomMap = Partial<Record<OrbDeckId, readonly { skillId: OrbSkillId; enabled: boolean }[]>>

export function buildOrbSkillCatalog(ctx: OrbSkillContext): Record<OrbSkillId, OrbSkillSlot> {
  return {
    checkin: { id: "checkin", label: t("全部签到"), hint: t("一键领取今日可签到账号"), icon: "gift", accent: "primary" },
    refresh: { id: "refresh", label: t("刷新额度"), hint: t("立即刷新所有账号额度"), icon: "refresh", accent: "info" },
    toggle_relay: {
      id: "toggle_relay",
      label: ctx.relayRunning ? t("停止中转") : t("开启中转"),
      hint: ctx.relayRunning ? t("切回只读观察模式") : t("启用本地统一模型中转"),
      icon: "navGateway",
      accent: ctx.relayRunning ? "warn" : "primary",
      active: ctx.relayRunning,
    },
    open_session: { id: "open_session", label: t("打开会话"), hint: t("直达最近活跃会话线程"), icon: "navSessions" },
    new_automation: { id: "new_automation", label: t("建自动化"), hint: t("基于当前上下文新建任务"), icon: "calendar" },
    recall_orb: { id: "recall_orb", label: t("吸回主岛"), hint: t("回到胶囊并缓存 120 秒"), icon: "dock" },
    feed_coffee: { id: "feed_coffee", label: t("投喂咖啡"), hint: t("给小 Bot 来杯美式回血"), icon: "coffee", accent: "warn" },
    cycle_accessory: {
      id: "cycle_accessory",
      label: ctx.accessoryLabel ? t("装扮·{label}", { label: ctx.accessoryLabel }) : t("换装扮"),
      hint: t("切换皇冠 / 墨镜 / 猫耳 / 耳机"),
      icon: "crown",
      accent: "purple",
    },
    breath_478: { id: "breath_478", label: t("478 呼吸"), hint: t("圆环化身 4-7-8 慢呼吸引导"), icon: "activity", accent: "info" },
    food_spinner: { id: "food_spinner", label: t("吃啥转盘"), hint: t("外环物理旋转抽签今天吃啥"), icon: "shuffle", accent: "warn" },
    flip_confetti: { id: "flip_confetti", label: t("翻滚撒花"), hint: t("360° 空中翻滚庆祝撒花"), icon: "celebrate", accent: "primary" },
    toggle_nap: {
      id: "toggle_nap",
      label: ctx.napping ? t("叫醒 Bot") : t("小憩打盹"),
      hint: ctx.napping ? t("结束打盹恢复盯鼠标") : t("眯眼 Zzz 安静休眠"),
      icon: "dark",
      active: ctx.napping,
    },
    mirror: { id: "mirror", label: t("照镜子"), hint: t("圆心翻面变圆形摄像头预览镜"), icon: "eye", accent: "info" },
    ring_timer: {
      id: "ring_timer",
      label: ctx.timerLabel ?? t("拨圈定时"),
      hint: t("快速设定专注番茄钟"),
      icon: "clock",
      accent: "warn",
      active: Boolean(ctx.timerLabel),
    },
    eyedropper: { id: "eyedropper", label: t("屏幕取色"), hint: t("吸取屏幕任意像素 HEX 并复制"), icon: "palette", accent: "purple" },
    white_noise: {
      id: "white_noise",
      label: ctx.noiseOn ? t("关闭白噪") : t("专注白噪"),
      hint: t("纯本地柔和雨声白噪音"),
      icon: ctx.noiseOn ? "pause" : "play",
      accent: "primary",
      active: ctx.noiseOn,
    },
    quick_note: { id: "quick_note", label: t("闪念便签"), hint: t("随手记一条灵感自动本地保存"), icon: "edit" },
    perch_taskbar: { id: "perch_taskbar", label: t("坐任务栏"), hint: t("优雅落到屏幕底部任务栏顶边"), icon: "panelBottom" },
  }
}

export function buildOrbWheelDecks(ctx: OrbSkillContext, customDecks?: OrbDeckCustomMap): OrbWheelDeck[] {
  const catalog = buildOrbSkillCatalog(ctx)
  return WHEEL_DECKS.map((meta) => {
    const custom = customDecks?.[meta.id]
    if (!custom || custom.length === 0) {
      return {
        id: meta.id,
        title: t(meta.title),
        badge: meta.badge,
        slots: DEFAULT_DECK_SKILL_IDS[meta.id].map((id) => catalog[id]),
      }
    }
    const resolved = custom.filter((s) => s.enabled && Boolean(catalog[s.skillId])).map((s) => catalog[s.skillId])
    const fallbackFirst = custom[0] && catalog[custom[0].skillId]
    const slots = resolved.length > 0
      ? resolved
      : [fallbackFirst ?? catalog[DEFAULT_DECK_SKILL_IDS[meta.id][0]]]
    return {
      id: meta.id,
      title: t(meta.title),
      badge: meta.badge,
      slots,
    }
  })
}

export function cycleDeckIndex(current: number, delta: number, total = WHEEL_DECKS.length): number {
  if (total <= 0) return 0
  const step = delta >= 0 ? 1 : -1
  return (current + step + total) % total
}

/** 计算吃啥转盘下一次旋转的目标累计角度（顺时针，保证 targetIndex 精确停在正上方 12 点指针下）。 */
export function computeNextSpinAngle(
  currentAngle: number,
  targetIndex: number,
  totalCount: number,
  extraTurns = 3,
): number {
  if (totalCount <= 0) return currentAngle
  const sector = 360 / totalCount
  const normalizedIdx = ((targetIndex % totalCount) + totalCount) % totalCount
  const desiredMod = ((360 - normalizedIdx * sector) % 360 + 360) % 360
  const currentMod = ((currentAngle % 360) + 360) % 360
  const delta = (desiredMod - currentMod + 360) % 360
  return currentAngle + Math.max(1, extraTurns) * 360 + delta
}

/** 计算第 index 个槽位在 300×300 舞台中的圆心坐标（0 号位于正上方 -90°，顺时针均分）。 */
export function radialSlotPosition(
  index: number,
  total: number,
  radius = WHEEL_RING_RADIUS,
  center = ORB_CENTER,
): { x: number; y: number; angleDeg: number } {
  const angleDeg = -90 + (360 / total) * index
  const rad = (angleDeg * Math.PI) / 180
  return {
    x: center + Math.cos(rad) * radius,
    y: center + Math.sin(rad) * radius,
    angleDeg,
  }
}

/** 360° 扇区命中检测：中心死区内返回 null，环形区域内返回夹角最近的槽位 id。 */
export function pickRadialSlot(
  px: number,
  py: number,
  slots: readonly OrbSkillSlot[],
  center = ORB_CENTER,
): OrbSkillId | null {
  if (slots.length === 0) return null
  const dx = px - center
  const dy = py - center
  const dist = Math.hypot(dx, dy)
  if (dist < WHEEL_INNER_DEADZONE || dist > WHEEL_OUTER_LIMIT) return null
  // 将 -90°（正上方）映射为 0°，顺时针 0~360°
  const deg = ((Math.atan2(dy, dx) * 180) / Math.PI + 90 + 360) % 360
  const sector = 360 / slots.length
  const idx = Math.floor(((deg + sector / 2) % 360) / sector) % slots.length
  return slots[idx]?.id ?? null
}

export type OrbHitMode = "idle" | "wheel" | "utility"

/** 返回单舞台窗口的圆形 HitRect，供后端 `pointer.rs` 精确控制鼠标穿透。 */
export function computeOrbHitRects(mode: OrbHitMode): IslandHitRectDto[] {
  const diameter = mode === "idle" ? ORB_IDLE_HIT_DIAMETER : ORB_WHEEL_HIT_DIAMETER
  const offset = (ORB_STAGE_SIZE - diameter) / 2
  const radius = diameter / 2
  return [
    {
      x: offset,
      y: offset,
      width: diameter,
      height: diameter,
      radii: [radius, radius, radius, radius],
    },
  ]
}
