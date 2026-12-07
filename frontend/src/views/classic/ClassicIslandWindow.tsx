import { useCallback, useEffect, useRef, useState } from "react"
import { FollowingBar, SignalRing } from "@/components/island/IslandLinkageBits"
import { DockedIsland } from "@/components/island/DockedIsland"
import { IslandControlPanel } from "@/components/island/IslandControlPanel"
import { IslandMotion } from "@/components/island/IslandMotion"
import { DockControls, FreeControls } from "@/components/island/PreviewControls"
import { IslandCollapsed, IslandExpanded } from "@/components/island/UsageIsland"
import { useIslandWindowModel } from "@/hooks/useIslandWindowModel"
import { useIslandWindowShell } from "@/hooks/useIslandWindowShell"
import { useIslandWindowSize } from "@/hooks/useIslandWindowSize"
import { api, isTauri } from "@/lib/api"
import { createIslandConnectionControl } from "@/lib/islandConnectionActions"
import { dockPulseActive } from "@/lib/dockPulse"
import { LiveCountsContext } from "@/lib/liveCounts"
import { CLAUDE_QUOTAS } from "@/mock/data"

/**
 * 经典灵动岛窗口（A2 + I-08）：
 * - 停靠条悬停 150ms 探出、离开 500ms 收回，缩放分 `island_scale` / `island_shrink_scale` 两档；
 * - 展开态采用图 2 深色进度条卡片，顶栏集成原生深色连接抽屉，右键或点击 ⚙ 原地翻切内置窗口控制面。
 */
export function ClassicIslandWindow() {
  const zoomRef = useRef(1)
  const shellRef = useIslandWindowSize(zoomRef)
  const menuBusy = useRef(false)
  const shell = useIslandWindowShell(menuBusy)
  const {
    mode,
    peek,
    edge,
    dragging,
    connectionMenuOpen,
    setMode,
    setEdge,
    setPeek,
    setConnectionMenuOpen,
    openDockEdge,
    draggingRef,
    dockedRef,
    peekTimer,
    snapIndicator,
    onPointerDown,
    undock,
    collapseExpanded,
  } = shell

  const [panelMode, setPanelMode] = useState<"overview" | "controls">("overview")

  const model = useIslandWindowModel({ capsule: false, mode, peek, dragging })
  const {
    data,
    settings,
    linkage,
    cloneId,
    connections,
    connectionsLoading,
    active,
    refreshActive,
    refreshSerial,
    quota,
    balance,
    quotaView,
    dockQuotas,
    quotaWindows,
    live,
  } = model
  menuBusy.current = model.refreshingRef.current || quota.loading || balance.loading

  useEffect(() => {
    if (mode !== "expanded") {
      setPanelMode("overview")
      setConnectionMenuOpen(false)
    }
  }, [mode, setConnectionMenuOpen])

  useEffect(() => {
    if (mode !== "expanded") return
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return
      if (connectionMenuOpen) {
        setConnectionMenuOpen(false)
      } else if (panelMode === "controls") {
        setPanelMode("overview")
      } else {
        collapseExpanded()
      }
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [mode, connectionMenuOpen, panelMode, setConnectionMenuOpen, collapseExpanded])

  // 右键经典灵动岛直接原地展开到内置「窗口控制面」（I-08）
  const onClassicContextMenu = useCallback((event: React.MouseEvent) => {
    event.preventDefault()
    event.stopPropagation()
    if (peekTimer.current) window.clearTimeout(peekTimer.current)
    if (mode !== "expanded") {
      openDockEdge.current = mode === "docked" ? edge : null
      setPeek(false)
      setMode("expanded")
    }
    setConnectionMenuOpen(false)
    setPanelMode("controls")
  }, [edge, mode, openDockEdge, peekTimer, setConnectionMenuOpen, setMode, setPeek])

  const onPeekEnter = useCallback(() => {
    if (draggingRef.current || !dockedRef.current) return
    if (peekTimer.current) window.clearTimeout(peekTimer.current)
    peekTimer.current = window.setTimeout(() => setPeek(true), 150)
  }, [draggingRef, dockedRef, peekTimer, setPeek])

  const onPeekLeave = useCallback(() => {
    if (draggingRef.current || !dockedRef.current) return
    if (peekTimer.current) window.clearTimeout(peekTimer.current)
    peekTimer.current = window.setTimeout(() => setPeek(false), 500)
  }, [draggingRef, dockedRef, peekTimer, setPeek])

  const shellPad = isTauri && (mode !== "docked" || peek) ? "p-3.5" : ""

  if (mode === "docked") {
    zoomRef.current = (peek ? settings.island_scale : settings.island_shrink_scale) / 100
    return (
      <LiveCountsContext.Provider value={live.counts}>
        <div
          ref={shellRef}
          style={{ opacity: settings.island_opacity / 100, zoom: peek ? settings.island_scale / 100 : settings.island_shrink_scale / 100 }}
          className={`flex w-fit flex-col items-center ${shellPad} ${dragging ? "island-dragging" : ""}`}
          onContextMenu={onClassicContextMenu}
          onPointerDown={onPointerDown}
          onMouseEnter={onPeekEnter}
          onMouseLeave={onPeekLeave}
        >
          {snapIndicator}
          {peek ? (
            <IslandCollapsed data={data} onExpand={() => setMode("expanded")} refreshKey={refreshSerial} refreshing={refreshActive} />
          ) : (
            <div
              onDoubleClick={undock}
              className={edge === "top" || edge === "bottom" ? "dock-contract-horizontal" : "dock-contract-vertical"}
            >
              <DockedIsland
                edge={edge}
                quotas={isTauri ? dockQuotas : CLAUDE_QUOTAS}
                unlimited={isTauri && quotaView.type === "unlimited"}
                unavailable={isTauri && !quotaWindows && quotaView.type !== "unlimited"}
                pulse={dockPulseActive(live.deltaPositive, live.deltaPhase, settings.dnd, dragging)}
                pulseKey={live.pulseSerial}
                refreshing={refreshActive}
                refreshKey={refreshSerial}
              />
            </div>
          )}
          {!isTauri && <DockControls edge={edge} onEdge={setEdge} onUndock={undock} />}
        </div>
      </LiveCountsContext.Provider>
    )
  }

  zoomRef.current = settings.island_scale / 100
  return (
    <LiveCountsContext.Provider value={live.counts}>
      <div
        ref={shellRef}
        style={{ opacity: settings.island_opacity / 100, zoom: settings.island_scale / 100 }}
        className={`flex w-fit flex-col items-center gap-3 ${shellPad} ${dragging ? "island-dragging" : ""}`}
        onContextMenu={onClassicContextMenu}
        onPointerDown={onPointerDown}
      >
        {snapIndicator}
        <div className="relative">
          <SignalRing signal={data.signal} round="rounded-[22px]" />
          <IslandMotion expanded={mode === "expanded"} dragging={dragging}>
            {mode === "collapsed" ? (
              <IslandCollapsed data={data} onExpand={() => setMode("expanded")} refreshKey={refreshSerial} refreshing={refreshActive} />
            ) : (
              <IslandExpanded
                data={data}
                connectionMenuOpen={connectionMenuOpen}
                onConnectionMenuOpenChange={setConnectionMenuOpen}
                panelMode={panelMode}
                onPanelModeChange={setPanelMode}
                refreshMinutes={settings.refresh_minutes}
                connectionControl={createIslandConnectionControl({
                  connections,
                  selectedId: active?.id,
                  cloneId,
                  linkage,
                  loading: connectionsLoading,
                  isTauri,
                  api,
                })}
                controlPanel={
                  <IslandControlPanel
                    style="classic"
                    settings={settings}
                    cloneId={cloneId}
                    onBack={() => setPanelMode("overview")}
                    onCollapse={collapseExpanded}
                  />
                }
                onCollapse={collapseExpanded}
                refreshKey={refreshSerial}
                refreshing={refreshActive}
              />
            )}
          </IslandMotion>
        </div>
        <FollowingBar following={data.following} />
        {!isTauri && (
          <FreeControls mode={mode} onMode={setMode} onDock={(e) => { setEdge(e); setMode("docked") }} />
        )}
      </div>
    </LiveCountsContext.Provider>
  )
}
