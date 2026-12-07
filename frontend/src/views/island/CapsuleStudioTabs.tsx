import { useI18n } from "@/i18n"
import type { AppSettings, IslandLinkageDto, IslandStyle } from "@/lib/api"
import type { SwitchSpotlightInput } from "@/lib/islandDemoModel"
import { capsuleBotToggleAllPatch, type CapsulePresetId, type DetectedCapsulePreset } from "@/lib/islandPresets"
import { cn } from "@/lib/utils"
import { SectionCard } from "@/components/island/demo"
import { IslandActionButton, IslandClonesTable } from "@/components/island/IslandClonesCard"
import {
  BotExpressionStrip,
  CapsulePresetCards,
  CompactSwitchRow,
  SculptedOpacitySlider,
  SmartFollowBody,
  TactileToggleTile,
} from "@/components/island/IslandSettingsControls"
import { Icon } from "@/icons"
import { TactileButton } from "@/motion"
import { Button, Select, StatusPill } from "@/ui"
import { useRefreshOptions, useWarnOptions } from "./islandViewControls"

export function CapsuleAppearanceTab({
  settings,
  activePreset,
  disabled,
  linkageSaving,
  savingKey,
  onApplyPreset,
  onDisplayPatch,
  onTopmost,
  onDock,
  onHorizontalDockFull,
  onDnd,
  onSpotlight,
}: {
  settings: AppSettings
  activePreset: DetectedCapsulePreset
  disabled: boolean
  linkageSaving: boolean
  savingKey: (key: string) => boolean
  onApplyPreset: (id: CapsulePresetId) => void
  onDisplayPatch: (patch: Partial<Pick<AppSettings, "island_opacity" | "island_scale" | "refresh_minutes">>) => void
  onTopmost: (on: boolean) => void
  onDock: (on: boolean) => void
  onHorizontalDockFull: (on: boolean) => void
  onDnd: (on: boolean) => void
  onSpotlight: (input: SwitchSpotlightInput) => void
}) {
  const { t } = useI18n()
  return (
    <div className="flex flex-col gap-3.5">
      <CapsulePresetCards
        activeId={activePreset}
        disabled={disabled || linkageSaving}
        onSelect={onApplyPreset}
      />

      <div className="grid grid-cols-1 gap-3.5 @[820px]:grid-cols-2">
        {/* 左卡：胶囊比例与透明度 */}
        <SectionCard
          icon="maximize2"
          title={t("胶囊比例与透明度")}
          subtitle={t("调整桌面胶囊的视觉大小与背景融合度")}
          className="justify-between gap-5"
        >
          <div className="flex flex-col gap-2.5">
            <span className="text-[12.5px] font-semibold text-jn-text-2">{t("胶囊大小")}</span>
            <div role="radiogroup" aria-label={t("胶囊大小")} className="grid grid-cols-3 gap-2.5">
              {(
                [
                  { value: 85, label: t("紧凑"), pillW: 42, pillH: 12 },
                  { value: 100, label: t("标准"), pillW: 54, pillH: 15 },
                  { value: 115, label: t("大号"), pillW: 66, pillH: 18 },
                ] as const
              ).map((opt) => {
                const on = settings.island_scale === opt.value
                return (
                  <TactileButton
                    key={opt.value}
                    variant="tile"
                    type="button"
                    role="radio"
                    aria-checked={on}
                    disabled={disabled || savingKey("island_scale")}
                    onClick={() => onDisplayPatch({ island_scale: opt.value })}
                    className={cn(
                      "jn-interactive flex h-[78px] cursor-pointer flex-col items-center justify-center gap-2 rounded-2xl border",
                      on
                        ? "border-[1.5px] border-jn-primary bg-jn-primary-wash"
                        : "border-jn-line bg-jn-well hover:bg-jn-track/60",
                    )}
                  >
                    <span
                      aria-hidden
                      style={
                        on
                          ? { backgroundColor: "var(--pn-capsule-fill)", width: opt.pillW, height: opt.pillH }
                          : { width: opt.pillW, height: opt.pillH }
                      }
                      className={cn("flex items-center rounded-full px-1", !on && "bg-jn-text-3/60")}
                    >
                      <i
                        style={{ width: Math.round(opt.pillH * 0.55), height: Math.round(opt.pillH * 0.55) }}
                        className={cn("rounded-full", on ? "bg-jn-primary" : "bg-jn-surface")}
                      />
                    </span>
                    <span className="flex items-center gap-1 text-xs">
                      <span className={cn("font-bold", on ? "text-jn-primary-ink" : "text-jn-text")}>{opt.label}</span>
                      <span className={cn("tnum font-mono text-[11px]", on ? "text-jn-primary-ink" : "text-jn-text-3")}>
                        {opt.value}%
                      </span>
                    </span>
                  </TactileButton>
                )
              })}
            </div>
          </div>

          <SculptedOpacitySlider
            value={settings.island_opacity}
            disabled={disabled || savingKey("island_opacity")}
            caption={t("不透明度（仅作用于胶囊，右键菜单保持清晰）")}
            onCommit={(v) => onDisplayPatch({ island_opacity: v })}
          />
        </SectionCard>

        {/* 右卡：窗口与贴边行为（2×2 触控磁贴） */}
        <SectionCard
          icon="layoutGrid"
          title={t("窗口与贴边行为")}
          subtitle={t("点击磁贴即刻开关，替代冗长设置列表")}
        >
          <div className="grid flex-1 grid-cols-1 gap-3 @[460px]:grid-cols-2">
            <TactileToggleTile
              icon="pin"
              title={t("灵动岛置顶")}
              desc={t("本体与分身始终浮于其他窗口之上")}
              checked={settings.always_on_top}
              disabled={disabled || savingKey("always_on_top")}
              onChange={onTopmost}
            />
            <TactileToggleTile
              icon="dock"
              title={t("贴边停靠")}
              desc={t("拖至屏幕边缘自动吸附，关闭即解除")}
              checked={settings.dock_enabled}
              disabled={disabled || savingKey("dock_enabled")}
              onChange={(on) => {
                onDock(on)
                onSpotlight({ key: "dock_enabled", value: on })
              }}
            />
            <TactileToggleTile
              icon="panelTop"
              title={t("上下贴边保持完整")}
              desc={t("贴顶或贴底常显完整胶囊，不收成小点")}
              tag={t("胶囊专属")}
              checked={settings.island_horizontal_dock_full !== false}
              disabled={disabled || savingKey("island_horizontal_dock_full") || !settings.dock_enabled}
              onChange={(on) => {
                onHorizontalDockFull(on)
                onSpotlight({ key: "island_horizontal_dock_full", value: on })
              }}
            />
            <TactileToggleTile
              icon="dark"
              title={t("免打扰模式")}
              desc={t("暂停增量与水位提醒，后台继续采集")}
              checked={settings.dnd}
              disabled={disabled || savingKey("dnd")}
              onChange={(on) => {
                onDnd(on)
                onSpotlight({ key: "dnd", value: on })
              }}
            />
          </div>
        </SectionCard>
      </div>
    </div>
  )
}

export function CapsuleFlowTab({
  settings,
  linkage,
  activeStyle,
  anyBotOn,
  orbEnabled,
  orbActive,
  orbBusy,
  disabled,
  linkageSaving,
  onLinkagePatch,
  onToggleBotOrb,
  onOpenOrbStudio,
  onSpotlight,
}: {
  settings: AppSettings
  linkage: IslandLinkageDto
  activeStyle: IslandStyle
  anyBotOn: boolean
  orbEnabled: boolean
  orbActive: boolean
  orbBusy: boolean
  disabled: boolean
  linkageSaving: boolean
  onLinkagePatch: (patch: Partial<IslandLinkageDto>) => void
  onToggleBotOrb: () => void
  onOpenOrbStudio?: () => void
  onSpotlight: (input: SwitchSpotlightInput) => void
}) {
  const { t } = useI18n()
  const warnOptions = useWarnOptions()
  return (
    <div className="flex flex-col gap-3.5">
      <div className="grid grid-cols-1 gap-3.5 @[820px]:grid-cols-2">
        {/* 左卡：实时路由与额度预警 */}
        <SectionCard
          icon="gitBranch"
          title={t("实时路由与额度预警")}
          subtitle={t("胶囊流向动画与超额提醒规则")}
          right={
            <Select
              variant="field"
              width="full"
              className="h-8 w-[114px] text-xs"
              label={t("预警阈值")}
              disabled={disabled || linkageSaving}
              value={String(linkage.quota_warn_percent ?? 80)}
              options={warnOptions}
              onChange={(v) => {
                const pct = Number(v)
                onLinkagePatch({ quota_warn_percent: pct })
                onSpotlight({ key: "quota_warn_percent", value: pct })
              }}
            />
          }
        >
          <div className="flex flex-col gap-2.5">
            <CompactSwitchRow
              icon="navGateway"
              title={t("显示请求流向")}
              desc={t("胶囊画出「工具 → 分组 → 来源」；关闭仅看 Token")}
              checked={Boolean(linkage.show_route_flow)}
              disabled={disabled || linkageSaving}
              onChange={(on) => {
                onLinkagePatch({ show_route_flow: on })
                onSpotlight({ key: "show_route_flow", value: on })
              }}
            />
            <CompactSwitchRow
              icon="warning"
              title={t("改道与失败提示")}
              desc={t("上游拒绝、自动改道或失败时变形提示 1.5 秒")}
              checked={Boolean(linkage.route_feedback)}
              disabled={disabled || linkageSaving}
              onChange={(on) => {
                onLinkagePatch({ route_feedback: on, signals: on })
                onSpotlight({ key: "route_feedback", value: on })
              }}
            />
            <CompactSwitchRow
              icon="layers"
              title={t("多工具同时在写")}
              desc={t("多 Agent 并发写入时叠放最多 3 个工具图标")}
              checked={Boolean(linkage.multi_tool_stack)}
              disabled={disabled || linkageSaving}
              onChange={(on) => {
                onLinkagePatch({ multi_tool_stack: on })
                onSpotlight({ key: "multi_tool_stack", value: on })
              }}
            />
          </div>

          <div className="grid flex-1 grid-cols-1 gap-2.5 @[420px]:grid-cols-2">
            <TactileToggleTile
              compact
              icon="shuffle"
              title={t("预警推荐接替来源")}
              desc={t("优先推荐同分组余量来源；「改用」仅调整顺序")}
              checked={Boolean(linkage.quota_suggest_fallback)}
              disabled={disabled || linkageSaving}
              onChange={(on) => {
                onLinkagePatch({ quota_suggest_fallback: on })
                onSpotlight({ key: "quota_suggest_fallback", value: on })
              }}
            />
            <TactileToggleTile
              compact
              icon="clock"
              title={t("自动化等额度气泡")}
              desc={t("定时任务等待额度恢复时，在胶囊旁弹分离气泡")}
              checked={Boolean(linkage.automation_bubble)}
              disabled={disabled || linkageSaving}
              onChange={(on) => {
                onLinkagePatch({ automation_bubble: on })
                onSpotlight({ key: "automation_bubble", value: on })
              }}
            />
          </div>

          <div className="flex items-center gap-2 rounded-2xl bg-jn-well px-3.5 py-2.5 text-[11.5px] text-jn-text-2">
            <Icon name="info" size="sm" className="shrink-0 text-jn-info" />
            <span>{t("免打扰或系统「减少动效」开启时，以上变形与预警将自动降级为纯色提示。")}</span>
          </div>
        </SectionCard>

        {/* 右卡：Bot 互动与小剧场 */}
        <SectionCard
          icon="spark"
          title={t("Bot 互动与小剧场")}
          badge={t("胶囊专属")}
          subtitle={t("点击磁贴开关对应趣味彩蛋与互动")}
          right={
            <Button
              kind="ghost"
              size="sm"
              disabled={disabled || linkageSaving}
              onClick={() => {
                onLinkagePatch(capsuleBotToggleAllPatch(!anyBotOn))
                onSpotlight({ key: "bot_all", value: !anyBotOn })
              }}
            >
              {anyBotOn ? t("全部静默") : t("全部开启")}
            </Button>
          }
        >
          <div className="grid flex-1 grid-cols-1 gap-2.5 @[420px]:grid-cols-2">
            <TactileToggleTile
              icon="coffee"
              title={t("Bot 道具与小剧场")}
              desc={t("签到、重置、长任务完成或深夜加班时登场一次")}
              checked={Boolean(linkage.props_theater)}
              disabled={disabled || linkageSaving}
              onChange={(on) => {
                onLinkagePatch({ props_theater: on })
                onSpotlight({ key: "props_theater", value: on })
              }}
            />
            <TactileToggleTile
              icon="celebrate"
              title={t("里程碑彩带")}
              desc={t("今日 Token 首次越过 1M、10M 时各撒一次轻彩带")}
              checked={Boolean(linkage.milestone_confetti)}
              disabled={disabled || linkageSaving}
              onChange={(on) => {
                onLinkagePatch({ milestone_confetti: on })
                onSpotlight({ key: "milestone_confetti", value: on })
              }}
            />
            <TactileToggleTile
              icon="smile"
              title={t("戳一戳反应")}
              desc={t("单击眨眼回应、连戳 3 次挤眼；告警期间不响应")}
              checked={Boolean(linkage.poke_reaction)}
              disabled={disabled || linkageSaving}
              onChange={(on) => {
                onLinkagePatch({ poke_reaction: on })
                onSpotlight({ key: "poke_reaction", value: on })
              }}
            />
            <TactileToggleTile
              icon="trophy"
              title={t("今日回顾与成就")}
              desc={t("傍晚 18:00 后空闲 30 分钟弹出回顾卡与成就")}
              checked={Boolean(linkage.daily_recap)}
              disabled={disabled || linkageSaving}
              onChange={(on) => {
                onLinkagePatch({ daily_recap: on })
                onSpotlight({ key: "daily_recap", value: on })
              }}
            />
          </div>

          <BotExpressionStrip />
        </SectionCard>
      </div>

      {/* 独立 Bot 圆球（I-24 / I-25 / I-26）核心开关 */}
      <SectionCard
        icon="bot"
        title={t("独立 Bot 圆球")}
        badge={t("胶囊专属")}
        subtitle={t("按住主胶囊上的 Bot 拖出成独立桌面圆球，长按可呼出 360° 三盘轮盘")}
        right={
          <div className="flex items-center gap-2">
            <StatusPill tone={orbActive ? "success" : "neutral"}>
              {orbActive ? t("外出中") : t("待命中")}
            </StatusPill>
            {onOpenOrbStudio && (
              <Button kind="ghost" size="sm" icon="sliders" onClick={onOpenOrbStudio}>
                {t("深入自定义")}
              </Button>
            )}
            <Button
              kind={orbActive ? "soft" : "primary"}
              size="sm"
              icon={orbActive ? "dock" : "bot"}
              disabled={
                disabled ||
                orbBusy ||
                (!orbActive && (!orbEnabled || !settings.island_visible || activeStyle !== "capsule"))
              }
              onClick={onToggleBotOrb}
            >
              {orbActive ? t("召回独立圆球") : t("立即放出圆球")}
            </Button>
          </div>
        }
      >
        <div className="grid grid-cols-1 gap-2.5 @[520px]:grid-cols-2 @[960px]:grid-cols-4">
          <TactileToggleTile
            compact
            icon="bot"
            title={t("允许拖出独立圆球")}
            desc={t("按住主胶囊 Bot 拖出为桌面悬浮球；关闭时自动召回")}
            checked={orbEnabled}
            disabled={disabled || linkageSaving}
            onChange={(on) => {
              onLinkagePatch({ bot_orb_enabled: on })
              onSpotlight({ key: "bot_orb_enabled", value: on })
            }}
          />
          <TactileToggleTile
            compact
            icon="bell"
            title={t("圆球互动音效")}
            desc={t("拔出啵声、磁吸回巢、摸头与番茄钟提示音；免打扰自动静音")}
            checked={Boolean(linkage.bot_orb_sound)}
            disabled={disabled || linkageSaving || !orbEnabled}
            onChange={(on) => {
              onLinkagePatch({ bot_orb_sound: on })
              onSpotlight({ key: "bot_orb_sound", value: on })
            }}
          />
          <TactileToggleTile
            compact
            icon="hand"
            title={t("桌宠触摸彩蛋")}
            desc={t("轻揉摸头杀、快速摇晕与连戳 3 次翻滚；关闭仍保留拖拽与轮盘")}
            checked={Boolean(linkage.bot_orb_touch_play)}
            disabled={disabled || linkageSaving || !orbEnabled}
            onChange={(on) => {
              onLinkagePatch({ bot_orb_touch_play: on })
              onSpotlight({ key: "bot_orb_touch_play", value: on })
            }}
          />
          <TactileToggleTile
            compact
            icon="eyeOff"
            title={t("靠边半隐与全屏防打扰")}
            desc={t("贴近屏幕边缘或检测到全屏游戏、视频时自动侧身避让")}
            checked={Boolean(linkage.bot_orb_auto_hide)}
            disabled={disabled || linkageSaving || !orbEnabled}
            onChange={(on) => {
              onLinkagePatch({ bot_orb_auto_hide: on })
              onSpotlight({ key: "bot_orb_auto_hide", value: on })
            }}
          />
        </div>
      </SectionCard>
    </div>
  )
}

export function CapsuleLinkageTab({
  settings,
  linkage,
  ready,
  disabled,
  linkageSaving,
  ignoredCount,
  savingKey,
  onClearIgnored,
  onLinkagePatch,
  onDisplayPatch,
}: {
  settings: AppSettings
  linkage: IslandLinkageDto
  ready: boolean
  disabled: boolean
  linkageSaving: boolean
  ignoredCount: number
  savingKey: (key: string) => boolean
  onClearIgnored: () => void
  onLinkagePatch: (patch: Partial<IslandLinkageDto>) => void
  onDisplayPatch: (patch: Partial<Pick<AppSettings, "island_opacity" | "island_scale" | "refresh_minutes">>) => void
}) {
  const { t } = useI18n()
  const refreshOptions = useRefreshOptions()
  return (
    <div className="grid grid-cols-1 gap-3.5 @[900px]:grid-cols-[minmax(0,0.95fr)_minmax(0,1.05fr)] @[900px]:items-start">
      {/* 左卡：智能跟随与刷新 */}
      <SectionCard
        icon="navProviders"
        title={t("智能跟随与联动")}
        subtitle={t("本体自动识别活跃工具与账号，低频判定默认收起")}
      >
        <SmartFollowBody
          linkage={linkage}
          disabled={disabled || linkageSaving}
          ignoredCount={ignoredCount}
          onClearIgnored={onClearIgnored}
          onPatch={onLinkagePatch}
          footer={
            <div className="flex flex-wrap items-center gap-2 border-t border-jn-line pt-3">
              <Icon name="refresh" size="sm" className="text-jn-text-2" />
              <span className="text-xs font-semibold text-jn-text-2">{t("自动刷新间隔")}</span>
              <Select
                variant="field"
                width="full"
                className="h-8 w-[94px]"
                label={t("自动刷新间隔")}
                disabled={disabled || savingKey("refresh_minutes")}
                value={String(settings.refresh_minutes)}
                options={refreshOptions}
                onChange={(v) => onDisplayPatch({ refresh_minutes: Number(v) })}
              />
              <span className="flex-1" />
              <IslandActionButton action="refresh" icon="refresh" label={t("立即刷新")} done={t("已开始刷新")} />
            </div>
          }
        />
      </SectionCard>

      {/* 右卡：连接与分身完整表 */}
      <IslandClonesTable settings={settings} ready={ready} />
    </div>
  )
}
