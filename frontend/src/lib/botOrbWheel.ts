import type { IconName } from "@/icons"
import type { IslandHitRectDto } from "./api.ts"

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
  { id: "ai", title: "AI 效能盘", badge: "01" },
  { id: "pet", title: "桌宠互动盘", badge: "02" },
  { id: "life", title: "日常生活盘", badge: "03" },
]

export function buildOrbWheelDecks(ctx: {
  relayRunning: boolean
  napping: boolean
  noiseOn: boolean
  accessoryLabel?: string
  timerLabel?: string | null
}): OrbWheelDeck[] {
  return [
    {
      id: "ai",
      title: "AI 效能盘",
      badge: "01",
      slots: [
        { id: "checkin", label: "全部签到", hint: "一键领取今日可签到账号", icon: "gift", accent: "primary" },
        { id: "refresh", label: "刷新额度", hint: "立即刷新所有账号额度", icon: "refresh", accent: "info" },
        {
          id: "toggle_relay",
          label: ctx.relayRunning ? "停止中转" : "开启中转",
          hint: ctx.relayRunning ? "切回只读观察模式" : "启用本地统一模型中转",
          icon: "navGateway",
          accent: ctx.relayRunning ? "warn" : "primary",
          active: ctx.relayRunning,
        },
        { id: "open_session", label: "打开会话", hint: "直达最近活跃会话线程", icon: "navSessions" },
        { id: "new_automation", label: "建自动化", hint: "基于当前上下文新建任务", icon: "calendar" },
        { id: "recall_orb", label: "吸回主岛", hint: "回到胶囊并缓存 120 秒", icon: "dock" },
      ],
    },
    {
      id: "pet",
      title: "桌宠互动盘",
      badge: "02",
      slots: [
        { id: "feed_coffee", label: "投喂咖啡", hint: "给小 Bot 来杯美式回血", icon: "coffee", accent: "warn" },
        {
          id: "cycle_accessory",
          label: ctx.accessoryLabel ? `装扮·${ctx.accessoryLabel}` : "换装扮",
          hint: "切换皇冠 / 墨镜 / 猫耳 / 耳机",
          icon: "crown",
          accent: "purple",
        },
        { id: "breath_478", label: "478 呼吸", hint: "圆环化身 4-7-8 慢呼吸引导", icon: "activity", accent: "info" },
        { id: "food_spinner", label: "吃啥转盘", hint: "外环物理旋转抽签今天吃啥", icon: "shuffle", accent: "warn" },
        { id: "flip_confetti", label: "翻滚撒花", hint: "360° 空中翻滚庆祝撒花", icon: "celebrate", accent: "primary" },
        {
          id: "toggle_nap",
          label: ctx.napping ? "叫醒 Bot" : "小憩打盹",
          hint: ctx.napping ? "结束打盹恢复盯鼠标" : "眯眼 Zzz 安静休眠",
          icon: "dark",
          active: ctx.napping,
        },
      ],
    },
    {
      id: "life",
      title: "日常生活盘",
      badge: "03",
      slots: [
        { id: "mirror", label: "照镜子", hint: "圆心翻面变圆形摄像头预览镜", icon: "eye", accent: "info" },
        {
          id: "ring_timer",
          label: ctx.timerLabel ?? "拨圈定时",
          hint: "快速设定 5m / 15m / 25m 番茄钟",
          icon: "clock",
          accent: "warn",
          active: Boolean(ctx.timerLabel),
        },
        { id: "eyedropper", label: "屏幕取色", hint: "吸取屏幕任意像素 HEX 并复制", icon: "palette", accent: "purple" },
        {
          id: "white_noise",
          label: ctx.noiseOn ? "关闭白噪" : "专注白噪",
          hint: "纯本地柔和雨声白噪音",
          icon: ctx.noiseOn ? "pause" : "play",
          accent: "primary",
          active: ctx.noiseOn,
        },
        { id: "quick_note", label: "闪念便签", hint: "随手记一条灵感自动本地保存", icon: "edit" },
        { id: "perch_taskbar", label: "坐任务栏", hint: "优雅落到屏幕底部任务栏顶边", icon: "panelBottom" },
      ],
    },
  ]
}

export function cycleDeckIndex(current: number, delta: number, total = WHEEL_DECKS.length): number {
  if (total <= 0) return 0
  const step = delta >= 0 ? 1 : -1
  return (current + step + total) % total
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
