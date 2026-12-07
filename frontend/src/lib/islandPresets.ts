import { DEFAULT_ISLAND_LINKAGE, type IslandLinkageDto } from "./api.ts"
import { i18nKey, t } from "../i18n/core.ts"

export type CapsulePresetId = "default" | "focus" | "minimal"
export type DetectedCapsulePreset = CapsulePresetId | "custom"

export interface CapsulePresetSpec {
  id: CapsulePresetId
  title: string
  badge: string
  desc: string
  barWidth: number
  showBubble: boolean
  patch: Pick<
    IslandLinkageDto,
    | "show_route_flow"
    | "route_feedback"
    | "signals"
    | "multi_tool_stack"
    | "quota_suggest_fallback"
    | "automation_bubble"
    | "props_theater"
    | "milestone_confetti"
    | "poke_reaction"
    | "daily_recap"
  >
}

export const CAPSULE_PRESETS: CapsulePresetSpec[] = [
  {
    id: "default",
    title: i18nKey("灵动默认"),
    badge: i18nKey("推荐"),
    desc: i18nKey("实时流向、额度预警与 Bot 互动全部开启，体验完整"),
    barWidth: 74,
    showBubble: true,
    patch: {
      show_route_flow: true,
      route_feedback: true,
      signals: true,
      multi_tool_stack: true,
      quota_suggest_fallback: true,
      automation_bubble: true,
      props_theater: true,
      milestone_confetti: true,
      poke_reaction: true,
      daily_recap: true,
    },
  },
  {
    id: "focus",
    title: i18nKey("专注编码"),
    badge: i18nKey("低打扰"),
    desc: i18nKey("保留路由流向与额度预警，关闭彩带、剧场与戳一戳"),
    barWidth: 62,
    showBubble: false,
    patch: {
      show_route_flow: true,
      route_feedback: true,
      signals: true,
      multi_tool_stack: true,
      quota_suggest_fallback: true,
      automation_bubble: true,
      props_theater: false,
      milestone_confetti: false,
      poke_reaction: false,
      daily_recap: false,
    },
  },
  {
    id: "minimal",
    title: i18nKey("极简安静"),
    badge: i18nKey("极简"),
    desc: i18nKey("仅留 Bot 额度双环与今日 Token，最轻巧的桌面常驻"),
    barWidth: 42,
    showBubble: false,
    patch: {
      show_route_flow: false,
      route_feedback: false,
      signals: false,
      multi_tool_stack: false,
      quota_suggest_fallback: false,
      automation_bubble: false,
      props_theater: false,
      milestone_confetti: false,
      poke_reaction: false,
      daily_recap: false,
    },
  },
]

const PRESET_KEYS: (keyof CapsulePresetSpec["patch"])[] = [
  "show_route_flow",
  "route_feedback",
  "multi_tool_stack",
  "quota_suggest_fallback",
  "automation_bubble",
  "props_theater",
  "milestone_confetti",
  "poke_reaction",
  "daily_recap",
]

export function detectCapsulePreset(linkage: IslandLinkageDto): DetectedCapsulePreset {
  for (const preset of CAPSULE_PRESETS) {
    const matched = PRESET_KEYS.every((key) => Boolean(linkage[key]) === Boolean(preset.patch[key]))
    if (matched) return preset.id
  }
  return "custom"
}

export function capsulePresetLabel(id: DetectedCapsulePreset): string {
  if (id === "custom") return t("自定义")
  const title = CAPSULE_PRESETS.find((preset) => preset.id === id)?.title
  return title ? t(title) : t("自定义")
}

export function capsulePresetPatch(id: CapsulePresetId): Partial<IslandLinkageDto> {
  const preset = CAPSULE_PRESETS.find((item) => item.id === id)
  return preset ? { ...preset.patch } : {}
}

export function capsuleBotAnyEnabled(linkage: IslandLinkageDto): boolean {
  return Boolean(
    linkage.props_theater ||
      linkage.milestone_confetti ||
      linkage.poke_reaction ||
      linkage.daily_recap,
  )
}

export function capsuleBotToggleAllPatch(on: boolean): Partial<IslandLinkageDto> {
  return {
    props_theater: on,
    milestone_confetti: on,
    poke_reaction: on,
    daily_recap: on,
  }
}

export function capsuleDefaultLinkagePatch(): Partial<IslandLinkageDto> {
  return {
    show_route_flow: DEFAULT_ISLAND_LINKAGE.show_route_flow,
    route_feedback: DEFAULT_ISLAND_LINKAGE.route_feedback,
    signals: DEFAULT_ISLAND_LINKAGE.signals,
    multi_tool_stack: DEFAULT_ISLAND_LINKAGE.multi_tool_stack,
    quota_warn_percent: DEFAULT_ISLAND_LINKAGE.quota_warn_percent,
    quota_suggest_fallback: DEFAULT_ISLAND_LINKAGE.quota_suggest_fallback,
    automation_bubble: DEFAULT_ISLAND_LINKAGE.automation_bubble,
    props_theater: DEFAULT_ISLAND_LINKAGE.props_theater,
    milestone_confetti: DEFAULT_ISLAND_LINKAGE.milestone_confetti,
    poke_reaction: DEFAULT_ISLAND_LINKAGE.poke_reaction,
    daily_recap: DEFAULT_ISLAND_LINKAGE.daily_recap,
    bot_orb_enabled: DEFAULT_ISLAND_LINKAGE.bot_orb_enabled,
    bot_orb_sound: DEFAULT_ISLAND_LINKAGE.bot_orb_sound,
    bot_orb_touch_play: DEFAULT_ISLAND_LINKAGE.bot_orb_touch_play,
    bot_orb_auto_hide: DEFAULT_ISLAND_LINKAGE.bot_orb_auto_hide,
  }
}
