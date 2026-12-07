import { useState } from "react"
import { useI18n } from "@/i18n"
import type { AppSettings, IslandLinkageDto, IslandStyle } from "@/lib/api"
import {
  DEFAULT_FOOD_OPTIONS,
  ORB_ACCESSORIES,
  ORB_BREATH_PATTERNS,
  applyOrbPhysicsPreset,
  type BotOrbConfig,
  type OrbBreathPattern,
  type OrbDiameter,
  type OrbWheelHoldMs,
} from "@/lib/botOrbConfig"
import { useBotOrbConfig } from "@/hooks/useBotOrbConfig"
import { cn } from "@/lib/utils"
import { Bot } from "@/components/island/Bot"
import { OrbAccessoryOverlay } from "@/components/island/OrbUtilities"
import { TactileToggleTile } from "@/components/island/IslandSettingsControls"
import { SectionCard } from "@/components/island/demo"
import { demoRings } from "@/components/island/demo/demoShared"
import { Icon } from "@/icons"
import { Button, Input, Select, StatusPill, Switch, Tabs, type SelectOption } from "@/ui"
import { OrbWheelEditorCard } from "./OrbWheelEditorCard"
import "@/components/island/capsule.css"

const ORB_DIAMETERS: readonly OrbDiameter[] = [56, 68, 80]
const HOLD_DURATIONS: readonly OrbWheelHoldMs[] = [260, 380, 500]

const ORB_AVATAR_STYLE = {
  backgroundColor: "var(--pn-capsule-fill)",
  color: "var(--pn-capsule-text)",
  borderColor: "var(--pn-capsule-rim-top)",
} as const

/** 居中缩放 70×70 Bot 与配饰，避免 CSS Grid 子元素超出轨道导致右下角偏移 */
function OrbPreviewAvatar({
  accessory,
  boxSize,
  scale,
}: {
  accessory: BotOrbConfig["accessory"]
  boxSize: number
  scale: number
}) {
  return (
    <span
      style={{ ...ORB_AVATAR_STYLE, width: boxSize, height: boxSize }}
      className="relative block shrink-0 overflow-visible rounded-full border"
    >
      <span
        style={{ transform: `translate(-50%, -50%) scale(${scale})` }}
        className="pointer-events-none absolute left-1/2 top-1/2 grid size-[70px] place-items-center"
      >
        <Bot size={62} ringWidth={3.2} ringGap={1.8} inset={3.5} rings={demoRings(false)} expr="happy" />
        <OrbAccessoryOverlay accessory={accessory} />
      </span>
    </span>
  )
}

/** I-28 / I-29：独立 Bot 圆球玩法开关、轮盘编排、小工具内容与物理手感工坊 */
export function CapsuleOrbTab({
  settings,
  linkage,
  activeStyle,
  orbActive,
  orbBusy,
  disabled,
  linkageSaving,
  onLinkagePatch,
  onToggleBotOrb,
}: {
  settings: AppSettings
  linkage: IslandLinkageDto
  activeStyle: IslandStyle
  orbActive: boolean
  orbBusy: boolean
  disabled: boolean
  linkageSaving: boolean
  onLinkagePatch: (patch: Partial<IslandLinkageDto>) => void
  onToggleBotOrb: () => void
}) {
  const { t } = useI18n()
  const { config, update, replace } = useBotOrbConfig()
  const [dishDraft, setDishDraft] = useState("")
  const [timerDraft, setTimerDraft] = useState("")

  const orbEnabled = Boolean(linkage.bot_orb_enabled)
  const touchPlayOn = Boolean(linkage.bot_orb_touch_play)
  const soundOn = Boolean(linkage.bot_orb_sound)
  const anyPlayOn =
    (touchPlayOn && (config.petEnabled || config.shakeDizzyEnabled || config.tripleFlipEnabled)) || soundOn

  const breathOptions: SelectOption[] = Object.values(ORB_BREATH_PATTERNS).map((item) => ({
    value: item.id,
    label: t(item.label),
  }))

  const addDish = () => {
    const clean = dishDraft.trim()
    if (!clean || config.foodOptions.length >= 12 || config.foodOptions.includes(clean)) return
    update({ foodOptions: [...config.foodOptions, clean] })
    setDishDraft("")
  }

  const addTimerPreset = () => {
    const mins = Math.round(Number(timerDraft))
    if (!Number.isFinite(mins) || mins < 1 || mins > 120) return
    if (config.timerPresets.includes(mins) || config.timerPresets.length >= 5) return
    const next = [...config.timerPresets, mins].sort((a, b) => a - b)
    update({ timerPresets: next, defaultTimerMinutes: mins })
    setTimerDraft("")
  }

  const toggleAllPlay = () => {
    const next = !anyPlayOn
    onLinkagePatch({ bot_orb_touch_play: next, bot_orb_sound: next })
    if (next) {
      update({ petEnabled: true, shakeDizzyEnabled: true, tripleFlipEnabled: true })
    }
  }

  const toggleGestureField = (key: "petEnabled" | "shakeDizzyEnabled" | "tripleFlipEnabled", next: boolean) => {
    update({ [key]: next } as Partial<BotOrbConfig>)
    if (next && !touchPlayOn) {
      onLinkagePatch({ bot_orb_touch_play: true })
    }
  }

  return (
    <div className="flex flex-col gap-3.5">
      {/* 顶部圆球状态与总控条 */}
      <section className="flex flex-wrap items-center gap-3 rounded-jn-card border border-jn-line bg-jn-surface px-4.5 py-3 shadow-jn-surface">
        <OrbPreviewAvatar accessory={config.accessory} boxSize={42} scale={0.56} />

        <div className="flex min-w-[200px] flex-1 flex-col gap-0.5">
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="text-[14.5px] font-bold text-jn-text">{t("独立 Bot 圆球 · 玩法与自定义")}</h2>
            <span className="shrink-0 rounded-full bg-jn-primary-soft px-2 py-0.5 text-[10.5px] font-semibold text-jn-primary-ink">
              {t("胶囊专属")}
            </span>
          </div>
          <p className="text-[11.5px] text-jn-text-3">
            {t("主胶囊按住拖出成独立桌宠，长按呼出 360° 三盘轮盘 · 修改即时同步到桌面圆球")}
          </p>
        </div>

        <div className="flex shrink-0 flex-wrap items-center gap-2.5">
          <StatusPill tone={orbActive ? "success" : "neutral"}>
            {orbActive ? t("外出中 · 独立悬浮") : t("待命中")}
          </StatusPill>

          <Button
            kind="soft"
            size="sm"
            icon={orbActive ? "panelTop" : "bot"}
            disabled={
              disabled ||
              orbBusy ||
              (!orbActive && (!orbEnabled || !settings.island_visible || activeStyle !== "capsule"))
            }
            onClick={onToggleBotOrb}
          >
            {orbActive ? t("立即召回") : t("立即放出")}
          </Button>

          <span className="h-5 w-px bg-jn-line" aria-hidden />

          <div className="flex items-center gap-2">
            <span className="whitespace-nowrap text-xs font-semibold text-jn-text-2">{t("允许拖出")}</span>
            <Switch
              label={t("允许拖出独立圆球")}
              checked={orbEnabled}
              disabled={disabled || linkageSaving}
              onChange={(on) => onLinkagePatch({ bot_orb_enabled: on })}
            />
          </div>
        </div>
      </section>

      {/* 双栏 Bento 自定义工坊主体 */}
      <div className="flex flex-col gap-3.5 @[920px]:flex-row @[920px]:items-start">
        {/* 左栏：轮盘可视化编排 + 头饰尺寸 */}
        <div className="@container flex w-full shrink-0 flex-col gap-3.5 @[920px]:w-[446px]">
          <OrbWheelEditorCard config={config} onReplace={replace} />

          <SectionCard
            icon="spark"
            title={t("圆球头饰与直径")}
            right={
              <Tabs
                style="segment"
                ariaLabel={t("选择圆球直径")}
                className="border border-jn-line"
                value={String(config.diameter) as `${OrbDiameter}`}
                onChange={(val) => update({ diameter: Number(val) as OrbDiameter })}
                items={ORB_DIAMETERS.map((d) => ({ key: String(d) as `${OrbDiameter}`, label: `${d}px` }))}
              />
            }
          >
            <div role="radiogroup" aria-label={t("选择圆球头饰")} className="grid grid-cols-5 gap-2">
              {ORB_ACCESSORIES.map((item) => {
                const active = config.accessory === item.id
                return (
                  <button
                    key={item.id}
                    type="button"
                    role="radio"
                    aria-checked={active}
                    onClick={() => update({ accessory: item.id })}
                    className={cn(
                      "jn-interactive flex h-[84px] min-w-0 cursor-pointer flex-col items-center justify-center gap-1.5 rounded-[14px] border px-1 pt-2.5 pb-2 transition-all",
                      active
                        ? "border-[1.5px] border-jn-primary bg-jn-primary-wash"
                        : "border-jn-line bg-jn-well hover:bg-jn-track/60",
                    )}
                  >
                    <OrbPreviewAvatar accessory={item.id} boxSize={34} scale={0.42} />
                    <span
                      className={cn(
                        "max-w-full truncate text-[11.5px] leading-none",
                        active ? "font-bold text-jn-primary-ink" : "font-medium text-jn-text-2",
                      )}
                    >
                      {t(item.label)}
                    </span>
                  </button>
                )
              })}
            </div>
          </SectionCard>
        </div>

        {/* 右栏：互动玩法 + 小工具内容编辑 + 物理手感 */}
        <div className="@container flex min-w-0 flex-1 flex-col gap-3.5">
          {/* 卡 C：桌宠互动玩法 */}
          <SectionCard
            icon="hand"
            title={t("桌宠互动玩法")}
            subtitle={t("摸头、摇晃、连戳彩蛋与交互音效独立开关")}
            right={
              <Button
                kind="ghost"
                size="sm"
                icon={anyPlayOn ? "bellOff" : "bell"}
                disabled={disabled || linkageSaving}
                onClick={toggleAllPlay}
              >
                {anyPlayOn ? t("全部静默") : t("全部开启")}
              </Button>
            }
          >
            <div className="grid grid-cols-1 gap-2.5 @[420px]:grid-cols-2">
              <TactileToggleTile
                compact
                icon="smile"
                title={t("摸头杀反馈")}
                desc={t("轻揉 600ms 触发弯月眼、薄荷波纹与呼噜气泡")}
                checked={touchPlayOn && config.petEnabled}
                onChange={(next) => toggleGestureField("petEnabled", next)}
              />
              <TactileToggleTile
                compact
                icon="refresh"
                title={t("快速摇晃摇晕")}
                desc={t("左右高频甩动圆球触发眩晕旋转眼与提醒")}
                checked={touchPlayOn && config.shakeDizzyEnabled}
                onChange={(next) => toggleGestureField("shakeDizzyEnabled", next)}
              />
              <TactileToggleTile
                compact
                icon="celebrate"
                title={t("连戳 3 次 360° 翻滚")}
                desc={t("连续点击圆球原地腾空旋转 360° 并撒出轻彩带")}
                checked={touchPlayOn && config.tripleFlipEnabled}
                onChange={(next) => toggleGestureField("tripleFlipEnabled", next)}
              />
              <TactileToggleTile
                compact
                icon="bell"
                title={t("互动音效与白噪音")}
                desc={t("拔出啵声、磁吸音与雨声白噪（免打扰自动静音）")}
                checked={soundOn}
                disabled={disabled || linkageSaving}
                onChange={(next) => onLinkagePatch({ bot_orb_sound: next })}
              />
            </div>
          </SectionCard>

          {/* 卡 D：小工具内容编辑 */}
          <SectionCard
            icon="sliders"
            title={t("小工具内容编辑")}
            subtitle={t("直接自定义吃啥转盘菜品、定时档位与呼吸节奏")}
          >
            {/* 吃啥转盘菜单编辑 */}
            <div className="flex flex-col gap-2.5 rounded-2xl bg-jn-well p-3">
              <div className="flex items-center gap-2">
                <Icon name="shuffle" size="sm" className="text-jn-warning" />
                <span className="text-[12.5px] font-bold text-jn-text">{t("吃啥转盘菜单")}</span>
                <span className="tnum rounded-full bg-jn-surface px-2 py-0.5 font-mono text-[10.5px] font-semibold text-jn-text-2">
                  {t("{count}/12 项", { count: config.foodOptions.length })}
                </span>
                <span className="flex-1" />
                <button
                  type="button"
                  onClick={() => update({ foodOptions: [...DEFAULT_FOOD_OPTIONS] })}
                  className="cursor-pointer text-[11px] font-medium text-jn-text-3 hover:text-jn-primary-ink"
                >
                  {t("恢复默认菜单")}
                </button>
              </div>

              <div className="flex flex-wrap gap-1.5">
                {config.foodOptions.map((dish) => (
                  <span
                    key={dish}
                    className="inline-flex h-7 max-w-full items-center gap-1.5 rounded-full border border-jn-line bg-jn-surface px-2.5 text-[11.5px] font-medium text-jn-text"
                  >
                    <span className="truncate">{t(dish)}</span>
                    {config.foodOptions.length > 2 && (
                      <button
                        type="button"
                        aria-label={t("删除 {name}", { name: t(dish) })}
                        onClick={() => update({ foodOptions: config.foodOptions.filter((d) => d !== dish) })}
                        className="shrink-0 cursor-pointer text-jn-text-3 hover:text-jn-danger"
                      >
                        <Icon name="close" size="xs" />
                      </button>
                    )}
                  </span>
                ))}
              </div>

              <form
                className="flex items-center gap-2"
                onSubmit={(e) => {
                  e.preventDefault()
                  addDish()
                }}
              >
                <div className="min-w-0 flex-1">
                  <Input
                    size="md"
                    value={dishDraft}
                    maxLength={12}
                    disabled={config.foodOptions.length >= 12}
                    onChange={(e) => setDishDraft(e.target.value)}
                    placeholder={config.foodOptions.length >= 12 ? t("已达上限 12 项") : t("输入菜名后回车或点击添加…")}
                    className="h-8 border-jn-line bg-jn-surface text-xs"
                  />
                </div>
                <Button
                  kind="soft"
                  size="sm"
                  icon="add"
                  type="submit"
                  disabled={!dishDraft.trim() || config.foodOptions.length >= 12 || config.foodOptions.includes(dishDraft.trim())}
                >
                  {t("添加选项")}
                </Button>
              </form>
            </div>

            {/* 拨圈定时 + 呼吸 & 镜子 */}
            <div className="grid grid-cols-1 gap-2.5 @[460px]:grid-cols-2">
              <div className="flex min-w-0 flex-col justify-between gap-2.5 overflow-hidden rounded-2xl bg-jn-well p-3">
                <div className="flex items-center gap-1.5">
                  <Icon name="clock" size="sm" className="shrink-0 text-jn-warning" />
                  <span className="min-w-0 truncate text-[12.5px] font-bold text-jn-text">{t("拨圈定时预设")}</span>
                  <span className="ml-auto shrink-0 text-[10.5px] text-jn-text-3">{t("点选默认")}</span>
                </div>

                <div className="flex flex-wrap items-center gap-1.5">
                  {config.timerPresets.map((mins) => {
                    const isDef = mins === config.defaultTimerMinutes
                    return (
                      <span
                        key={mins}
                        className={cn(
                          "tnum inline-flex h-7 items-center gap-1 rounded-full border pl-2.5 pr-1.5 font-mono text-[11px] font-bold",
                          isDef
                            ? "border-jn-primary bg-jn-primary text-jn-on-primary"
                            : "border-jn-line bg-jn-surface text-jn-text",
                        )}
                      >
                        <button
                          type="button"
                          onClick={() => update({ defaultTimerMinutes: mins })}
                          className="cursor-pointer pr-0.5"
                        >
                          {mins}m
                        </button>
                        {config.timerPresets.length > 2 && (
                          <button
                            type="button"
                            aria-label={t("删除 {minutes} 分钟", { minutes: mins })}
                            onClick={() => {
                              const next = config.timerPresets.filter((x) => x !== mins)
                              update({
                                timerPresets: next,
                                defaultTimerMinutes: isDef ? next[0] : config.defaultTimerMinutes,
                              })
                            }}
                            className={cn(
                              "cursor-pointer rounded-full p-0.5",
                              isDef ? "text-jn-on-primary/75 hover:text-jn-on-primary" : "text-jn-text-3 hover:text-jn-danger",
                            )}
                          >
                            <Icon name="close" size="xs" />
                          </button>
                        )}
                      </span>
                    )
                  })}

                  {config.timerPresets.length < 5 && (
                    <form
                      className="inline-flex items-center gap-1"
                      onSubmit={(e) => {
                        e.preventDefault()
                        addTimerPreset()
                      }}
                    >
                      <input
                        type="text"
                        inputMode="numeric"
                        maxLength={3}
                        value={timerDraft}
                        onChange={(e) => setTimerDraft(e.target.value.replace(/\D/g, "").slice(0, 3))}
                        placeholder={t("分钟")}
                        aria-label={t("新增定时分钟数")}
                        className="h-7 w-[58px] rounded-full border border-jn-line bg-jn-surface px-2 text-center font-mono text-[11px] text-jn-text outline-none placeholder:text-jn-text-3 focus:border-jn-primary"
                      />
                      <button
                        type="submit"
                        disabled={!timerDraft}
                        aria-label={t("添加定时档位")}
                        className="grid size-7 shrink-0 cursor-pointer place-items-center rounded-full bg-jn-primary-soft text-jn-primary-ink disabled:opacity-45"
                      >
                        <Icon name="add" size="xs" />
                      </button>
                    </form>
                  )}
                </div>
              </div>

              <div className="flex min-w-0 flex-col justify-between gap-2.5 overflow-hidden rounded-2xl bg-jn-well p-3">
                <div className="flex items-center gap-1.5">
                  <Icon name="eye" size="sm" className="shrink-0 text-jn-info" />
                  <span className="min-w-0 truncate text-[12.5px] font-bold text-jn-text">{t("呼吸节奏 & 照镜子")}</span>
                </div>

                <Select
                  variant="field"
                  width="full"
                  className="h-9 border border-jn-line bg-jn-surface"
                  label={t("选择呼吸节拍")}
                  value={config.breathPattern}
                  options={breathOptions}
                  onChange={(v) => update({ breathPattern: v as OrbBreathPattern })}
                />

                <div className="flex items-center justify-between gap-2 pt-0.5">
                  <span className="min-w-0 truncate text-xs font-medium text-jn-text-2">{t("照镜子水平镜像")}</span>
                  <div className="shrink-0">
                    <Switch
                      size="sm"
                      label={t("照镜子默认水平镜像")}
                      checked={config.mirrorFlipped}
                      onChange={(checked) => update({ mirrorFlipped: checked })}
                    />
                  </div>
                </div>
              </div>
            </div>
          </SectionCard>

          {/* 卡 E：物理手感与桌面防打扰 */}
          <SectionCard
            icon="shield"
            title={t("物理手感与桌面防打扰")}
            right={
              <Tabs
                style="segment"
                ariaLabel={t("选择物理手感预设")}
                className="border border-jn-line"
                value={config.physicsPreset}
                onChange={(preset) => update(applyOrbPhysicsPreset(preset))}
                items={[
                  { key: "sensitive", label: t("灵敏") },
                  { key: "standard", label: t("标准") },
                  { key: "steady", label: t("稳重") },
                ]}
              />
            }
          >
            <div className="flex flex-col gap-2">
              <div className="flex min-h-[40px] flex-wrap items-center gap-2 rounded-xl bg-jn-well px-3 py-1.5">
                <Icon name="move" size="sm" className="shrink-0 text-jn-text-2" />
                <span className="min-w-0 flex-1 truncate text-[12.5px] font-semibold text-jn-text">
                  {t("拉丝脱壳与磁吸回巢半径")}
                </span>
                <div className="flex shrink-0 items-center gap-1.5">
                  <span className="tnum rounded-full border border-jn-line bg-jn-surface px-2.5 py-0.5 font-mono text-[11px] font-semibold text-jn-primary-ink">
                    {t("拉出 ≥ {px}px", { px: config.pullThresholdPx })}
                  </span>
                  <span className="tnum rounded-full border border-jn-line bg-jn-surface px-2.5 py-0.5 font-mono text-[11px] font-semibold text-jn-text-2">
                    {t("吸回 ≤ {px}px", { px: config.recallRadiusPx })}
                  </span>
                </div>
              </div>

              <div className="flex min-h-[40px] flex-wrap items-center gap-2 rounded-xl bg-jn-well px-3 py-1.5">
                <Icon name="clock" size="sm" className="shrink-0 text-jn-text-2" />
                <span className="min-w-0 flex-1 text-[12.5px] font-semibold text-jn-text">
                  {t("长按圆球呼出轮盘触发时长")}
                </span>
                <Tabs
                  style="segment"
                  ariaLabel={t("长按圆球呼出轮盘触发时长")}
                  className="border border-jn-line"
                  value={String(config.wheelHoldMs) as `${OrbWheelHoldMs}`}
                  onChange={(ms) => update({ wheelHoldMs: Number(ms) as OrbWheelHoldMs })}
                  items={HOLD_DURATIONS.map((ms) => ({ key: String(ms) as `${OrbWheelHoldMs}`, label: `${ms}ms` }))}
                />
              </div>

              <div className="flex min-h-[40px] items-center gap-2 rounded-xl bg-jn-well px-3 py-1.5">
                <Icon name="eyeOff" size="sm" className="shrink-0 text-jn-text-2" />
                <span className="min-w-0 flex-1 text-[12.5px] font-semibold text-jn-text">
                  {t("靠边半隐与全屏防打扰（游戏/视频自动侧身）")}
                </span>
                <div className="shrink-0">
                  <Switch
                    size="sm"
                    label={t("靠边半隐与全屏防打扰")}
                    checked={Boolean(linkage.bot_orb_auto_hide)}
                    disabled={disabled || linkageSaving || !orbEnabled}
                    onChange={(on) => onLinkagePatch({ bot_orb_auto_hide: on })}
                  />
                </div>
              </div>
            </div>
          </SectionCard>
        </div>
      </div>
    </div>
  )
}
