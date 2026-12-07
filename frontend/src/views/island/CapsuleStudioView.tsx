import { useEffect, useRef, useState } from "react"
import { api, isTauri, listenEvent, type AppSettings, type IslandLinkageDto, type IslandStyle } from "@/lib/api"
import { EVENTS } from "@/lib/events"
import { resolveSwitchSpotlight, type SwitchSpotlightInput } from "@/lib/islandDemoModel"
import {
  capsuleBotAnyEnabled,
  capsulePresetLabel,
  capsulePresetPatch,
  detectCapsulePreset,
  type CapsulePresetId,
} from "@/lib/islandPresets"
import { useToast } from "@/components/ui/Toast"
import { ContentTransition } from "@/components/ui/LoadingSurface"
import {
  CapsuleStudioStage,
  MiniCapsuleAvatar,
  type CapsuleStudioState,
  type DemoSpotlightCue,
} from "@/components/island/demo"
import { Icon } from "@/icons"
import { Button, StatusPill, Tabs } from "@/ui"
import { CapsuleAppearanceTab, CapsuleFlowTab, CapsuleLinkageTab } from "./CapsuleStudioTabs"

export type CapsuleTab = "appearance" | "flow" | "linkage"

export interface CapsuleStudioViewProps {
  settings: AppSettings
  linkage: IslandLinkageDto
  activeStyle: IslandStyle
  ready: boolean
  disabled: boolean
  savingKey: (key: string) => boolean
  tab: CapsuleTab
  previewState: CapsuleStudioState
  ignoredCount: number
  onBack: () => void
  onSwitchTab: (tab: CapsuleTab) => void
  onPreviewStateChange: (next: CapsuleStudioState) => void
  onGoClassic: () => void
  onActivateCapsule: () => void
  onDisplayPatch: (patch: Partial<Pick<AppSettings, "island_opacity" | "island_scale" | "refresh_minutes">>) => void
  onTopmost: (on: boolean) => void
  onDock: (on: boolean) => void
  onHorizontalDockFull: (on: boolean) => void
  onDnd: (on: boolean) => void
  onLinkagePatch: (patch: Partial<IslandLinkageDto>) => void
  onClearIgnored: () => void
}

/** 二级页：胶囊灵动岛主题工作台（I-02 / I-03） */
export function CapsuleStudioView({
  settings,
  linkage,
  activeStyle,
  ready,
  disabled,
  savingKey,
  tab,
  previewState,
  ignoredCount,
  onBack,
  onSwitchTab,
  onPreviewStateChange,
  onGoClassic,
  onActivateCapsule,
  onDisplayPatch,
  onTopmost,
  onDock,
  onHorizontalDockFull,
  onDnd,
  onLinkagePatch,
  onClearIgnored,
}: CapsuleStudioViewProps) {
  const toast = useToast()
  const linkageSaving = savingKey("island_linkage")
  const activePreset = detectCapsulePreset(linkage)
  const anyBotOn = capsuleBotAnyEnabled(linkage)
  const orbEnabled = Boolean(linkage.bot_orb_enabled)
  const [orbActive, setOrbActive] = useState(false)
  const [orbBusy, setOrbBusy] = useState(false)
  const [spotlight, setSpotlight] = useState<DemoSpotlightCue | null>(null)
  const spotlightSeq = useRef(0)

  const triggerSpotlight = (input: SwitchSpotlightInput) => {
    const spec = resolveSwitchSpotlight(input)
    spotlightSeq.current += 1
    onPreviewStateChange(spec.state)
    setSpotlight({ id: spotlightSeq.current, ...spec })
  }

  useEffect(() => {
    if (!isTauri) return
    let disposed = false
    let off: (() => void) | undefined
    void api
      .botOrbState()
      .then((st) => {
        if (!disposed) setOrbActive(st.active)
      })
      .catch(() => {})
    void listenEvent(EVENTS.BOT_ORB_STATE, (st) => {
      if (!disposed) setOrbActive(st.active)
    }).then((un) => {
      if (disposed) un()
      else off = un
    })
    return () => {
      disposed = true
      off?.()
    }
  }, [])

  const toggleBotOrb = async () => {
    if (orbBusy) return
    if (!isTauri) {
      const next = !orbActive
      setOrbActive(next)
      toast.success(next ? "预览：已放出独立 Bot 圆球" : "预览：已召回独立 Bot 圆球")
      return
    }
    setOrbBusy(true)
    try {
      const st = orbActive ? await api.botOrbRecall() : await api.botOrbDetach(null, null)
      setOrbActive(st.active)
      toast.success(st.active ? "已放出独立 Bot 圆球" : "已召回独立 Bot 圆球")
    } catch (reason) {
      toast.danger("操作失败", String(reason))
    } finally {
      setOrbBusy(false)
    }
  }

  const applyPreset = (id: CapsulePresetId) => {
    onLinkagePatch(capsulePresetPatch(id))
    triggerSpotlight({ key: "preset", value: id })
    toast.success(`已套用「${capsulePresetLabel(id)}」预设`)
  }

  return (
    <div className="flex flex-col gap-3.5">
      {/* 融合二级顶栏 */}
      <header className="flex flex-wrap items-center gap-3">
        <button
          type="button"
          aria-label="返回灵动岛"
          onClick={onBack}
          className="jn-interactive inline-flex h-9 cursor-pointer items-center gap-1.5 rounded-full border border-jn-line bg-jn-surface pl-2.5 pr-3.5 text-[12.5px] font-semibold text-jn-text-2 shadow-jn-surface hover:text-jn-text"
        >
          <Icon name="arrowLeft" size="sm" />
          灵动岛
        </button>

        <div className="flex items-center gap-2.5">
          <MiniCapsuleAvatar happy={tab === "flow"} />
          <h1 className="text-[17px] font-bold text-jn-text">胶囊灵动岛</h1>
          <StatusPill tone={activeStyle === "capsule" ? "success" : "neutral"}>
            {activeStyle === "capsule" ? "使用中" : "备选样式"}
          </StatusPill>
        </div>

        <span className="hidden flex-1 @[820px]:block" />

        {/* 顶栏三段导航（复用全局 Tabs：弹簧滑动胶囊 + 悬停跟随） */}
        <Tabs
          value={tab}
          onChange={onSwitchTab}
          ariaLabel="胶囊灵动岛设置分组"
          className="border border-jn-line"
          items={[
            { key: "appearance", icon: "palette", label: "外观与预设" },
            { key: "flow", icon: "spark", label: "流向与互动" },
            { key: "linkage", icon: "navProviders", label: "联动与分身" },
          ]}
        />

        <span className="hidden flex-1 @[820px]:block" />

        {activeStyle !== "capsule" ? (
          <Button
            kind="primary"
            size="sm"
            icon="check"
            disabled={disabled || savingKey("island_style")}
            onClick={onActivateCapsule}
          >
            切换为胶囊样式
          </Button>
        ) : (
          <button
            type="button"
            onClick={onGoClassic}
            className="jn-interactive inline-flex h-[34px] cursor-pointer items-center gap-1.5 rounded-full bg-jn-well px-3 text-xs font-medium text-jn-text-2 hover:bg-jn-track/70 hover:text-jn-text"
          >
            <Icon name="panelTop" size="xs" />
            经典卡片
          </button>
        )}
      </header>

      {/* 顶部宽幅沉浸胶囊舞台 */}
      <CapsuleStudioStage
        settings={settings}
        linkage={linkage}
        previewState={previewState}
        onPreviewStateChange={onPreviewStateChange}
        spotlight={spotlight}
      />

      {/* 下方按分段切换的模块化 Bento 调音台 */}
      <ContentTransition identity={tab}>
        {tab === "appearance" ? (
          <CapsuleAppearanceTab
            settings={settings}
            activePreset={activePreset}
            disabled={disabled}
            linkageSaving={linkageSaving}
            savingKey={savingKey}
            onApplyPreset={applyPreset}
            onDisplayPatch={onDisplayPatch}
            onTopmost={onTopmost}
            onDock={onDock}
            onHorizontalDockFull={onHorizontalDockFull}
            onDnd={onDnd}
            onSpotlight={triggerSpotlight}
          />
        ) : tab === "flow" ? (
          <CapsuleFlowTab
            settings={settings}
            linkage={linkage}
            activeStyle={activeStyle}
            anyBotOn={anyBotOn}
            orbEnabled={orbEnabled}
            orbActive={orbActive}
            orbBusy={orbBusy}
            disabled={disabled}
            linkageSaving={linkageSaving}
            onLinkagePatch={onLinkagePatch}
            onToggleBotOrb={() => void toggleBotOrb()}
            onSpotlight={triggerSpotlight}
          />
        ) : (
          <CapsuleLinkageTab
            settings={settings}
            linkage={linkage}
            ready={ready}
            disabled={disabled}
            linkageSaving={linkageSaving}
            ignoredCount={ignoredCount}
            savingKey={savingKey}
            onClearIgnored={onClearIgnored}
            onLinkagePatch={onLinkagePatch}
            onDisplayPatch={onDisplayPatch}
          />
        )}
      </ContentTransition>
    </div>
  )
}
