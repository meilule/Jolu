import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { useI18n } from "@/i18n"
import { animate, SPRING, useMotionValue } from "@/motion"
import { FollowingBar, SignalRing } from "@/components/island/IslandLinkageBits"
import { CapsuleIsland } from "@/components/island/CapsuleIsland"
import { IslandControlPanel } from "@/components/island/IslandControlPanel"
import { IslandExprLab } from "@/components/island/IslandExprLab"
import { DockControls, FreeControls } from "@/components/island/PreviewControls"
import { RecapCard } from "@/components/island/RecapCard"
import { useIslandHitReporter } from "@/hooks/useIslandHitRegion"
import { useIslandTheater } from "@/hooks/useIslandTheater"
import { useIslandWindowModel } from "@/hooks/useIslandWindowModel"
import { useIslandWindowShell } from "@/hooks/useIslandWindowShell"
import { api, isTauri, listenEvent, type IslandHitRectDto } from "@/lib/api"
import { playOrbPopSound, playOrbRecallSound } from "@/lib/botOrbAudio"
import { evaluatePullOut } from "@/lib/botOrbPhysics"
import { useBotOrbConfig } from "@/hooks/useBotOrbConfig"
import { EVENTS } from "@/lib/events"
import { createIslandConnectionControl } from "@/lib/islandConnectionActions"
import type { BotExpr, BotProp, BotShot } from "@/lib/botExpression"
import type { TheaterAction } from "@/lib/islandTheater"
import { capsuleUsesEdgeTab } from "@/lib/islandViewState"
import { LiveCountsContext } from "@/lib/liveCounts"

/**
 * 胶囊灵动岛舞台窗口（island-rendering-tech.md + jolu-new.pen R2-I-01～07）：
 * - 固定尺寸透明舞台窗口 + 后端轮廓命中鼠标穿透；
 * - 完整集成长按快捷动作轮盘（R2-I-06）、看向主窗口方位（R2-I-06）、bot 道具小剧场（R2-I-05）与今日回顾成就卡（R2-I-07）。
 */
const PEEK_DELAY_MS = 400

export function CapsuleWindow() {
  const { t } = useI18n()
  const menuBusy = useRef(false)
  const stageRef = useRef<HTMLDivElement>(null)
  const capsuleHoverRef = useRef(false)
  const lastRectsRef = useRef<IslandHitRectDto[]>([])
  const dragBlockedRef = useRef(false)
  const suppressPokeClickRef = useRef(false)
  const { report: reportHitRegion, cancel: cancelHitReport } = useIslandHitReporter()
  const shell = useIslandWindowShell(menuBusy, dragBlockedRef)
  const {
    mode,
    edge,
    peek,
    dragging,
    connectionMenuOpen,
    snapEdge,
    setMode,
    setEdge,
    setPeek,
    setConnectionMenuOpen,
    openDockEdge,
    draggingRef,
    dockedRef,
    expandedRef,
    edgeRef,
    peekRef,
    peekTimer,
    snapIndicator,
    onPointerDown,
    undock,
    collapseExpanded,
  } = shell

  const model = useIslandWindowModel({ capsule: true, mode, peek, dragging })
  const [previewExpr, setPreviewExpr] = useState<BotExpr | null>(null)
  const [previewProp, setPreviewProp] = useState<BotProp>("none")
  const [previewBubble, setPreviewBubble] = useState(false)
  const [previewLightBg, setPreviewLightBg] = useState(false)
  const [panelMode, setPanelMode] = useState<"overview" | "controls">("overview")
  const [botActivity, setBotActivity] = useState<{ shot: BotShot | null; inactiveMs: number }>({ shot: null, inactiveMs: 0 })
  const [quickToast, setQuickToast] = useState<string | null>(null)
  const quickToastTimer = useRef(0)
  // ---------- I-24 独立 Bot 圆球离巢/回巢状态、靠近预扩展与零重渲染 GPU 橡皮筋拉丝 ----------
  const [orbDetached, setOrbDetached] = useState(false)
  const [orbApproaching, setOrbApproaching] = useState(false)
  const [pullingOrb, setPullingOrb] = useState(false)
  const pullX = useMotionValue(0)
  const pullY = useMotionValue(0)
  const pullScale = useMotionValue(1)
  const tetherLineRef = useRef<SVGLineElement | null>(null)
  const pullMotion = useMemo(
    () => ({ x: pullX, y: pullY, scale: pullScale, tetherRef: tetherLineRef }),
    [pullX, pullY, pullScale],
  )

  const {
    data,
    settings,
    linkage,
    mainWindowCenter,
    profile,
    cloneId,
    connections,
    connectionsLoading,
    active,
    refreshActive,
    quota,
    balance,
    gateway,
    live,
  } = model
  menuBusy.current = model.refreshingRef.current || quota.loading || balance.loading

  const showQuickFeedback = useCallback((text: string) => {
    window.clearTimeout(quickToastTimer.current)
    setQuickToast(text)
    quickToastTimer.current = window.setTimeout(() => setQuickToast(null), 2400)
  }, [])
  useEffect(() => () => window.clearTimeout(quickToastTimer.current), [])

  // 同步后端独立 Bot 圆球状态（本岛负责本体或当前所属分身的缩窄与靠近预扩展）
  useEffect(() => {
    if (!isTauri) return
    let disposed = false
    let off: (() => void) | undefined
    const apply = (state: { active: boolean; owner_island: string | null; approaching?: boolean }) => {
      if (disposed) return
      const isMine = state.active && (state.owner_island ?? null) === cloneId
      setOrbDetached(isMine)
      setOrbApproaching(isMine && Boolean(state.approaching))
    }
    void api.botOrbState().then(apply).catch(() => {})
    void listenEvent(EVENTS.BOT_ORB_STATE, apply).then((un) => {
      if (disposed) un()
      else off = un
    })
    return () => {
      disposed = true
      off?.()
    }
  }, [cloneId])

  const orbEnabled = Boolean(linkage.bot_orb_enabled)
  const orbMuted = Boolean(settings.dnd) || !linkage.bot_orb_sound
  const { config: orbConfig } = useBotOrbConfig()
  const pullThresholdRef = useRef(orbConfig.pullThresholdPx)
  pullThresholdRef.current = orbConfig.pullThresholdPx

  const detachBotOrb = useCallback((screenX?: number, screenY?: number) => {
    if (!orbEnabled) return
    playOrbPopSound(orbMuted)
    setPullingOrb(false)
    pullX.set(0)
    pullY.set(0)
    pullScale.set(1)
    dragBlockedRef.current = false
    if (isTauri && lastRectsRef.current.length > 0) {
      // 切到独立圆球前先立刻释放主胶囊的强制交互锁，避免透明大舞台挡住桌面点击
      reportHitRegion(lastRectsRef.current, false, true)
    }
    if (!isTauri) {
      setOrbDetached(true)
      showQuickFeedback(t("预览：已拔出独立 Bot 圆球（可点顶栏「独立圆球」页签完整体验）"))
      return
    }
    void api
      .botOrbDetach(screenX ?? null, screenY ?? null)
      .then((st) => {
        const isMine = st.active && (st.owner_island ?? null) === cloneId
        setOrbDetached(isMine)
        setOrbApproaching(isMine && Boolean(st.approaching))
      })
      .catch((err) => showQuickFeedback(t("放出圆球失败：{err}", { err: String(err) })))
  }, [orbEnabled, orbMuted, cloneId, showQuickFeedback, reportHitRegion, pullX, pullY, pullScale, t])

  const recallBotOrb = useCallback(() => {
    playOrbRecallSound(orbMuted)
    setOrbApproaching(false)
    if (!isTauri) {
      setOrbDetached(false)
      showQuickFeedback(t("预览：已召回小 Bot 回巢"))
      return
    }
    void api
      .botOrbRecall()
      .then(() => {
        setOrbDetached(false)
        setOrbApproaching(false)
      })
      .catch((err) => showQuickFeedback(t("召回失败：{err}", { err: String(err) })))
  }, [orbMuted, showQuickFeedback, t])

  // 通知后端展开态变化
  useEffect(() => {
    if (!isTauri) return
    void api.islandSetExpanded(mode === "expanded").catch(() => {})
  }, [mode])

  useEffect(() => () => cancelHitReport(), [cancelHitReport])

  const dockEdge = mode === "docked" ? edge : mode === "expanded" ? openDockEdge.current : null
  const visualDockEdge = dragging ? (snapEdge ?? null) : dockEdge
  const horizontalFull = settings.island_horizontal_dock_full ?? true
  const horizontalFullRef = useRef(horizontalFull)
  horizontalFullRef.current = horizontalFull
  const edgeTab = capsuleUsesEdgeTab(dockEdge, mode, peek, horizontalFull)
  const scale = settings.island_scale / 100
  const reduced = Boolean(settings.reduce_motion)

  // ---------- R2-I-05 道具剧场 + R2-I-07 今日回顾与成就 ----------
  const runningCount = data.sessions?.filter((s) => s.state === "running").length ?? 0
  const writing = data.working ?? (!data.sessionStatusUnknown && runningCount > 0)
  const gatewayLive = gateway.relay || gateway.bridgeActive
  const theater = useIslandTheater({
    linkage,
    dnd: settings.dnd,
    platform: data.platform,
    platformName: data.platformName,
    connectionName: active?.name ?? null,
    writing,
    activeSessionId: data.sessions?.[0]?.id ?? null,
    shot: botActivity.shot,
    inactiveMs: botActivity.inactiveMs,
    todayTokens: live.todayTokens ?? null,
    gateway: gatewayLive ? gateway : null,
    isClone: Boolean(cloneId),
  })

  const handleTheaterAction = useCallback((action: TheaterAction) => {
    theater.dismissCue()
    if (!isTauri) {
      if (action.kind !== "none") showQuickFeedback(t("预览：触发「{kind}」跳转", { kind: action.kind }))
      return
    }
    if (action.kind === "checkin") void api.openMainSection("checkin").catch(() => {})
    else if (action.kind === "usage") void api.openMainUsage(data.platform, data.usageConnectionId ?? null).catch(() => {})
    else if (action.kind === "gateway") void api.openMainSection("gateway").catch(() => {})
    else if (action.kind === "session") void api.openMainSession(action.platform, action.sessionId).catch(() => {})
  }, [theater, data.platform, data.usageConnectionId, showQuickFeedback, t])

  // ---------- I-24 按住 Bot 拉丝拖出独立圆球（取消主胶囊长按横条，避免妨碍拖出） ----------
  const onBotFacePointerDown = useCallback((event: React.PointerEvent) => {
    if (event.button !== 0 || event.detail > 1) return
    event.stopPropagation()
    const canPullOut = orbEnabled && !orbDetached && mode !== "expanded"
    if (!canPullOut) return

    const fallbackEl = event.currentTarget as HTMLElement
    const pointerId = event.pointerId
    const startX = event.clientX
    const startY = event.clientY
    let pullingOut = false
    let snappedOut = false
    let captured = false

    const releaseCapture = () => {
      if (!captured) return
      captured = false
      try { fallbackEl.releasePointerCapture(pointerId) } catch { /* ignore */ }
    }

    // 首帧立刻捕获指针，防止高速往下拖拽在首帧就跨出 40px 胶囊边界丢失 pointermove
    try {
      fallbackEl.setPointerCapture(pointerId)
      captured = true
    } catch { /* ignore */ }

    const onMove = (ev: PointerEvent) => {
      const dx = ev.clientX - startX
      const dy = ev.clientY - startY
      const dist = Math.hypot(dx, dy)
      if (dist > 6 && !pullingOut) {
        pullingOut = true
        dragBlockedRef.current = true
        suppressPokeClickRef.current = true
        setPullingOrb(true)
        if (isTauri && lastRectsRef.current.length > 0) {
          reportHitRegion(lastRectsRef.current, true, true)
        }
      }
      if (!pullingOut) return

      const evalRes = evaluatePullOut(dx, dy, pullThresholdRef.current)
      if (evalRes.phase === "snapped") {
        snappedOut = true
        suppressPokeClickRef.current = true
        cleanup()
        detachBotOrb(ev.screenX, ev.screenY)
        return
      }
      const rx = evalRes.phase === "stretching" ? evalRes.rubberX : dx * 0.25
      const ry = evalRes.phase === "stretching" ? evalRes.rubberY : dy * 0.25
      const prog = evalRes.phase === "stretching" ? evalRes.progress : 0.05
      // 直接写入 GPU MotionValue 与 SVG 线属性：拖拽过程 0 次 React 重渲染，满帧丝滑
      pullX.set(rx)
      pullY.set(ry)
      pullScale.set(1 + prog * 0.12)
      const line = tetherLineRef.current
      if (line) {
        line.setAttribute("x1", String(-rx))
        line.setAttribute("y1", String(-ry))
        line.setAttribute("stroke-opacity", String(0.35 + prog * 0.45))
        line.setAttribute("stroke-width", String(Math.max(2, 8 - prog * 5)))
      }
    }

    const onUp = () => {
      const wasPulling = pullingOut
      const didSnap = snappedOut
      cleanup()
      if (wasPulling && !didSnap) {
        dragBlockedRef.current = false
        if (isTauri && lastRectsRef.current.length > 0) {
          reportHitRegion(lastRectsRef.current, false, true)
        }
        // 未拉满 36px 松手时用弹簧丝滑回弹回槽位，不再硬跳
        const done = animate(pullX, 0, SPRING.orbRecall)
        animate(pullY, 0, SPRING.orbRecall)
        animate(pullScale, 1, SPRING.orbRecall)
        void done.then(() => setPullingOrb(false))
      }
    }

    const cleanup = () => {
      releaseCapture()
      window.removeEventListener("pointermove", onMove)
      window.removeEventListener("pointerup", onUp)
      window.removeEventListener("pointercancel", onUp)
      window.removeEventListener("blur", onUp)
    }

    window.addEventListener("pointermove", onMove)
    window.addEventListener("pointerup", onUp)
    window.addEventListener("pointercancel", onUp)
    window.addEventListener("blur", onUp)
  }, [orbEnabled, orbDetached, mode, detachBotOrb, reportHitRegion, pullX, pullY, pullScale])

  useEffect(() => {
    if (mode !== "expanded") {
      setPanelMode("overview")
      setConnectionMenuOpen(false)
    }
  }, [mode, setConnectionMenuOpen])

  // 右键胶囊不再弹 440px 传统菜单，直接原地展开到内置「窗口控制面」（I-08）
  const onCapsuleContextMenu = useCallback((event: React.MouseEvent) => {
    event.preventDefault()
    event.stopPropagation()
    if (peekTimer.current) window.clearTimeout(peekTimer.current)
    if (mode !== "expanded") {
      openDockEdge.current = mode === "docked" ? edge : profile.dock.edge ?? null
      setMode("expanded")
    }
    setConnectionMenuOpen(false)
    setPanelMode("controls")
  }, [edge, mode, openDockEdge, peekTimer, profile.dock.edge, setConnectionMenuOpen, setMode])

  // 强制交互态：内嵌抽屉、控制面、拖动、拔出拉丝或今日回顾卡展开时关闭鼠标穿透
  const interactive = connectionMenuOpen || panelMode === "controls" || dragging || pullingOrb || theater.recapOpen
  useEffect(() => {
    if (!isTauri || lastRectsRef.current.length === 0) return
    reportHitRegion(lastRectsRef.current, interactive, true)
  }, [interactive, reportHitRegion])

  const onHitRects = useCallback((rects: IslandHitRectDto[], immediate = false) => {
    lastRectsRef.current = rects
    reportHitRegion(rects, interactive, immediate)
  }, [interactive, reportHitRegion])

  const onCapsuleHover = useCallback((over: boolean) => {
    capsuleHoverRef.current = over
    if (peekTimer.current) { window.clearTimeout(peekTimer.current); peekTimer.current = null }
    if (!over) {
      if (peekRef.current) setPeek(false)
      return
    }
    if (draggingRef.current || !dockedRef.current || expandedRef.current) return
    if (horizontalFullRef.current && (edgeRef.current === "top" || edgeRef.current === "bottom")) return
    peekTimer.current = window.setTimeout(() => setPeek(true), PEEK_DELAY_MS)
  }, [peekTimer, peekRef, draggingRef, dockedRef, expandedRef, edgeRef, setPeek])

  const onCapsulePointerMove = useCallback((event: React.PointerEvent) => {
    if (!dockedRef.current || !peekRef.current || expandedRef.current) return
    const target = event.target as HTMLElement | null
    if (target?.closest("[data-capsule-island]")) return
    setPeek(false)
  }, [dockedRef, peekRef, expandedRef, setPeek])

  const anchorClass =
    dockEdge === "top" ? "top-0 left-1/2 -translate-x-1/2"
      : dockEdge === "bottom" ? "bottom-0 left-1/2 -translate-x-1/2"
        : dockEdge === "left" ? "left-0 top-1/2 -translate-y-1/2"
          : dockEdge === "right" ? "right-0 top-1/2 -translate-y-1/2"
            : "top-1 left-1/2 -translate-x-1/2"

  const stageBody = (
    <div
      ref={stageRef}
      style={{ opacity: settings.island_opacity / 100 }}
      className={`relative h-full w-full ${dragging ? "island-dragging" : ""}`}
      onContextMenu={onCapsuleContextMenu}
      onPointerDown={onPointerDown}
      onPointerMove={onCapsulePointerMove}
      onDragStart={(e) => e.preventDefault()}
    >
      {snapIndicator}
      <div className="absolute inset-0" style={{ zoom: scale }}>
        <div className={`absolute w-max ${anchorClass}`}>
          <div className="relative flex flex-col items-center">
            <SignalRing signal={data.signal} round={mode === "expanded" ? "rounded-[28px]" : "rounded-full"} />
            <CapsuleIsland
              data={data}
              open={mode === "expanded"}
              mini={edgeTab}
              connectionMenuOpen={connectionMenuOpen}
              onConnectionMenuOpenChange={setConnectionMenuOpen}
              panelMode={panelMode}
              onPanelModeChange={setPanelMode}
              onOpenChange={(next) => {
                if (next) {
                  openDockEdge.current = mode === "docked" ? edge : profile.dock.edge ?? null
                  setMode("expanded")
                  setPanelMode("overview")
                  setConnectionMenuOpen(false)
                } else {
                  setPanelMode("overview")
                  collapseExpanded(capsuleHoverRef.current)
                }
              }}
              dragging={dragging}
              refreshing={refreshActive}
              dockEdge={dockEdge}
              visualDockEdge={visualDockEdge}
              gateway={gatewayLive ? gateway : null}
              linkage={linkage}
              lookAtPhysical={mainWindowCenter}
              theaterCue={theater.activeCue}
              onTheaterAction={handleTheaterAction}
              onBotFacePointerDown={onBotFacePointerDown}
              suppressPokeClickRef={suppressPokeClickRef}
              onBotActivity={setBotActivity}
              canViewRecap={theater.canViewRecap && !cloneId}
              orbDetached={orbDetached}
              orbApproaching={orbApproaching}
              onRecallOrb={recallBotOrb}
              pullingOrb={pullingOrb}
              pullMotion={pullMotion}
              onOpenRecap={() => {
                collapseExpanded(false)
                theater.setRecapOpen(true)
              }}
              zoom={scale}
              reduced={reduced}
              previewExpr={previewExpr}
              previewProp={previewProp}
              previewBubble={previewBubble}
              onHoverChange={onCapsuleHover}
              onHitRects={onHitRects}
              connectionControl={createIslandConnectionControl({
                connections,
                selectedId: active?.id,
                cloneId,
                linkage,
                loading: connectionsLoading,
                isTauri,
                api,
                onPreviewFeedback: showQuickFeedback,
              })}
              controlPanel={
                <IslandControlPanel
                  style="capsule"
                  settings={settings}
                  cloneId={cloneId}
                  onBack={() => setPanelMode("overview")}
                  onCollapse={() => collapseExpanded(false)}
                  onFeedback={showQuickFeedback}
                  orbDetached={orbDetached}
                  onToggleOrb={orbEnabled || orbDetached ? () => (orbDetached ? recallBotOrb() : detachBotOrb()) : undefined}
                />
              }
            />

            {quickToast && (
              <div
                role="status"
                data-quick-toast
                className={dockEdge === "bottom" ? "cap-quick-toast cap-quick-toast-top" : "cap-quick-toast"}
              >
                {quickToast}
              </div>
            )}

            {theater.recapOpen && (
              <div className="mt-3">
                <RecapCard
                  recap={theater.recapData}
                  onOpenUsage={() => {
                    theater.dismissRecapToday()
                    if (isTauri) void api.openMainUsage(null, null).catch(() => {})
                    else showQuickFeedback(t("预览：打开今日用量"))
                  }}
                  onDismiss={theater.dismissRecapToday}
                  onClearAchievements={theater.resetAchievements}
                />
              </div>
            )}
          </div>
          {mode === "expanded" && (
            <div className="mt-2 flex justify-center">
              <FollowingBar following={data.following} />
            </div>
          )}
        </div>
      </div>
    </div>
  )

  return (
    <LiveCountsContext.Provider value={live.counts}>
      {isTauri ? (
        stageBody
      ) : (
        <div className="relative flex min-h-[720px] w-full flex-col items-center">
          <div
            data-testid="island-preview-stage"
            className="relative h-[640px] w-[520px] max-w-full overflow-hidden rounded-[20px] border border-jn-line shadow-jn-surface transition-colors"
            style={{
              background: previewLightBg
                ? "linear-gradient(135deg, #e7edf0 0%, #dce7e2 52%, #eef2f3 100%)"
                : "linear-gradient(135deg, #121820 0%, #1a2420 52%, #111518 100%)",
            }}
          >
            {stageBody}
          </div>

          <div className="panel mt-3 flex flex-wrap items-center gap-2 rounded-[12px] border border-jn-line bg-jn-surface px-3.5 py-2 text-[11px] shadow-jn-surface">
            {dockEdge
              ? <DockControls edge={edge} onEdge={(e) => { setEdge(e); setMode("docked") }} onUndock={undock} />
              : <FreeControls mode={mode} onMode={setMode} onDock={(e) => { setEdge(e); setMode("docked") }} />}
            <span className="h-3.5 w-px bg-jn-line" />
            <button
              type="button"
              className={`rounded border px-2 py-0.5 ${previewBubble ? "border-jn-primary text-jn-primary-ink" : "border-jn-line text-jn-text-2"}`}
              onClick={() => setPreviewBubble((v) => !v)}
            >
              {previewBubble ? t("液体气泡：开") : t("液体气泡：关")}
            </button>
            <button
              type="button"
              className={`rounded border px-2 py-0.5 ${theater.recapOpen ? "border-jn-primary text-jn-primary-ink" : "border-jn-line text-jn-text-2"}`}
              onClick={() => theater.setRecapOpen((v) => !v)}
            >
              {theater.recapOpen ? t("今日回顾：开") : t("今日回顾：关")}
            </button>
            <button
              type="button"
              className="rounded border border-jn-line px-2 py-0.5 text-jn-text-2"
              onClick={() => setPreviewLightBg((v) => !v)}
            >
              {previewLightBg ? t("桌面壁纸：浅色") : t("桌面壁纸：深色")}
            </button>
          </div>

          <div className="panel fixed right-4 top-16 z-50 max-h-[calc(100vh-6rem)] w-[300px] overflow-y-auto rounded-[14px] border border-jn-line bg-jn-surface p-3 shadow-jn-surface">
            <IslandExprLab onPreview={setPreviewExpr} onPreviewProp={setPreviewProp} />
          </div>
        </div>
      )}
    </LiveCountsContext.Provider>
  )
}
