import { useMemo, useState } from "react"
import { i18nKey, useI18n } from "@/i18n"
import {
  DEFAULT_DECK_SKILL_IDS,
  WHEEL_DECKS,
  buildOrbSkillCatalog,
  radialSlotPosition,
  type OrbDeckId,
  type OrbSkillId,
} from "@/lib/botOrbWheel"
import {
  moveBotOrbSlot,
  resetBotOrbDeck,
  updateBotOrbSlot,
  type BotOrbConfig,
} from "@/lib/botOrbConfig"
import { cn } from "@/lib/utils"
import { Bot } from "@/components/island/Bot"
import { OrbAccessoryOverlay } from "@/components/island/OrbUtilities"
import { SectionCard } from "@/components/island/demo"
import { demoRings } from "@/components/island/demo/demoShared"
import { Icon } from "@/icons"
import { Button, Select, Switch, Tabs, type SelectOption } from "@/ui"
import "@/components/island/capsule.css"

const ORB_SKILL_SHORT_LABELS: Record<OrbSkillId, string> = {
  checkin: i18nKey("签到"),
  refresh: i18nKey("刷新"),
  toggle_relay: i18nKey("中转"),
  open_session: i18nKey("会话"),
  new_automation: i18nKey("自动"),
  recall_orb: i18nKey("回巢"),
  feed_coffee: i18nKey("投喂"),
  cycle_accessory: i18nKey("换装"),
  breath_478: i18nKey("呼吸"),
  food_spinner: i18nKey("吃啥"),
  flip_confetti: i18nKey("翻滚"),
  toggle_nap: i18nKey("小憩"),
  mirror: i18nKey("镜子"),
  ring_timer: i18nKey("定时"),
  eyedropper: i18nKey("取色"),
  white_noise: i18nKey("白噪"),
  quick_note: i18nKey("便签"),
  perch_taskbar: i18nKey("坐栏"),
}

const CLOCK_HINTS = [
  i18nKey("12 点钟"),
  i18nKey("2 点钟"),
  i18nKey("4 点钟"),
  i18nKey("6 点钟"),
  i18nKey("8 点钟"),
  i18nKey("10 点钟"),
] as const

const WHEEL_CANVAS_SIZE = 246
const WHEEL_DISC_CENTER = WHEEL_CANVAS_SIZE / 2
const EDITOR_RING_RADIUS = 77

const CAPSULE_SHELL = {
  backgroundColor: "var(--pn-capsule-fill)",
  color: "var(--pn-capsule-text)",
  borderColor: "var(--pn-capsule-rim-top)",
} as const

/** I-28 / I-29 左上核心卡：360° 三盘轮盘可视化编排器 */
export function OrbWheelEditorCard({
  config,
  onReplace,
}: {
  config: BotOrbConfig
  onReplace: (next: BotOrbConfig) => void
}) {
  const { t, locale } = useI18n()
  const [deckId, setDeckId] = useState<OrbDeckId>("pet")
  const [slotIndex, setSlotIndex] = useState(3)

  const catalog = useMemo(
    () => buildOrbSkillCatalog({ relayRunning: true, napping: false, noiseOn: false }),
    [locale],
  )
  const slots = config.decks[deckId]
  const safeIndex = Math.max(0, Math.min(slots.length - 1, slotIndex))
  const currentSlot = slots[safeIndex] ?? slots[0]
  const currentSkill = catalog[currentSlot.skillId]
  const enabledCount = slots.filter((s) => s.enabled).length
  const activeDeckMeta = WHEEL_DECKS.find((d) => d.id === deckId) ?? WHEEL_DECKS[0]

  const skillOptions: SelectOption[] = useMemo(() => {
    const groups: { deckId: OrbDeckId; prefix: string }[] = [
      { deckId: "ai", prefix: t("AI 效能") },
      { deckId: "pet", prefix: t("桌宠互动") },
      { deckId: "life", prefix: t("日常生活") },
    ]
    return groups.flatMap((g) =>
      DEFAULT_DECK_SKILL_IDS[g.deckId].map((id) => ({
        value: id,
        label: `${catalog[id].label}（${g.prefix}）`,
        hint: catalog[id].hint,
      })),
    )
  }, [catalog, t])

  const switchDeck = (nextDeck: OrbDeckId) => {
    setDeckId(nextDeck)
    setSlotIndex(0)
  }

  return (
    <SectionCard
      icon="sliders"
      title={t("360° 三盘轮盘编排")}
      subtitle={t("点击圆环槽位替换玩法、调整顺位或单个开关")}
      right={
        <Button
          kind="ghost"
          size="sm"
          icon="retry"
          onClick={() => onReplace(resetBotOrbDeck(config, deckId))}
        >
          {t("重置盘面")}
        </Button>
      }
    >
      {/* 三盘切换条（复用全局 Tabs 弹簧滑块与悬停跟随） */}
      <Tabs
        style="segment"
        ariaLabel={t("选择待编辑的轮盘层")}
        className="grid w-full grid-cols-3 border border-jn-line"
        value={deckId}
        onChange={switchDeck}
        items={WHEEL_DECKS.map((deck) => ({
          key: deck.id,
          label: `${deck.badge} ${t(deck.title).replace(/盘$/, "")}`,
        }))}
      />

      {/* 360° 可视化交互轮盘画布 */}
      <div className="relative flex h-[258px] w-full items-center justify-center overflow-hidden rounded-[18px] border border-jn-mint-2 bg-gradient-to-br from-jn-primary-wash via-jn-surface/85 to-jn-primary-wash">
        <span className="tnum pointer-events-none absolute top-2.5 left-3 max-w-[54%] truncate rounded-full border border-jn-line bg-jn-surface/95 px-2.5 py-0.5 text-[10.5px] font-semibold text-jn-text-2">
          {t("点击槽位编辑 · {enabled}/{total} 已启用", { enabled: enabledCount, total: slots.length })}
        </span>
        <span className="tnum pointer-events-none absolute top-2.5 right-3 max-w-[40%] truncate rounded-full bg-jn-primary-soft px-2.5 py-0.5 text-[10.5px] font-semibold text-jn-primary-ink">
          {activeDeckMeta.badge} · {t(activeDeckMeta.title)}
        </span>

        <div className="relative" style={{ width: WHEEL_CANVAS_SIZE, height: WHEEL_CANVAS_SIZE }}>
          {/* 硬件深色圆形轮盘底盘 */}
          <div
            style={CAPSULE_SHELL}
            className="absolute left-1/2 top-1/2 size-[204px] -translate-x-1/2 -translate-y-1/2 rounded-full border shadow-lg"
          >
            <div className="pointer-events-none absolute left-1/2 top-1/2 size-[154px] -translate-x-1/2 -translate-y-1/2 rounded-full border border-white/10" />
          </div>

          {/* 外环 6 个可点击技能槽位 */}
          {slots.map((slot, idx) => {
            const skill = catalog[slot.skillId]
            const pos = radialSlotPosition(idx, slots.length, EDITOR_RING_RADIUS, WHEEL_DISC_CENTER)
            const selected = idx === safeIndex
            return (
              <button
                key={`${deckId}-${idx}`}
                type="button"
                title={skill.label}
                aria-label={t("槽位 {num}：{label}", { num: idx + 1, label: skill.label })}
                onClick={() => setSlotIndex(idx)}
                style={{ left: pos.x, top: pos.y }}
                className={cn(
                  "jn-interactive absolute grid size-[38px] -translate-x-1/2 -translate-y-1/2 cursor-pointer place-items-center rounded-full border transition-all",
                  selected
                    ? "border-white/85 bg-jn-primary text-jn-on-primary shadow-[0_0_16px_var(--jn-glow)] scale-105"
                    : slot.enabled
                      ? "border-white/20 bg-white/12 text-white hover:bg-white/20"
                      : "border-white/10 bg-white/5 text-white/35 opacity-55",
                )}
              >
                <Icon name={skill.icon} size="sm" />
              </button>
            )
          })}

          {/* 中央实时 Bot 预览 */}
          <div
            style={{ ...CAPSULE_SHELL, transform: "translate(-50%, -50%) scale(0.84)" }}
            className="pointer-events-none absolute left-1/2 top-1/2 grid size-[70px] place-items-center rounded-full border shadow-md"
          >
            <Bot size={62} ringWidth={3.2} ringGap={1.8} inset={3.5} rings={demoRings(false)} expr="happy" />
            <OrbAccessoryOverlay accessory={config.accessory} />
          </div>
        </div>

        <span className="pointer-events-none absolute bottom-2.5 left-3 max-w-[48%] truncate text-[10.5px] font-medium text-jn-text-3">
          {t("滚轮切换 3 盘 · 点中心退出")}
        </span>
        <span className="tnum pointer-events-none absolute bottom-2 right-3 max-w-[48%] truncate rounded-full bg-jn-primary px-2.5 py-0.5 text-[10.5px] font-semibold text-jn-on-primary shadow-xs">
          {t("已选 · {num} {label}", { num: `0${safeIndex + 1}`, label: currentSkill.label })}
        </span>
      </div>

      {/* 6 槽快选条 */}
      <div className="grid grid-cols-3 gap-1.5 @[380px]:grid-cols-6">
        {slots.map((slot, idx) => {
          const selected = idx === safeIndex
          return (
            <button
              key={`${deckId}-chip-${idx}`}
              type="button"
              onClick={() => setSlotIndex(idx)}
              className={cn(
                "jn-interactive flex h-8 min-w-0 cursor-pointer items-center justify-center gap-1 overflow-hidden rounded-[10px] border px-1.5 text-[11px] transition-colors",
                selected
                  ? "border-jn-primary bg-jn-primary-wash font-bold text-jn-primary-ink"
                  : slot.enabled
                    ? "border-jn-line bg-jn-well font-medium text-jn-text-2 hover:text-jn-text"
                    : "border-jn-line bg-jn-well/55 text-jn-text-3 line-through opacity-70",
              )}
            >
              <span className="tnum shrink-0 font-mono text-[10px] opacity-70">{`0${idx + 1}`}</span>
              <span className="truncate">{t(ORB_SKILL_SHORT_LABELS[slot.skillId])}</span>
            </button>
          )
        })}
      </div>

      {/* 选中槽位速编卡 */}
      <div className="flex flex-col gap-2.5 rounded-2xl bg-jn-well p-3">
        <div className="flex items-center gap-2">
          <span className="tnum shrink-0 whitespace-nowrap rounded-lg bg-jn-primary-soft px-2 py-0.5 font-mono text-[10.5px] font-bold text-jn-primary-ink">
            {`0${safeIndex + 1} · ${t(CLOCK_HINTS[safeIndex] ?? CLOCK_HINTS[0])}`}
          </span>
          <span className="min-w-0 flex-1 truncate text-[13px] font-bold text-jn-text">{currentSkill.label}</span>
          <span className="shrink-0 whitespace-nowrap text-[11.5px] text-jn-text-2">{t("启用槽位")}</span>
          <div className="shrink-0">
            <Switch
              size="sm"
              label={t("启用槽位 {num}", { num: safeIndex + 1 })}
              checked={currentSlot.enabled}
              disabled={currentSlot.enabled && enabledCount <= 1}
              onChange={(checked) =>
                onReplace(updateBotOrbSlot(config, deckId, safeIndex, { enabled: checked }))
              }
            />
          </div>
        </div>

        <Select
          variant="field"
          width="full"
          className="h-9 border border-jn-line bg-jn-surface"
          label={t("绑定槽位玩法")}
          value={currentSlot.skillId}
          options={skillOptions}
          onChange={(val) =>
            onReplace(updateBotOrbSlot(config, deckId, safeIndex, { skillId: val as OrbSkillId }))
          }
        />

        <div className="flex flex-wrap items-center gap-1.5">
          <span className="shrink-0 text-[11px] text-jn-text-3">{t("顺位调整")}</span>
          <button
            type="button"
            onClick={() => {
              onReplace(moveBotOrbSlot(config, deckId, safeIndex, -1))
              setSlotIndex((safeIndex - 1 + slots.length) % slots.length)
            }}
            className="jn-interactive inline-flex h-6 shrink-0 cursor-pointer items-center gap-1 rounded-full border border-jn-line bg-jn-surface px-2.5 text-[10.5px] font-medium text-jn-text-2 hover:text-jn-text"
          >
            <Icon name="prev" size="xs" />
            {t("前移一位")}
          </button>
          <button
            type="button"
            onClick={() => {
              onReplace(moveBotOrbSlot(config, deckId, safeIndex, 1))
              setSlotIndex((safeIndex + 1) % slots.length)
            }}
            className="jn-interactive inline-flex h-6 shrink-0 cursor-pointer items-center gap-1 rounded-full border border-jn-line bg-jn-surface px-2.5 text-[10.5px] font-medium text-jn-text-2 hover:text-jn-text"
          >
            {t("后移一位")}
            <Icon name="next" size="xs" />
          </button>
          <span className="flex-1" />
          <span className="min-w-0 truncate text-[10.5px] text-jn-text-3">{currentSkill.hint}</span>
        </div>
      </div>
    </SectionCard>
  )
}
