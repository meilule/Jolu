import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { useI18n } from "@/i18n"
import { Icon } from "@/icons"
import { canDirectWireRow, type AgentRow } from "@/lib/agentPage"
import { isDirectBridgeWiring } from "@/lib/directSwitch"
import { cn } from "@/lib/utils"
import {
  DURATION,
  EASE,
  m,
  Presence,
  SlideIndicator,
  SPRING,
  useEffectiveReducedMotion,
  useMotionValue,
  useSpring,
} from "@/motion"
import { Checkbox, Switch } from "@/ui"
import { AgentBadge, agentSurfaceKind } from "./AgentBadge"

const HIDDEN_DOCK_KEY = "jolu:direct:hidden-dock"
const SHOW_UNINSTALLED_KEY = "jolu:direct:show-uninstalled"

type DockScope = "all" | "cli" | "desktop"

function readHiddenDock(): string[] {
  try {
    const raw = localStorage.getItem(HIDDEN_DOCK_KEY)
    const parsed: unknown = raw ? JSON.parse(raw) : []
    return Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === "string") : []
  } catch {
    return []
  }
}

function writeHiddenDock(ids: string[]) {
  try {
    localStorage.setItem(HIDDEN_DOCK_KEY, JSON.stringify(ids))
  } catch {
    // 仅本机显隐偏好，失败不影响切换功能
  }
}

function readShowUninstalled(): boolean {
  try {
    const raw = localStorage.getItem(SHOW_UNINSTALLED_KEY)
    return raw === "1"
  } catch {
    return false
  }
}

function writeShowUninstalled(show: boolean) {
  try {
    localStorage.setItem(SHOW_UNINSTALLED_KEY, show ? "1" : "0")
  } catch {
    // 仅本机显隐偏好，失败不影响切换功能
  }
}

function dockStatusInfo(row: AgentRow, t: (key: string, params?: Record<string, string | number>) => string) {
  if (row.wiring?.is_direct_wired) {
    const isBridge = isDirectBridgeWiring(row.wiring)
    const hasAlert = row.wiring.drift === "unreachable" || row.wiring.drift === "credential_outdated"
    if (isBridge) {
      return {
        dotClass: hasAlert ? "bg-jn-danger" : "bg-jn-info",
        label: row.wiring.drift === "unreachable"
          ? t("单连接路由 · 监听未运行")
          : row.wiring.direct_connection_name
            ? t("单连接 · {name}", { name: row.wiring.direct_connection_name })
            : t("单连接路由"),
      }
    }
    return {
      dotClass: hasAlert ? "bg-jn-danger" : "bg-jn-primary",
      label: row.wiring.direct_connection_name
        ? t("直连 · {name}", { name: row.wiring.direct_connection_name })
        : t("已直连"),
    }
  }
  if (row.wiring?.is_relay_wired) {
    return {
      dotClass: "bg-jn-viz-4",
      label: t("模型路由转发中"),
    }
  }
  if (row.group === "blocked") {
    return {
      dotClass: "bg-jn-text-3",
      label: t("暂不可接入"),
    }
  }
  return {
    dotClass: "bg-jn-text-3",
    label: t("未直连"),
  }
}

/**
 * M5 方案 A 工具切换坞（内凹滑轨 + 弹性展开白胶囊）：
 * - 外轨为浅灰内凹滑轨（`bg-jn-well`），视觉退让；
 * - 选中工具平滑弹性伸展为纯白立体胶囊（`SPRING.island`），直接呈现名称、CLI/桌面端标签与状态点，零僵硬绿边框；
 * - 未选中工具收为纯净裸图标 + 无描边同色底镂空微角标，悬停轻浮并由顶部共享深色浮标沿 x 轴弹簧平滑跟随；
 * - 尾部筛选浮层支持按全部 / CLI / 桌面端筛选、切换未安装工具显隐与逐项勾选。
 */
export function DirectIconDock({
  rows,
  activeAgent,
  onSelect,
  onHoverAgent,
}: {
  rows: AgentRow[]
  activeAgent: string
  onSelect: (agent: string) => void
  onHoverAgent?: (agent: string) => void
}) {
  const { t } = useI18n()
  const reduced = useEffectiveReducedMotion()
  const [hiddenIds, setHiddenIds] = useState<string[]>(() => readHiddenDock())
  const [showUninstalled, setShowUninstalled] = useState<boolean>(() => readShowUninstalled())
  const [scope, setScope] = useState<DockScope>("all")
  const [hoveredAgent, setHoveredAgent] = useState<string | null>(null)
  const [manageOpen, setManageOpen] = useState(false)

  const manageRef = useRef<HTMLDivElement>(null)
  const trackRef = useRef<HTMLDivElement>(null)
  const itemRefs = useRef<Record<string, HTMLButtonElement | null>>({})

  const tipXRaw = useMotionValue(0)
  const tipX = useSpring(tipXRaw, SPRING.snappy)
  const [tipPositioned, setTipPositioned] = useState(false)

  const cliCount = useMemo(() => rows.filter((r) => agentSurfaceKind(r.agent) === "cli").length, [rows])
  const desktopCount = rows.length - cliCount

  const visibleRows = useMemo(() => {
    const isInstalledOrWired = (row: AgentRow) =>
      canDirectWireRow(row) || Boolean(row.wiring?.is_direct_wired || row.wiring?.is_relay_wired)
    const shown = rows.filter((row) => {
      if (row.agent === activeAgent) return true
      if (hiddenIds.includes(row.agent)) return false
      if (!showUninstalled && !isInstalledOrWired(row)) return false
      if (scope === "cli" && agentSurfaceKind(row.agent) !== "cli") return false
      if (scope === "desktop" && agentSurfaceKind(row.agent) !== "desktop") return false
      return true
    })
    return shown.length > 0 ? shown : rows
  }, [rows, hiddenIds, showUninstalled, scope, activeAgent])

  const hoveredRow = useMemo(() => {
    if (!hoveredAgent || hoveredAgent === activeAgent) return null
    return visibleRows.find((r) => r.agent === hoveredAgent) ?? null
  }, [hoveredAgent, activeAgent, visibleRows])

  const updateTooltipAnchor = useCallback(
    (agent: string) => {
      const btn = itemRefs.current[agent]
      const track = trackRef.current
      if (!btn || !track) return
      const btnRect = btn.getBoundingClientRect()
      const trackRect = track.getBoundingClientRect()
      const centerX = btnRect.left - trackRect.left + btnRect.width / 2
      if (!tipPositioned || reduced) {
        tipXRaw.jump(centerX)
        setTipPositioned(true)
      } else {
        tipXRaw.set(centerX)
      }
    },
    [tipPositioned, reduced, tipXRaw],
  )

  useEffect(() => {
    if (!hoveredRow) {
      setTipPositioned(false)
      return
    }
    updateTooltipAnchor(hoveredRow.agent)
  }, [hoveredRow, updateTooltipAnchor])

  useEffect(() => {
    if (!manageOpen) return
    const onDown = (event: MouseEvent) => {
      if (manageRef.current && !manageRef.current.contains(event.target as Node)) setManageOpen(false)
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setManageOpen(false)
    }
    window.addEventListener("mousedown", onDown)
    window.addEventListener("keydown", onKey)
    return () => {
      window.removeEventListener("mousedown", onDown)
      window.removeEventListener("keydown", onKey)
    }
  }, [manageOpen])

  const toggleVisible = (agent: string) => {
    setHiddenIds((prev) => {
      const next = prev.includes(agent) ? prev.filter((id) => id !== agent) : [...prev, agent]
      writeHiddenDock(next)
      return next
    })
  }

  const handleShowUninstalledChange = (next: boolean) => {
    setShowUninstalled(next)
    writeShowUninstalled(next)
  }

  const hoveredStatus = hoveredRow ? dockStatusInfo(hoveredRow, t) : null
  const hoveredKind = hoveredRow ? agentSurfaceKind(hoveredRow.agent) : "cli"

  return (
    <div ref={manageRef} className="relative z-20 flex flex-col items-center">
      {/* 共享深色反色浮标：仅悬停未选中图标时沿 x 轴弹簧跟随 */}
      <Presence>
        {hoveredRow && hoveredStatus && !manageOpen && (
          <m.div
            key="dock-hover-tooltip"
            role="tooltip"
            style={{ x: tipX }}
            initial={reduced ? { opacity: 0 } : { opacity: 0, y: 4, scale: 0.96 }}
            animate={reduced ? { opacity: 1 } : { opacity: 1, y: 0, scale: 1 }}
            exit={reduced ? { opacity: 0 } : { opacity: 0, y: 3, scale: 0.96 }}
            transition={{ duration: DURATION.pop, ease: EASE.standard }}
            className="pointer-events-none absolute -top-9 left-0 z-30 -translate-x-1/2"
          >
            <div className="flex items-center gap-1.5 whitespace-nowrap rounded-full bg-jn-inverse px-3 py-1 text-jn-on-inverse shadow-[0_6px_18px_rgba(11,31,21,0.18)]">
              <span className="text-[11.5px] font-semibold">{hoveredRow.name}</span>
              <span className="rounded-[4px] bg-jn-inverse-chip px-1.5 py-0.5 font-mono text-[9.5px] font-semibold text-jn-on-inverse">
                {hoveredKind === "cli" ? "CLI" : t("桌面端")}
              </span>
              <span className={cn("size-[5.5px] shrink-0 rounded-full", hoveredStatus.dotClass)} />
              <span className="text-[11px] text-jn-on-inverse/85">{hoveredStatus.label}</span>
            </div>
          </m.div>
        )}
      </Presence>

      {/* 内凹滑轨 */}
      <div
        ref={trackRef}
        role="tablist"
        aria-label={t("直连 Agent 工具切换")}
        className="inline-flex h-[50px] max-w-full items-center gap-[3px] rounded-[18px] border border-jn-line bg-jn-well p-[5px] shadow-[inset_0_1px_2px_rgba(11,31,21,0.05)]"
      >
        {visibleRows.map((row) => {
          const active = row.agent === activeAgent
          const kind = agentSurfaceKind(row.agent)
          const status = dockStatusInfo(row, t)
          const showDot = Boolean(row.wiring?.is_direct_wired || row.wiring?.is_relay_wired)
          return (
            <m.button
              key={row.agent}
              ref={(el) => { itemRefs.current[row.agent] = el }}
              layout={reduced ? false : "position"}
              type="button"
              role="tab"
              aria-selected={active}
              aria-label={`${row.name} (${kind === "cli" ? "CLI" : t("桌面端")})`}
              title={active ? row.name : undefined}
              onClick={() => {
                setHoveredAgent(null)
                onSelect(row.agent)
              }}
              onMouseEnter={() => {
                if (!active) {
                  setHoveredAgent(row.agent)
                  updateTooltipAnchor(row.agent)
                  onHoverAgent?.(row.agent)
                }
              }}
              onMouseLeave={() => setHoveredAgent((cur) => (cur === row.agent ? null : cur))}
              onFocus={() => {
                if (!active) {
                  setHoveredAgent(row.agent)
                  updateTooltipAnchor(row.agent)
                  onHoverAgent?.(row.agent)
                }
              }}
              onBlur={() => setHoveredAgent((cur) => (cur === row.agent ? null : cur))}
              whileHover={reduced || active ? undefined : { y: -1 }}
              whileTap={reduced ? undefined : { scale: 0.97 }}
              transition={reduced ? { duration: 0 } : SPRING.snappy}
              className={cn(
                "group relative flex h-10 shrink-0 items-center outline-none focus-visible:ring-2 focus-visible:ring-jn-focus",
                active
                  ? "w-[172px] justify-start gap-2 rounded-[13px] border border-transparent bg-jn-surface px-2.5 shadow-[0_2px_10px_rgba(11,31,21,0.09)] dark:border-jn-line dark:shadow-[0_2px_12px_rgba(0,0,0,0.45)]"
                  : "w-10 justify-center rounded-[12px] hover:bg-jn-surface hover:shadow-[0_2px_8px_rgba(11,31,21,0.07)]",
                row.group === "blocked" && !active && "opacity-60",
              )}
            >
              <AgentBadge agent={row.agent} name={row.name} size={30} bare />

              {active ? (
                <m.span
                  key={`${row.agent}-pill-meta`}
                  initial={reduced ? { opacity: 1 } : { opacity: 0 }}
                  animate={{ opacity: 1 }}
                  transition={{ duration: DURATION.feedback, ease: EASE.standard }}
                  className="flex min-w-0 flex-1 items-center gap-1.5"
                >
                  <span className="min-w-0 flex-1 truncate text-left text-[12.5px] font-bold text-jn-text">
                    {row.name}
                  </span>
                  <span className="shrink-0 rounded-[5px] bg-jn-well px-1.5 py-0.5 font-mono text-[9.5px] font-semibold text-jn-text-3">
                    {kind === "cli" ? "CLI" : t("桌面端")}
                  </span>
                  <span
                    aria-hidden
                    className={cn("size-[6px] shrink-0 rounded-full", status.dotClass)}
                  />
                </m.span>
              ) : (
                <>
                  <span
                    aria-hidden
                    className="absolute right-[2px] bottom-[2px] grid size-[13px] place-items-center rounded-full bg-jn-well transition-colors group-hover:bg-jn-surface"
                  >
                    <Icon
                      name={kind === "cli" ? "terminal" : "desktop"}
                      size="xs"
                      className="scale-[0.75] text-jn-text-3"
                    />
                  </span>
                  {showDot && (
                    <span
                      aria-hidden
                      className={cn(
                        "absolute top-[4px] right-[4px] size-[6px] rounded-full ring-[1.5px] ring-jn-well transition-colors group-hover:ring-jn-surface",
                        status.dotClass,
                      )}
                    />
                  )}
                </>
              )}
            </m.button>
          )
        })}

        <span aria-hidden className="mx-1 h-[18px] w-px bg-jn-line/80" />

        <button
          type="button"
          aria-expanded={manageOpen}
          aria-label={t("管理 Dock 显示的 Agent")}
          title={t("管理 Dock 显示的 Agent")}
          onClick={() => setManageOpen((prev) => !prev)}
          className={cn(
            "jn-interactive grid size-9 shrink-0 place-items-center rounded-[11px] text-jn-text-2 hover:bg-jn-surface hover:text-jn-text",
            manageOpen && "bg-jn-surface text-jn-primary-ink shadow-[0_2px_8px_rgba(11,31,21,0.08)]",
          )}
        >
          <Icon name="sliders" size="sm" />
        </button>
      </div>

      {/* 筛选与显隐浮层 */}
      <Presence>
        {manageOpen && (
          <m.div
            key="dock-manage-popover"
            role="dialog"
            aria-label={t("显示在 Dock 中的工具")}
            initial={reduced ? { opacity: 0 } : { opacity: 0, y: -6, scale: 0.97 }}
            animate={reduced ? { opacity: 1 } : { opacity: 1, y: 0, scale: 1 }}
            exit={reduced ? { opacity: 0 } : { opacity: 0, y: -4, scale: 0.97 }}
            transition={reduced ? { duration: DURATION.feedback } : SPRING.snappy}
            className="absolute top-[58px] right-0 z-30 flex w-[256px] flex-col gap-2 rounded-[16px] border border-jn-line bg-jn-surface p-3 shadow-[0_12px_32px_rgba(11,31,21,0.16)] dark:shadow-[0_14px_36px_rgba(0,0,0,0.55)]"
          >
            <div className="flex items-center justify-between px-0.5">
              <span className="text-[12px] font-bold text-jn-text">{t("Dock 显示工具")}</span>
              <span className="font-mono text-[10.5px] text-jn-text-3">
                {visibleRows.length}/{rows.length}
              </span>
            </div>

            {desktopCount > 0 && (
              <div className="grid grid-cols-3 gap-0.5 rounded-[10px] bg-jn-well p-[3px]">
                {([
                  { key: "all", label: t("全部 {count}", { count: rows.length }) },
                  { key: "cli", label: `CLI ${cliCount}` },
                  { key: "desktop", label: t("桌面端 {count}", { count: desktopCount }) },
                ] as const).map((item) => {
                  const selected = scope === item.key
                  return (
                    <button
                      key={item.key}
                      type="button"
                      onClick={() => setScope(item.key)}
                      className={cn(
                        "relative z-10 rounded-[7px] py-1 text-[11px] font-semibold transition-colors",
                        selected ? "text-jn-text" : "text-jn-text-3 hover:text-jn-text-2",
                      )}
                    >
                      {selected && (
                        <SlideIndicator
                          layoutId="direct-dock-scope"
                          radius={7}
                          className="-z-10 bg-jn-surface shadow-[0_1px_3px_rgba(11,31,21,0.08)]"
                        />
                      )}
                      {item.label}
                    </button>
                  )
                })}
              </div>
            )}

            <div className="flex items-center justify-between rounded-[10px] px-1.5 py-1">
              <span className="text-[11.5px] font-medium text-jn-text-2">{t("显示未安装工具")}</span>
              <Switch
                size="sm"
                checked={showUninstalled}
                onChange={handleShowUninstalledChange}
                aria-label={t("显示未安装工具")}
              />
            </div>

            <div className="h-px bg-jn-line" />

            <div className="flex max-h-[240px] flex-col gap-0.5 overflow-y-auto">
              {rows
                .filter((row) => showUninstalled || canDirectWireRow(row) || row.agent === activeAgent || Boolean(row.wiring?.is_direct_wired || row.wiring?.is_relay_wired))
                .map((row) => {
                  const visible = !hiddenIds.includes(row.agent)
                  const locked = row.agent === activeAgent
                  const installed = canDirectWireRow(row)
                  return (
                    <div
                      key={row.agent}
                      className={cn(
                        "flex items-center justify-between gap-2.5 rounded-[10px] px-2 py-1.5 hover:bg-jn-well",
                        locked && "opacity-75",
                        !installed && !locked && "opacity-65",
                      )}
                    >
                      <div className="flex min-w-0 items-center gap-2">
                        <AgentBadge agent={row.agent} name={row.name} size={24} bare />
                        <span className="truncate text-[12px] font-semibold text-jn-text">{row.name}</span>
                        {!installed && (
                          <span className="shrink-0 rounded-full bg-jn-well px-1.5 py-0.5 text-[9.5px] font-medium text-jn-text-3">
                            {t("未安装")}
                          </span>
                        )}
                      </div>
                      <Checkbox
                        aria-label={t("在 Dock 中显示 {name}", { name: row.name })}
                        checked={visible || locked}
                        disabled={locked}
                        onChange={() => toggleVisible(row.agent)}
                      />
                    </div>
                  )
                })}
            </div>
          </m.div>
        )}
      </Presence>
    </div>
  )
}
