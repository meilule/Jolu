import { i18nKey } from "../i18n/core.ts"
import { DEFAULT_DECK_SKILL_IDS, type OrbDeckId, type OrbSkillId } from "./botOrbWheel.ts"

export type OrbAccessory = "none" | "crown" | "sunglasses" | "cat" | "headphones"
export type OrbDiameter = 56 | 68 | 80
export type OrbBreathPattern = "4-7-8" | "4-4-4" | "4-2-6"
export type OrbPhysicsPreset = "sensitive" | "standard" | "steady"
export type OrbWheelHoldMs = 260 | 380 | 500

export interface OrbWheelSlotConfig {
  skillId: OrbSkillId
  enabled: boolean
}

export interface BotOrbConfig {
  decks: Record<OrbDeckId, OrbWheelSlotConfig[]>
  accessory: OrbAccessory
  diameter: OrbDiameter
  petEnabled: boolean
  shakeDizzyEnabled: boolean
  tripleFlipEnabled: boolean
  foodOptions: string[]
  timerPresets: number[]
  defaultTimerMinutes: number
  breathPattern: OrbBreathPattern
  mirrorFlipped: boolean
  physicsPreset: OrbPhysicsPreset
  pullThresholdPx: number
  recallRadiusPx: number
  wheelHoldMs: OrbWheelHoldMs
}

export const BOT_ORB_CONFIG_STORAGE_KEY = "jolu.botOrb.config.v1"
export const LEGACY_ACCESSORY_STORAGE_KEY = "jolu.botOrb.accessory.v1"
export const LEGACY_FOOD_STORAGE_KEY = "jolu.botOrb.foodOptions.v1"
export const PENDING_ISLAND_TAB_KEY = "jolu.island.pendingStudioTab"
export const BOT_ORB_CONFIG_EVENT = "jolu:bot-orb-config"

export const ORB_ACCESSORIES: readonly { id: OrbAccessory; label: string }[] = [
  { id: "none", label: i18nKey("原版") },
  { id: "crown", label: i18nKey("皇冠") },
  { id: "sunglasses", label: i18nKey("墨镜") },
  { id: "cat", label: i18nKey("猫耳") },
  { id: "headphones", label: i18nKey("耳机") },
]

export const DEFAULT_FOOD_OPTIONS: readonly string[] = [
  i18nKey("日式拉面"),
  i18nKey("麻辣烫"),
  i18nKey("烤肉拌饭"),
  i18nKey("轻食沙拉"),
  i18nKey("手打汉堡"),
  i18nKey("广式煲仔饭"),
  i18nKey("牛肉火锅"),
  i18nKey("螺蛳粉"),
]

export const DEFAULT_TIMER_PRESETS: readonly number[] = [5, 15, 25, 45]

export const ORB_BREATH_PATTERNS: Record<
  OrbBreathPattern,
  {
    id: OrbBreathPattern
    label: string
    phases: readonly { label: string; seconds: number; scale: number; color: string }[]
  }
> = {
  "4-7-8": {
    id: "4-7-8",
    label: i18nKey("4-7-8 助眠"),
    phases: [
      { label: i18nKey("吸气"), seconds: 4, scale: 1.24, color: "var(--pn-capsule-green)" },
      { label: i18nKey("屏息"), seconds: 7, scale: 1.24, color: "var(--pn-capsule-orange)" },
      { label: i18nKey("慢呼"), seconds: 8, scale: 0.88, color: "var(--pn-capsule-cyan)" },
    ],
  },
  "4-4-4": {
    id: "4-4-4",
    label: i18nKey("4-4-4 箱式专注"),
    phases: [
      { label: i18nKey("吸气"), seconds: 4, scale: 1.22, color: "var(--pn-capsule-green)" },
      { label: i18nKey("稳息"), seconds: 4, scale: 1.22, color: "var(--pn-capsule-orange)" },
      { label: i18nKey("慢呼"), seconds: 4, scale: 0.9, color: "var(--pn-capsule-cyan)" },
    ],
  },
  "4-2-6": {
    id: "4-2-6",
    label: i18nKey("4-2-6 轻缓放松"),
    phases: [
      { label: i18nKey("吸气"), seconds: 4, scale: 1.2, color: "var(--pn-capsule-green)" },
      { label: i18nKey("停顿"), seconds: 2, scale: 1.2, color: "var(--pn-capsule-orange)" },
      { label: i18nKey("深呼"), seconds: 6, scale: 0.86, color: "var(--pn-capsule-cyan)" },
    ],
  },
}

export const BOT_ORB_PHYSICS_PRESETS: Record<
  OrbPhysicsPreset,
  { id: OrbPhysicsPreset; label: string; pullThresholdPx: number; recallRadiusPx: number }
> = {
  sensitive: { id: "sensitive", label: i18nKey("灵敏"), pullThresholdPx: 26, recallRadiusPx: 76 },
  standard: { id: "standard", label: i18nKey("标准"), pullThresholdPx: 36, recallRadiusPx: 60 },
  steady: { id: "steady", label: i18nKey("稳重"), pullThresholdPx: 48, recallRadiusPx: 48 },
}

const VALID_SKILL_IDS = new Set<OrbSkillId>([
  ...DEFAULT_DECK_SKILL_IDS.ai,
  ...DEFAULT_DECK_SKILL_IDS.pet,
  ...DEFAULT_DECK_SKILL_IDS.life,
])

function defaultDeckSlots(deckId: OrbDeckId): OrbWheelSlotConfig[] {
  return DEFAULT_DECK_SKILL_IDS[deckId].map((skillId) => ({ skillId, enabled: true }))
}

export function createDefaultBotOrbConfig(): BotOrbConfig {
  return {
    decks: {
      ai: defaultDeckSlots("ai"),
      pet: defaultDeckSlots("pet"),
      life: defaultDeckSlots("life"),
    },
    accessory: "none",
    diameter: 68,
    petEnabled: true,
    shakeDizzyEnabled: true,
    tripleFlipEnabled: true,
    foodOptions: [...DEFAULT_FOOD_OPTIONS],
    timerPresets: [...DEFAULT_TIMER_PRESETS],
    defaultTimerMinutes: 25,
    breathPattern: "4-7-8",
    mirrorFlipped: true,
    physicsPreset: "standard",
    pullThresholdPx: 36,
    recallRadiusPx: 60,
    wheelHoldMs: 260,
  }
}

export function nextOrbAccessory(current: OrbAccessory): { id: OrbAccessory; label: string } {
  const idx = ORB_ACCESSORIES.findIndex((a) => a.id === current)
  return ORB_ACCESSORIES[(idx + 1) % ORB_ACCESSORIES.length]
}

export function applyOrbPhysicsPreset(
  preset: OrbPhysicsPreset,
): Pick<BotOrbConfig, "physicsPreset" | "pullThresholdPx" | "recallRadiusPx"> {
  const spec = BOT_ORB_PHYSICS_PRESETS[preset] ?? BOT_ORB_PHYSICS_PRESETS.standard
  return {
    physicsPreset: spec.id,
    pullThresholdPx: spec.pullThresholdPx,
    recallRadiusPx: spec.recallRadiusPx,
  }
}

function normalizeDeck(raw: unknown, deckId: OrbDeckId): OrbWheelSlotConfig[] {
  const fallback = defaultDeckSlots(deckId)
  if (!Array.isArray(raw) || raw.length !== 6) return fallback
  const mapped: OrbWheelSlotConfig[] = []
  for (let i = 0; i < 6; i += 1) {
    const item = raw[i] as { skillId?: unknown; enabled?: unknown } | null
    const id = typeof item?.skillId === "string" && VALID_SKILL_IDS.has(item.skillId as OrbSkillId)
      ? (item.skillId as OrbSkillId)
      : fallback[i].skillId
    mapped.push({ skillId: id, enabled: item?.enabled !== false })
  }
  return mapped
}

export function normalizeBotOrbConfig(raw: unknown): BotOrbConfig {
  const base = createDefaultBotOrbConfig()
  if (!raw || typeof raw !== "object") return base
  const obj = raw as Partial<BotOrbConfig>

  const accessory = ORB_ACCESSORIES.some((a) => a.id === obj.accessory) ? obj.accessory! : base.accessory
  const diameter: OrbDiameter = obj.diameter === 56 || obj.diameter === 68 || obj.diameter === 80 ? obj.diameter : base.diameter
  const breathPattern: OrbBreathPattern =
    obj.breathPattern && obj.breathPattern in ORB_BREATH_PATTERNS ? obj.breathPattern : base.breathPattern
  const wheelHoldMs: OrbWheelHoldMs =
    obj.wheelHoldMs === 260 || obj.wheelHoldMs === 380 || obj.wheelHoldMs === 500 ? obj.wheelHoldMs : base.wheelHoldMs

  const foodList = Array.isArray(obj.foodOptions)
    ? [...new Set(obj.foodOptions.map((x) => (typeof x === "string" ? x.trim() : "")).filter(Boolean))].slice(0, 12)
    : []
  const foodOptions = foodList.length >= 2 ? foodList : base.foodOptions

  const timerList = Array.isArray(obj.timerPresets)
    ? [...new Set(obj.timerPresets.map((n) => Math.round(Number(n))).filter((n) => Number.isFinite(n) && n >= 1 && n <= 120))]
        .sort((a, b) => a - b)
        .slice(0, 5)
    : []
  const timerPresets = timerList.length >= 2 ? timerList : base.timerPresets
  const defaultTimerMinutes =
    typeof obj.defaultTimerMinutes === "number" && timerPresets.includes(obj.defaultTimerMinutes)
      ? obj.defaultTimerMinutes
      : timerPresets[0]

  const physicsPreset: OrbPhysicsPreset =
    obj.physicsPreset === "sensitive" || obj.physicsPreset === "standard" || obj.physicsPreset === "steady"
      ? obj.physicsPreset
      : base.physicsPreset
  const pullThresholdPx =
    typeof obj.pullThresholdPx === "number" && Number.isFinite(obj.pullThresholdPx)
      ? Math.max(20, Math.min(64, Math.round(obj.pullThresholdPx)))
      : BOT_ORB_PHYSICS_PRESETS[physicsPreset].pullThresholdPx
  const recallRadiusPx =
    typeof obj.recallRadiusPx === "number" && Number.isFinite(obj.recallRadiusPx)
      ? Math.max(36, Math.min(96, Math.round(obj.recallRadiusPx)))
      : BOT_ORB_PHYSICS_PRESETS[physicsPreset].recallRadiusPx

  return {
    decks: {
      ai: normalizeDeck(obj.decks?.ai, "ai"),
      pet: normalizeDeck(obj.decks?.pet, "pet"),
      life: normalizeDeck(obj.decks?.life, "life"),
    },
    accessory,
    diameter,
    petEnabled: obj.petEnabled !== false,
    shakeDizzyEnabled: obj.shakeDizzyEnabled !== false,
    tripleFlipEnabled: obj.tripleFlipEnabled !== false,
    foodOptions,
    timerPresets,
    defaultTimerMinutes,
    breathPattern,
    mirrorFlipped: obj.mirrorFlipped !== false,
    physicsPreset,
    pullThresholdPx,
    recallRadiusPx,
    wheelHoldMs,
  }
}

export function moveBotOrbSlot(
  config: BotOrbConfig,
  deckId: OrbDeckId,
  index: number,
  delta: -1 | 1,
): BotOrbConfig {
  const list = [...config.decks[deckId]]
  const target = (index + delta + list.length) % list.length
  if (index < 0 || index >= list.length || target === index) return config
  ;[list[index], list[target]] = [list[target], list[index]]
  return { ...config, decks: { ...config.decks, [deckId]: list } }
}

export function updateBotOrbSlot(
  config: BotOrbConfig,
  deckId: OrbDeckId,
  index: number,
  patch: Partial<OrbWheelSlotConfig>,
): BotOrbConfig {
  const list = [...config.decks[deckId]]
  if (index < 0 || index >= list.length) return config
  list[index] = { ...list[index], ...patch }
  return { ...config, decks: { ...config.decks, [deckId]: list } }
}

export function resetBotOrbDeck(config: BotOrbConfig, deckId: OrbDeckId): BotOrbConfig {
  return { ...config, decks: { ...config.decks, [deckId]: defaultDeckSlots(deckId) } }
}

export function readBotOrbConfig(): BotOrbConfig {
  if (typeof window === "undefined") return createDefaultBotOrbConfig()
  try {
    const raw = window.localStorage.getItem(BOT_ORB_CONFIG_STORAGE_KEY)
    if (raw) return normalizeBotOrbConfig(JSON.parse(raw))
    const seed: Partial<BotOrbConfig> = {}
    const legacyAcc = window.localStorage.getItem(LEGACY_ACCESSORY_STORAGE_KEY)
    if (legacyAcc && ORB_ACCESSORIES.some((a) => a.id === legacyAcc)) {
      seed.accessory = legacyAcc as OrbAccessory
    }
    const legacyFood = window.localStorage.getItem(LEGACY_FOOD_STORAGE_KEY)
    if (legacyFood) {
      seed.foodOptions = JSON.parse(legacyFood) as string[]
    }
    return normalizeBotOrbConfig(seed)
  } catch {
    return createDefaultBotOrbConfig()
  }
}

export function writeBotOrbConfig(next: BotOrbConfig): BotOrbConfig {
  const normalized = normalizeBotOrbConfig(next)
  if (typeof window === "undefined") return normalized
  try {
    window.localStorage.setItem(BOT_ORB_CONFIG_STORAGE_KEY, JSON.stringify(normalized))
    window.localStorage.setItem(LEGACY_ACCESSORY_STORAGE_KEY, normalized.accessory)
    window.localStorage.setItem(LEGACY_FOOD_STORAGE_KEY, JSON.stringify(normalized.foodOptions))
    window.dispatchEvent(new CustomEvent(BOT_ORB_CONFIG_EVENT, { detail: normalized }))
  } catch { /* ignore */ }
  return normalized
}

export function patchBotOrbConfig(patch: Partial<BotOrbConfig>): BotOrbConfig {
  return writeBotOrbConfig({ ...readBotOrbConfig(), ...patch })
}

export function resetBotOrbConfig(): BotOrbConfig {
  return writeBotOrbConfig(createDefaultBotOrbConfig())
}
