/**
 * 灵动岛页 —— 设计稿 `docs/ui/jolu-new.pen` A3（I-01 / I-02 / I-03 / I-04 / I-01-M）。
 *
 * 两级信息架构：
 * - 一级页：顶部总控条 + 经典卡片 / 胶囊灵动岛双大活体动效演示卡片 + 底部共享分身摘要条；
 * - 二级页：融合顶栏 + 顶部宽幅沉浸舞台 + 下方 Bento 调音台（胶囊 3 分段，经典极简双栏）。
 */
import { useEffect, useState } from "react"
import { useI18n } from "@/i18n"
import { resolveIslandLinkage, type IslandStyle } from "@/lib/api"
import { PENDING_ISLAND_TAB_KEY, resetBotOrbConfig } from "@/lib/botOrbConfig"
import { capsuleDefaultLinkagePatch } from "@/lib/islandPresets"
import { IGNORED_UNREGISTERED_STORAGE_KEY, readIgnoredUnregistered, writeIgnoredUnregistered } from "@/lib/islandDynamicFollow"
import { useSettings } from "@/hooks/useSettings"
import { useToast } from "@/components/ui/Toast"
import { ContentTransition, LoadingSurface } from "@/components/ui/LoadingSurface"
import type { CapsuleStudioState, ClassicStudioState } from "@/components/island/demo"
import { IslandActionButton } from "@/components/island/IslandClonesCard"
import { Banner, Button, PageActions } from "@/ui"
import { CapsuleStudioView, type CapsuleTab } from "./island/CapsuleStudioView"
import { ClassicStudioView } from "./island/ClassicStudioView"
import { IslandHubView } from "./island/IslandHubView"

type IslandRoute = "hub" | "capsule" | "classic"

export function IslandView({ visible = true }: { visible?: boolean } = {}) {
  const { t } = useI18n()
  const toast = useToast()
  const cfg = useSettings()
  const s = cfg.settings
  const disabled = !cfg.ready
  const linkage = resolveIslandLinkage(s.island_linkage)
  const activeStyle: IslandStyle = s.island_style === "capsule" ? "capsule" : "classic"

  const [route, setRoute] = useState<IslandRoute>("hub")
  const [capsuleTab, setCapsuleTab] = useState<CapsuleTab>("appearance")
  const [capsulePreviewState, setCapsulePreviewState] = useState<CapsuleStudioState>("route")
  const [classicPreviewState, setClassicPreviewState] = useState<ClassicStudioState>("collapsed")
  const [classicClonesOpen, setClassicClonesOpen] = useState(false)

  const [ignoredCount, setIgnoredCount] = useState(() => readIgnoredUnregistered().size)
  useEffect(() => {
    const consumePendingTab = () => {
      try {
        const pending = window.localStorage.getItem(PENDING_ISLAND_TAB_KEY)
        if (pending === "orb") {
          window.localStorage.removeItem(PENDING_ISLAND_TAB_KEY)
          setCapsuleTab("orb")
          setRoute("capsule")
        }
      } catch { /* ignore */ }
    }
    consumePendingTab()
    const sync = (event: StorageEvent) => {
      if (event.key === null || event.key === IGNORED_UNREGISTERED_STORAGE_KEY) {
        setIgnoredCount(readIgnoredUnregistered().size)
      }
      if (event.key === null || event.key === PENDING_ISLAND_TAB_KEY) {
        consumePendingTab()
      }
    }
    window.addEventListener("storage", sync)
    window.addEventListener("focus", consumePendingTab)
    return () => {
      window.removeEventListener("storage", sync)
      window.removeEventListener("focus", consumePendingTab)
    }
  }, [])

  const clearIgnoredUnregistered = () => {
    writeIgnoredUnregistered(new Set())
    setIgnoredCount(0)
    toast.success(t("已恢复未收录凭证提醒"))
  }

  const openCapsule = (tab: CapsuleTab = "appearance") => {
    setCapsuleTab(tab)
    setCapsulePreviewState(tab === "flow" ? "theater" : "route")
    setRoute("capsule")
  }

  const openClassic = (expandClones = false) => {
    setClassicClonesOpen(expandClones)
    setRoute("classic")
  }

  const switchCapsuleTab = (tab: CapsuleTab) => {
    setCapsuleTab(tab)
    if (tab === "flow") setCapsulePreviewState("theater")
    else if (tab === "appearance") setCapsulePreviewState("route")
  }

  const activateStyle = (style: IslandStyle) => {
    if (activeStyle === style) return
    void cfg.setIslandStyle(style).then((ok) => {
      if (ok) toast.success(style === "capsule" ? t("已切换为胶囊灵动岛") : t("已切换为经典卡片"))
    })
  }

  const restoreStyleDefaults = async (style: IslandStyle) => {
    await cfg.setDisplayPreferences({
      island_opacity: 100,
      island_scale: 100,
      ...(style === "classic" ? { island_shrink_scale: 100 } : {}),
    })
    if (style === "capsule") {
      await cfg.setIslandHorizontalDockFull(true)
      await cfg.setIslandLinkage(capsuleDefaultLinkagePatch())
      resetBotOrbConfig()
      toast.success(t("已恢复胶囊灵动岛默认配置"))
    } else {
      toast.success(t("已恢复经典卡片默认外观"))
    }
  }

  return (
    <div className="@container flex w-full flex-col gap-3.5">
      <PageActions active={visible}>
        <IslandActionButton action="reset_layout" icon="scan" label={t("重置位置")} done={t("已重置窗口位置")} />
        {route === "hub" ? (
          <Button
            kind="ghost"
            size="sm"
            icon="refresh"
            loading={cfg.loading && cfg.ready}
            disabled={cfg.loading || cfg.saving}
            onClick={() => void cfg.reload()}
          >
            {t("重新读取")}
          </Button>
        ) : (
          <Button
            kind="ghost"
            size="sm"
            icon="retry"
            disabled={disabled || cfg.saving}
            onClick={() => void restoreStyleDefaults(route)}
          >
            {t("恢复默认")}
          </Button>
        )}
      </PageActions>

      {cfg.error && (
        <Banner
          tone="danger"
          action={
            <Button kind="ghost" size="sm" disabled={cfg.loading || cfg.saving} onClick={() => void cfg.reload()}>
              {t("重新读取")}
            </Button>
          }
        >
          {cfg.error}
        </Banner>
      )}

      <ContentTransition identity={`${cfg.ready}:${route}`}>
        {cfg.loading && !cfg.ready ? (
          <LoadingSurface layout="island" label={t("正在读取灵动岛配置")} />
        ) : route === "hub" ? (
          <IslandHubView
            settings={s}
            linkage={linkage}
            activeStyle={activeStyle}
            ready={cfg.ready}
            disabled={disabled}
            savingKey={cfg.isSaving}
            onVisibleChange={(on) => void cfg.setIslandVisible(on)}
            onDndChange={(on) => void cfg.setDnd(on)}
            onActivateStyle={activateStyle}
            onEnterCapsule={() => openCapsule("appearance")}
            onEnterClassic={() => openClassic(false)}
            onManageClones={() => (activeStyle === "capsule" ? openCapsule("linkage") : openClassic(true))}
          />
        ) : route === "capsule" ? (
          <CapsuleStudioView
            settings={s}
            linkage={linkage}
            activeStyle={activeStyle}
            ready={cfg.ready}
            disabled={disabled}
            savingKey={cfg.isSaving}
            tab={capsuleTab}
            previewState={capsulePreviewState}
            ignoredCount={ignoredCount}
            onBack={() => setRoute("hub")}
            onSwitchTab={switchCapsuleTab}
            onPreviewStateChange={setCapsulePreviewState}
            onGoClassic={() => openClassic(false)}
            onActivateCapsule={() => activateStyle("capsule")}
            onDisplayPatch={(patch) => void cfg.setDisplayPreferences(patch)}
            onTopmost={(on) => void cfg.setTopmost(on)}
            onDock={(on) => void cfg.setDockEnabled(on)}
            onHorizontalDockFull={(on) => void cfg.setIslandHorizontalDockFull(on)}
            onDnd={(on) => void cfg.setDnd(on)}
            onLinkagePatch={(patch) => void cfg.setIslandLinkage(patch)}
            onClearIgnored={clearIgnoredUnregistered}
          />
        ) : (
          <ClassicStudioView
            settings={s}
            linkage={linkage}
            activeStyle={activeStyle}
            ready={cfg.ready}
            disabled={disabled}
            savingKey={cfg.isSaving}
            previewState={classicPreviewState}
            clonesOpen={classicClonesOpen}
            ignoredCount={ignoredCount}
            onBack={() => setRoute("hub")}
            onPreviewStateChange={setClassicPreviewState}
            onToggleClones={() => setClassicClonesOpen((open) => !open)}
            onGoCapsule={() => openCapsule("appearance")}
            onActivateClassic={() => activateStyle("classic")}
            onDisplayPatch={(patch) => void cfg.setDisplayPreferences(patch)}
            onTopmost={(on) => void cfg.setTopmost(on)}
            onDock={(on) => void cfg.setDockEnabled(on)}
            onDnd={(on) => void cfg.setDnd(on)}
            onLinkagePatch={(patch) => void cfg.setIslandLinkage(patch)}
            onClearIgnored={clearIgnoredUnregistered}
          />
        )}
      </ContentTransition>
    </div>
  )
}
