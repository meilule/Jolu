import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react"
import { translateDynamic, useI18n } from "@/i18n"
import { m, SPRING, type useMotionValue } from "@/motion"
import { EVENTS } from "@/lib/events"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { ZcodeBucketQuota } from "@/components/providers/ZcodeBucketQuota"
import { Icon } from "@/icons"
import { Bot, type BotRing } from "./Bot"
import { AnimatedTokens } from "./TokenDelta"
import { SessionList } from "./SessionList"
import type { IslandData } from "./UsageIsland"
import {
  IslandConnectionDrawer,
  IslandConnectionTrigger,
  type IslandConnectionControl,
} from "./IslandConnectionDrawer"
import { AgentStack, GatewaySection, RelayRoute, wiredAgents } from "./CapsuleGateway"
import { IslandContour, type IslandBubbleSpec } from "./IslandContour"
import { useBotShots } from "@/hooks/useBotShots"
import type { GatewayActivity } from "@/hooks/useGatewayActivity"
import {
  botExpression,
  BOT_NAMES,
  isAlertExpr,
  islandAmbientGlow,
  type BotExpr,
  type BotProp,
  type BotShot,
} from "@/lib/botExpression"
import { carriedDeltaSegment, type CarriedDeltaSource } from "@/lib/carriedDelta"
import { computeCapsuleWidth, measureUnzoomedWidth } from "@/lib/capsuleMeasure"
import { quotaRowsFor } from "@/lib/authQuotaRows"
import { capsuleQuotaChips, CHIP_NAME_MAX_WIDTH, compactQuotaNumber, type CapsuleChipWindow } from "@/lib/capsuleQuotaChips"
import { islandBucketQuotaView } from "@/lib/islandQuotaBuckets"
import { quotaRings, quotaRowRank } from "@/lib/quotaRings"
import { edgeCornerRadii } from "@/lib/squircle"
import type { TheaterAction, TheaterCue } from "@/lib/islandTheater"
import {
  api,
  compactTokens,
  DEFAULT_ISLAND_LINKAGE,
  isTauri,
  listenEvent,
  type IslandHitRectDto,
  type IslandLinkageDto,
} from "@/lib/api"
import { sourceBreakdownView } from "@/lib/islandPresentation"
import { useLiveCount } from "@/lib/liveCounts"
import { islandIdFromSearch } from "@/lib/islandProfile"
import { reducedMotion } from "@/lib/motion"
import { windowChipLabel, windowRingColor, windowShortLabel } from "@/lib/providers/registry"
import { cn } from "@/lib/utils"
import type { PlatformId, QuotaWindow } from "@/types"
import "./capsule.css"

/**
 * 胶囊灵动岛 R2（docs/specs/2026-11-24-island-rendering-tech.md + jolu-new.pen R2-I-01～07）：
 * - C 硬件材质 + B 连续超椭圆轮廓 + Goo 液体分离气泡；
 * - 完整接入 R2-I-04 联动开关、R2-I-05 bot 道具与小剧场、R2-I-06 戳一戳 / 长按快捷动作 / 看向主窗口、R2-I-07 今日回顾入口。
 */
const CAP_H = 40
const EDGE_TAB_H = 36
const EXPANDED_W = 380

type CapsuleView = "card" | "capsule" | "edgeTab"

const windowLabel = (q: QuotaWindow) => translateDynamic(windowShortLabel(q.key) ?? q.windowName)
const resetText = (q: QuotaWindow) => q.resetCountdown?.replace(/^还剩\s*/, "").replace(/\s*left$/i, "") ?? null

function ringColor(q: QuotaWindow, platform: PlatformId, warnAt: number): string {
  const p = q.usedPercent
  if (p !== null && p >= 100) return "var(--pn-capsule-red)"
  if (p !== null && p >= warnAt) return "var(--pn-capsule-orange)"
  return windowRingColor(q.key, platform)
}

function LiveTokens({ countKey, tokens, text, source, unknown = false }: {
  countKey?: string
  tokens: number | null
  text: string | null
  source: CarriedDeltaSource | null
  unknown?: boolean
}) {
  const { t, intlLocale } = useI18n()
  const animated = useLiveCount(countKey)
  const value = animated ?? tokens
  const name = source === "session" ? t("本轮写入") : t("今日累计写入")
  const compact = value == null ? null : `+${compactQuotaNumber(value)}`
  const title = value == null
    ? unknown
      ? t("本轮正在写入，读数未知（该来源不返回本轮 Token，也没有今日累计可兜底）")
      : t("{name}暂无数据", { name })
    : source === "session"
      ? t("{name} {compact}（本轮累计 {total} Token；会话结束后停在这个读数，不再增长）", {
          name,
          compact: compact!,
          total: value.toLocaleString(intlLocale),
        })
      : t("{name} {compact}（今日已落库 {total} Token，含今天所有会话）", {
          name,
          compact: compact!,
          total: value.toLocaleString(intlLocale),
        })
  return (
    <span
      className="cap-live cap-num cap-mono"
      data-token-value={value ?? undefined}
      data-carried-source={source ?? undefined}
      data-carried-unknown={unknown ? "true" : undefined}
      aria-label={title}
      title={title}
    >
      {compact ?? text ?? (unknown ? "+—" : "—")}
    </span>
  )
}

function ConcurrentPeerStack({
  peers,
  onCycle,
}: {
  peers: NonNullable<IslandData["concurrentPeers"]>
  onCycle?: () => void
}) {
  const { t } = useI18n()
  if (peers.length === 0) return null
  const shown = peers.slice(0, 3)
  const summary = peers
    .map((p) => {
      const tok = p.runningTokens ?? p.todayTokens
      const tokStr = tok != null && tok > 0 ? ` +${compactQuotaNumber(tok)}` : ""
      return p.connectionName
        ? t("{platform}（{connection}）{tokens}", { platform: p.platformName, connection: p.connectionName, tokens: tokStr })
        : `${p.platformName}${tokStr}`
    })
    .join(t("、"))
  return (
    <button
      type="button"
      className="cap-peer-stack"
      aria-label={t("后台同时运行：{summary}，点击切换灵动岛焦点", { summary })}
      title={t("后台运行中：{summary} · 点击切换主视图", { summary })}
      onClick={(e) => {
        e.stopPropagation()
        onCycle?.()
      }}
      onDoubleClick={(e) => e.stopPropagation()}
    >
      {shown.map((peer) => (
        <span key={peer.platform} className="cap-av cap-peer-av">
          <PlatformLogo platform={peer.platform as PlatformId} size={11} />
          <i className="cap-av-dot" />
        </span>
      ))}
      {peers.length > 3 && <span className="cap-av more">+{peers.length - 3}</span>}
    </button>
  )
}

export function CapsuleIsland({
  data,
  open,
  mini = false,
  onOpenChange,
  connectionSwitcher,
  connectionMenuOpen = false,
  dragging = false,
  refreshing = false,
  dockEdge = null,
  visualDockEdge,
  gateway = null,
  linkage = DEFAULT_ISLAND_LINKAGE,
  lookAtPhysical = null,
  theaterCue = null,
  onTheaterAction,
  onBotFacePointerDown,
  suppressPokeClickRef,
  onBotActivity,
  canViewRecap = false,
  onOpenRecap,
  zoom = 1,
  reduced = false,
  onHoverChange,
  onHitRects,
  previewExpr = null,
  previewProp = "none",
  previewBubble = false,
  connectionControl,
  panelMode = "overview",
  onPanelModeChange,
  onConnectionMenuOpenChange,
  controlPanel,
  orbDetached = false,
  orbApproaching = false,
  onRecallOrb,
  pullingOrb = false,
  pullMotion,
}: {
  data: IslandData
  gateway?: GatewayActivity | null
  linkage?: Required<IslandLinkageDto>
  lookAtPhysical?: { x: number; y: number } | null
  theaterCue?: TheaterCue | null
  onTheaterAction?: (action: TheaterAction) => void
  onBotFacePointerDown?: (event: React.PointerEvent) => void
  suppressPokeClickRef?: { current: boolean }
  onBotActivity?: (state: { shot: BotShot | null; inactiveMs: number }) => void
  canViewRecap?: boolean
  onOpenRecap?: () => void
  orbDetached?: boolean
  /** 独立 Bot 圆球正被拖回本胶囊附近：提前预扩展胶囊并显出迎接槽位 */
  orbApproaching?: boolean
  onRecallOrb?: () => void
  pullingOrb?: boolean
  pullMotion?: {
    x: ReturnType<typeof useMotionValue<number>>
    y: ReturnType<typeof useMotionValue<number>>
    scale: ReturnType<typeof useMotionValue<number>>
    tetherRef: RefObject<SVGLineElement | null>
  }
  mini?: boolean
  open: boolean
  onOpenChange: (open: boolean) => void
  connectionSwitcher?: ReactNode
  connectionMenuOpen?: boolean
  connectionControl?: IslandConnectionControl
  panelMode?: "overview" | "controls"
  onPanelModeChange?: (mode: "overview" | "controls") => void
  onConnectionMenuOpenChange?: (open: boolean) => void
  controlPanel?: ReactNode
  dragging?: boolean
  refreshing?: boolean
  dockEdge?: "top" | "bottom" | "left" | "right" | null
  visualDockEdge?: "top" | "bottom" | "left" | "right" | null
  zoom?: number
  reduced?: boolean
  onHoverChange?: (over: boolean) => void
  onHitRects?: (rects: IslandHitRectDto[], immediate?: boolean) => void
  previewExpr?: BotExpr | null
  previewProp?: BotProp
  previewBubble?: boolean
}) {
  const { t, locale } = useI18n()
  const warnAt = linkage.quota_warn_percent ?? 80
  const unregisteredLocal = data.unregisteredLocal ?? null
  const localOnlyMode = data.localOnlyMode ?? null
  const suppressQuotas = Boolean(unregisteredLocal || localOnlyMode)
  const approvalAlert = data.approvalAlert ?? null
  const approvalUrgent = Boolean(
    approvalAlert && (approvalAlert.kind === "waiting_approval" || approvalAlert.kind === "waiting_input"),
  )
  const showQuotas = data.kind === "auth" && !data.unavailable && !suppressQuotas
  const follow = data.relayQuota ?? null
  const ringPlatform = follow?.platform ?? data.platform
  const ringWindows = useMemo(
    () => (suppressQuotas ? []
      : follow ? quotaRings(follow.platform, follow.windows)
      : data.kind === "auth" && !data.unavailable ? quotaRings(data.platform, data.quotas) : []),
    [suppressQuotas, follow, data.kind, data.unavailable, data.platform, data.quotas],
  )
  // 卡片行跟环走：环选中的两条窗口就是卡片的两行，短窗口在前（5h 在上、7d 在下）。
  // 没有环可画时（额度未知 / 占位）回落到原来的占位行逻辑。
  const quotaRows = useMemo(() => {
    if (ringWindows.length > 0) {
      const rows = ringWindows.map((ring) => ring.window)
      return rows.sort((a, b) => quotaRowRank(a) - quotaRowRank(b))
    }
    return quotaRowsFor(data.platform, data.quotas).slice(0, 2)
  }, [ringWindows, data.platform, data.quotas])
  const ringsFor = (aria: boolean): BotRing[] => ringWindows.map((ring) => {
    const q = ring.window
    const reset = resetText(q)
    const prefix = follow ? t("正在调用「{name}」· ", { name: follow.name }) : ""
    const usagePart = q.usedPercent === null ? t("未知") : t("已用 {percent}%", { percent: Math.round(q.usedPercent) })
    const resetPart = reset
      ? (reset === t("等待更新") ? t("，{time}", { time: reset }) : t("，{time} 后重置", { time: reset }))
      : ""
    return {
      p: q.usedPercent,
      geometry: ring.geometry,
      color: ringColor(q, ringPlatform, warnAt),
      warn: q.usedPercent !== null && q.usedPercent >= warnAt,
      aria: aria
        ? t("{prefix}{window}额度{usage}{reset}。按 Enter 固定显示", {
            prefix,
            window: windowLabel(q),
            usage: usagePart,
            reset: resetPart,
          })
        : undefined,
    }
  })
  const quotaUsed = useMemo(() => (showQuotas ? Object.fromEntries(quotaRows.map((q) => [q.key, q.usedPercent])) : {}), [showQuotas, quotaRows])

  const chipWindows = useMemo<CapsuleChipWindow[]>(() => {
    const windows = data.quotas ?? []
    if (windows.length === 0) return []
    const named = windows.some((w) => windowChipLabel(w.key) !== null)
    const source = named ? quotaRows : windows
    return source.map((w) => ({
      key: w.key,
      name: translateDynamic(windowChipLabel(w.key) ?? w.windowName),
      usedPercent: w.usedPercent,
      amountText: w.usedText,
      remainingText: w.remainingText ?? null,
      reset: resetText(w),
    }))
  }, [data.quotas, quotaRows, locale])
  const { chips: quotaChipList, more: quotaChipMore } = useMemo(() => capsuleQuotaChips(chipWindows), [chipWindows, locale])
  const bucketView = useMemo(
    () => islandBucketQuotaView({
      platform: data.platform,
      kind: data.kind,
      windows: data.quotas,
      queryFailed: data.queryFailed,
      unavailable: Boolean(data.unavailable),
    }),
    [data.platform, data.kind, data.quotas, data.queryFailed, data.unavailable],
  )

  const running = data.sessions?.filter((s) => s.state === "running").length ?? 0
  const working = !data.sessionStatusUnknown && running > 0
  const writing = data.working ?? working
  const showDelta = data.deltaPhase !== undefined && data.deltaPhase !== "idle"
  const { shot, inactiveMs } = useBotShots({
    deltaPhase: data.deltaPhase, open, quotaUsed, active: writing || showDelta,
    identity: `${data.platform}:${data.kind}:${data.connectionId ?? ""}`,
  })

  useEffect(() => {
    onBotActivity?.({ shot, inactiveMs })
  }, [shot, inactiveMs, onBotActivity])

  const relayOn = Boolean(gateway?.relay)
  const relayRaw = relayOn ? gateway!.activity.shown : null
  const relay = linkage.show_route_flow ? relayRaw : null
  const agents = useMemo(() => (relayOn && linkage.multi_tool_stack ? wiredAgents(gateway!.status, gateway!.activity) : []), [relayOn, linkage.multi_tool_stack, gateway])
  const drifted = agents.filter((w) => w.drift).length
  const segment = carriedDeltaSegment({
    value: data.carriedDelta ?? data.deltaTokens ?? null,
    source: data.carriedDelta != null ? data.carriedSource ?? null : null,
    text: data.deltaText ?? null,
    writing,
    unavailable: Boolean(data.unavailable),
    relay: Boolean(relay),
  })

  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    if (!relayOn) return
    setNow(Date.now())
    const timer = window.setInterval(() => setNow(Date.now()), 30_000)
    const dot = relayRaw?.phase === "ok" ? window.setTimeout(() => setNow(Date.now()), 10_100) : 0
    return () => { window.clearInterval(timer); window.clearTimeout(dot) }
  }, [relayOn, relayRaw?.requestId, relayRaw?.phase])

  const [hover, setHover] = useState(false)
  const [focusRing, setFocusRing] = useState<number | null>(null)
  const [pinRing, setPinRing] = useState<number | null>(null)
  const derived = botExpression({
    connected: suppressQuotas ? true : (data.connected ?? data.status?.tone === "success"),
    queryFailed: showQuotas && Boolean(data.queryFailed),
    quotaUsed: quotaRows.map((q) => q.usedPercent),
    dragging, waiting: Boolean(data.automationWaiting || approvalUrgent), refreshing, working: writing && !approvalUrgent, shot, inactiveMs: relayRaw ? 0 : inactiveMs,
    docked: Boolean(dockEdge) && !open, hover,
    relay: relayRaw && linkage.route_feedback ? (relayRaw.phase === "failed" ? "rejected" : relayRaw.phase) : null,
    warnThreshold: warnAt,
  })

  // 道具小剧场只在非告警态时联动表情，告警始终优先
  const theaterExpr = theaterCue && !theaterCue.quiet && !isAlertExpr(derived.expr) ? theaterCue.expr : null
  const expr = previewExpr ?? theaterExpr ?? derived.expr
  const activeProp: BotProp = previewProp !== "none" ? previewProp : (theaterCue?.prop ?? "none")
  const reason = previewExpr ? t("表情库预览：{name}", { name: t(BOT_NAMES[previewExpr]) }) : theaterCue ? theaterCue.title : derived.reason
  const isReduced = reduced || reducedMotion()
  const glow = islandAmbientGlow(expr, data.writingLevel)
  const ticker = writing && showDelta && data.deltaCountKey ? { countKey: data.deltaCountKey, label: t("本段 Token"), sub: t("{count} 个会话写入中", { count: running }) } : null

  const focused = pinRing ?? focusRing
  const focusWindow = focused !== null ? ringWindows[focused]?.window : undefined
  const focusReset = focusWindow ? resetText(focusWindow) : null
  const display: [string, string, string?] | null = focusWindow && focusWindow.usedPercent !== null
    ? [
        `${Math.round(focusWindow.usedPercent)}%`,
        windowLabel(focusWindow),
        focusReset ? (focusReset === t("等待更新") ? focusReset : t("{time} 后重置", { time: focusReset })) : undefined,
      ]
    : null

  const activeVisualEdge = visualDockEdge !== undefined ? visualDockEdge : dockEdge
  const view: CapsuleView = open ? "card" : mini ? "edgeTab" : "capsule"
  const mainRef = useRef<HTMLSpanElement>(null)
  const exRef = useRef<HTMLDivElement>(null)
  const [mainW, setMainW] = useState(0)
  const [exH, setExH] = useState(0)

  useLayoutEffect(() => {
    const main = mainRef.current, ex = exRef.current
    if (!main || !ex) return
    const measure = () => {
      setMainW(
        measureUnzoomedWidth({
          offsetWidth: main.offsetWidth,
          scrollWidth: main.scrollWidth,
          rectWidth: main.getBoundingClientRect().width,
          zoom,
        }),
      )
      setExH(Math.ceil(ex.offsetHeight))
    }
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(main)
    observer.observe(ex)
    return () => observer.disconnect()
  }, [zoom])

  const stageMaxH = Math.max(CAP_H, ((isTauri ? window.innerHeight : 660) - 72) / (zoom || 1))
  const fullCardH = exH + 2
  const cardH = Math.max(CAP_H, Math.min(fullCardH, stageMaxH))
  const scroll = view === "card" && fullCardH > stageMaxH

  // Bot 脱离且未靠近时收起左侧空槽让胶囊动态缩窄；拖回靠近时预扩展至原宽度迎接归巢
  const showBotSlot = !orbDetached || orbApproaching
  const capsuleW = computeCapsuleWidth(mainW, showBotSlot)
  const edgeTabW = writing ? 52 : 40
  const shellW = view === "card" ? EXPANDED_W : view === "edgeTab" ? edgeTabW : capsuleW
  const shellH = view === "card" ? cardH : view === "edgeTab" ? EDGE_TAB_H : CAP_H
  const baseRadius = view === "card" ? 28 : view === "edgeTab" ? 18 : 20
  const targetRadii = edgeCornerRadii(baseRadius, activeVisualEdge)

  const collapse = useCallback(() => { setPinRing(null); setFocusRing(null); onOpenChange(false) }, [onOpenChange])
  useEffect(() => { if (!open) { setPinRing(null); setFocusRing(null) } }, [open])
  const leaveTimer = useRef(0)
  const onRingHover = (index: number | null) => {
    window.clearTimeout(leaveTimer.current)
    if (index !== null) setFocusRing(index)
    else leaveTimer.current = window.setTimeout(() => setFocusRing(null), 300)
  }
  useEffect(() => () => window.clearTimeout(leaveTimer.current), [])
  const togglePin = (index: number) => setPinRing((current) => (current === index ? null : index))

  useEffect(() => {
    if (!open) return
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return
      if (connectionMenuOpen) {
        onConnectionMenuOpenChange?.(false)
        return
      }
      if (panelMode === "controls") {
        onPanelModeChange?.("overview")
        return
      }
      if (pinRing !== null) setPinRing(null)
      else collapse()
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [open, pinRing, collapse, connectionMenuOpen, onConnectionMenuOpenChange, panelMode, onPanelModeChange])

  useEffect(() => {
    if (!open || connectionMenuOpen) return
    const onDown = (event: PointerEvent) => {
      const target = event.target as HTMLElement | null
      if (!target) return
      if (target.closest("[data-capsule-island]")) return
      if (target.closest("[role=menu], [role=listbox], [role=dialog], [data-radix-popper-content-wrapper], [data-quick-wheel], [data-island-recap], .panel")) return
      collapse()
    }
    document.addEventListener("pointerdown", onDown, true)
    return () => document.removeEventListener("pointerdown", onDown, true)
  }, [open, connectionMenuOpen, collapse])

  const dragRef = useRef(dragging)
  dragRef.current = dragging

  useEffect(() => {
    if (!open || connectionMenuOpen) return
    let menuAt = 0
    let disposed = false
    let off: (() => void) | null = null
    const onMenu = () => { menuAt = Date.now() }
    const onBlur = () => { if (!dragRef.current && Date.now() - menuAt > 800) collapse() }
    window.addEventListener("island-menu-open", onMenu)
    window.addEventListener("blur", onBlur)
    const self = islandIdFromSearch(window.location.search)
    void listenEvent(EVENTS.ISLAND_BLUR, (id) => { if ((id ?? null) === self) onBlur() }).then((un) => { if (disposed) un(); else off = un }).catch(() => {})
    return () => {
      disposed = true
      off?.()
      window.removeEventListener("island-menu-open", onMenu)
      window.removeEventListener("blur", onBlur)
    }
  }, [open, connectionMenuOpen, collapse])

  // 液体分离卫星气泡（4B 等待确认提醒 > 同平台多会话并发圆圈 > 自动化等额度 > 接线漂移）
  // 跨平台并发工具（1A）收进主胶囊尾部图标栈（R2-I-01 ③），绝不挤占多会话并发旋转圆圈。
  const concurrentPeers = data.concurrentPeers ?? []
  const bubbleSpec = useMemo<IslandBubbleSpec | null>(() => {
    if (view !== "capsule") return { visible: false, width: 40, side: dockEdge === "right" ? "left" : "right", children: null }
    const side: "left" | "right" = dockEdge === "right" ? "left" : "right"
    if (approvalUrgent && approvalAlert && approvalAlert.platform !== data.platform) {
      return {
        visible: true,
        width: 96,
        side,
        children: (
          <button
            type="button"
            className="flex items-center gap-1.5 border-0 bg-transparent p-0 text-inherit cursor-pointer"
            role="status"
            aria-label={t("{platform} {summary}，点击查看", { platform: approvalAlert.platformName, summary: approvalAlert.summary })}
            onClick={(e) => {
              e.stopPropagation()
              if (isTauri) {
                if (approvalAlert.sessionId) {
                  void api.openMainSession(approvalAlert.platform, approvalAlert.sessionId).catch(() => {})
                } else {
                  void api.openMainSection("sessions").catch(() => {})
                }
              }
            }}
          >
            <span className="cap-wdot" />
            <span className="cap-o">{t("等确认")}</span>
          </button>
        ),
      }
    }
    if (writing && running >= 2) {
      return {
        visible: true,
        width: 40,
        side,
        children: (
          <span role="status" aria-label={t("{count} 个会话运行中", { count: running })}>
            <span className="cap-spinner" />
            <b className="cap-num">{running}</b>
          </span>
        ),
      }
    }
    if (data.automationWaiting && linkage.automation_bubble) {
      return {
        visible: true,
        width: 82,
        side,
        children: (
          <button
            type="button"
            className="flex items-center gap-1.5 border-0 bg-transparent p-0 text-inherit cursor-pointer"
            role="status"
            aria-label={t("自动化任务等待额度恢复，点击查看")}
            onClick={(e) => {
              e.stopPropagation()
              if (isTauri) void api.openMainSection("automation").catch(() => {})
            }}
          >
            <span className="cap-wdot" />
            <span>{t("等额度")}</span>
          </button>
        ),
      }
    }
    if (drifted > 0) {
      return {
        visible: true,
        width: 118,
        side,
        children: (
          <span className="flex items-center gap-1.5" role="status">
            <span className="cap-wdot" />
            <span>{t("{count} 个接线需处理", { count: drifted })}</span>
          </span>
        ),
      }
    }
    if (previewBubble) {
      return {
        visible: true,
        width: 40,
        side,
        children: (
          <span role="status" aria-label={t("2 个会话运行中（预览）")}>
            <span className="cap-spinner" />
            <b className="cap-num">2</b>
          </span>
        ),
      }
    }
    return { visible: false, width: 40, side, children: null }
  }, [view, dockEdge, approvalUrgent, approvalAlert, data.platform, data.automationWaiting, linkage.automation_bubble, writing, running, drifted, previewBubble, t])

  const activeLogo = data.logoId
  const attributed = data.activeConnection ?? null
  const plat = (
    <span
      className={cn("cap-plat", attributed?.confidence === "mapped" && "cap-dim")}
      data-cap-attribution={attributed?.confidence ?? "platform"}
      title={
        attributed
          ? attributed.confidence === "active_config"
            ? t("{platform} · {name}（入库时刻本机配置匹配）", { platform: data.platformName, name: attributed.name })
            : `${data.platformName} · ${attributed.name}`
          : undefined
      }
    >
      <PlatformLogo platform={activeLogo} size={13} />
      {attributed ? attributed.name : data.platformName}
      {attributed?.confidence === "active_config" && (
        <span className="cap-chip-local" title={t("按采集入库时刻本机生效凭证匹配，非网关中转确证")}>{t("本机")}</span>
      )}
    </span>
  )
  const quotaChips = quotaChipList.length > 0
    ? (
      <>
        {quotaChipList.map((chip) => (
          <span key={chip.key} className="cap-q" title={chip.title}>
            <i style={{ maxWidth: CHIP_NAME_MAX_WIDTH, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{chip.name}</i>
            <b className={cn("cap-num", chip.tone === "warn" && "cap-o", chip.tone === "danger" && "cap-r")}>{chip.value}</b>
          </span>
        ))}
        {quotaChipMore > 0 && (
          <span className="cap-t3" title={t("另有 {count} 个额度窗口，展开卡片查看", { count: quotaChipMore })}>+{quotaChipMore}</span>
        )}
      </>
    )
    : null

  const dynamicCue = data.dynamicCue ?? null
  const showTheaterPill = Boolean(theaterCue && !theaterCue.quiet && !open && !previewExpr && !approvalUrgent && !dynamicCue)
  const collapsedMain = approvalUrgent && approvalAlert && approvalAlert.platform === data.platform ? (
    <button
      type="button"
      data-hook-alert={approvalAlert.kind}
      className="cap-hook-pill"
      onClick={(e) => {
        e.stopPropagation()
        if (!isTauri) return
        if (approvalAlert.sessionId) {
          void api.openMainSession(approvalAlert.platform, approvalAlert.sessionId).catch(() => {})
        } else {
          void api.openMainSection("sessions").catch(() => {})
        }
      }}
    >
      <PlatformLogo platform={approvalAlert.platform as PlatformId} size={13} />
      <span className="cap-wdot" />
      <span className="cap-o">{approvalAlert.summary}</span>
    </button>
  ) : dynamicCue && !open ? (
    <span className="cap-switch-cue" data-switch-cue={dynamicCue.kind}>
      <PlatformLogo platform={activeLogo} size={13} />
      <span className={cn(dynamicCue.kind === "unregistered" ? "cap-o" : "cap-c")}>{dynamicCue.label}</span>
    </span>
  ) : unregisteredLocal ? (
    <>
      <span className="cap-plat">
        <PlatformLogo platform={activeLogo} size={13} />
        {unregisteredLocal.sourceAgent ?? data.platformName}
      </span>
      <span className="cap-chip-unreg" title={t("当前生效凭证尚未收录到 Jolu，双击展开可一键收录或选择暂不收录")}>
        {t("未收录 {masked}", { masked: unregisteredLocal.masked })}
      </span>
    </>
  ) : showTheaterPill && theaterCue ? (
    <button
      type="button"
      data-theater-cue={theaterCue.prop}
      className="cap-theater-pill"
      onClick={(e) => {
        e.stopPropagation()
        onTheaterAction?.(theaterCue.action)
      }}
    >
      <span>{theaterCue.title}</span>
    </button>
  ) : relay ? (
    <RelayRoute relay={relay} />
  ) : data.unavailable ? (
    <>
      <span className="cap-plat cap-dim"><PlatformLogo platform={activeLogo} size={13} />{data.platformName}</span>
      <span className="cap-wdot" /><span className="cap-t2">{t("{title} · 双击查看", { title: data.unavailable.title })}</span>
    </>
  ) : localOnlyMode ? (
    plat
  ) : data.queryFailed && showQuotas ? (
    <>{plat}<span className="cap-r text-xs font-semibold">{t("查询失败 · 双击查看")}</span></>
  ) : showQuotas ? (
    <>{plat}{quotaChipList.length > 0 ? quotaChips : null}</>
  ) : data.localMetrics ? (
    <>{plat}<span className="cap-q"><i>{t("本机今日")}</i><b className="cap-num">{data.localMetrics.token ?? "—"}</b></span></>
  ) : (
    <>
      {plat}
      <span className="cap-chip cap-b">API</span>
      <b className="cap-num cap-mono">{data.apiToday?.token ?? "—"}</b>
      <span className="cap-t3">Token</span>
      {data.apiToday?.cost && <><span className="cap-hair" /><b className={cn("cap-num", data.apiToday.costEstimated && "cap-o")}>{data.apiToday.cost}</b></>}
    </>
  )

  const statusColor = data.unavailable ? "var(--pn-capsule-orange)" : showQuotas && data.queryFailed ? "var(--pn-capsule-red)"
    : refreshing ? "var(--pn-capsule-cyan)" : data.status?.tone === "danger" ? "var(--pn-capsule-red)"
    : data.status?.tone === "warn" ? "var(--pn-capsule-orange)" : "var(--pn-capsule-green)"
  const statusText = data.unavailable ? data.unavailable.title : showQuotas && data.queryFailed ? t("额度查询失败 · 请刷新重试")
    : refreshing ? t("正在刷新…") : data.status?.label ?? "—"

  const sessionTotal = data.sessions?.length ?? 0
  const liftTodayIntoHero = showQuotas && ringWindows.length <= 1 && (Boolean(data.todayTokenText) || sessionTotal > 0)

  const legend = unregisteredLocal ? (
    <div className="flex flex-col gap-2">
      <p className="cap-note">
        {t("检测到 {agent} 当前生效凭证", { agent: unregisteredLocal.sourceAgent ?? t("本机") })}{" "}
        <code className="cap-mono text-[var(--pn-capsule-orange)]">{unregisteredLocal.masked}</code>{" "}
        {t("尚未收录，已隐藏旧账号额度以防误导。")}
      </p>
      {data.enrollNotice?.tone === "err" && (
        <p className="cap-note text-[var(--pn-capsule-red)]">{data.enrollNotice.text}</p>
      )}
      {isTauri && (
        <div className="flex flex-wrap items-center gap-1.5">
          {data.onEnrollLocal && (
            <button
              type="button"
              disabled={Boolean(data.enrollingLocal)}
              className="cap-pill font-medium text-[var(--pn-capsule-cyan)] disabled:opacity-50"
              onClick={() => data.onEnrollLocal?.()}
            >
              {data.enrollingLocal ? t("正在收录…") : t("一键收录到账号管理")}
            </button>
          )}
          {data.onDismissUnregistered && (
            <button
              type="button"
              className="cap-pill text-[var(--pn-capsule-t3)] hover:text-[var(--pn-capsule-t1)]"
              title={t("忽略当前未收录凭证并隐藏此提示（本机切换新凭证时会自动恢复提醒）")}
              onClick={() => data.onDismissUnregistered?.()}
            >
              {t("暂不收录")}
            </button>
          )}
          <button
            type="button"
            className="cap-pill"
            onClick={() => void api.openMainSection("connections").catch(() => {})}
          >
            {t("供应商页 →")}
          </button>
        </div>
      )}
    </div>
  ) : localOnlyMode ? (
    <div className="flex flex-col gap-1.5">
      <p className="cap-note">
        {localOnlyMode === "external_proxy"
          ? t("检测到当前由外部本机代理托管，已隐藏旧账号额度，仅展示本机实时统计。")
          : t("已忽略当前未收录凭证，仅展示本机实时统计（本机切换新凭证后会自动恢复提醒）。")}
      </p>
      <div className="flex flex-wrap items-center gap-1.5">
        {localOnlyMode === "ignored_unregistered" && data.onRestoreIgnoredUnregistered && (
          <button
            type="button"
            className="cap-pill text-[var(--pn-capsule-cyan)]"
            onClick={() => data.onRestoreIgnoredUnregistered?.()}
          >
            {t("恢复收录提醒")}
          </button>
        )}
        {isTauri && (
          <button
            type="button"
            className="cap-pill"
            onClick={() => void api.openMainSection("connections").catch(() => {})}
          >
            {t("供应商页 →")}
          </button>
        )}
      </div>
    </div>
  ) : data.unavailable ? (
    <p className="cap-note">{data.unavailable.hint}</p>
  ) : showQuotas ? (
    <>
      {ringWindows.map((ring, index) => {
        const q = ring.window
        const on = focused === index
        const reset = resetText(q)
        const color = ringColor(q, data.platform, warnAt)
        const pct = q.usedPercent === null ? null : Math.max(0, Math.min(100, Math.round(q.usedPercent)))
        return (
          <button
            key={q.key}
            type="button"
            className={cn("cap-bento-card", on && "on", pinRing === index && "pin")}
            aria-pressed={pinRing === index}
            data-cap-ring={q.key}
            onPointerEnter={() => onRingHover(index)}
            onPointerLeave={() => onRingHover(null)}
            onFocus={() => onRingHover(index)}
            onBlur={() => onRingHover(null)}
            onClick={() => togglePin(index)}
            onDoubleClick={(event) => event.stopPropagation()}
          >
            <span className="flex items-center justify-between gap-2">
              <span className="flex min-w-0 items-center gap-1.5">
                <span className="size-2 shrink-0 rounded-full" style={{ background: color }} />
                <span className="truncate text-[11px] font-semibold text-[var(--pn-capsule-text-2)]">
                  {windowLabel(q)}
                  {pinRing === index ? t(" · 已固定") : ""}
                </span>
              </span>
              <span className="cap-num cap-mono shrink-0 text-sm font-bold" style={{ color }}>
                {pct === null ? "—" : `${pct}%`}
              </span>
            </span>
            <span className="cap-bento-bar-track">
              {pct !== null && (
                <span
                  className="cap-bento-bar-fill block"
                  style={{ width: `${Math.max(pct, pct > 0 ? 4 : 0)}%`, background: color }}
                />
              )}
            </span>
            <span className="text-[10px] text-[var(--pn-capsule-text-3)]">
              {reset ? (reset === t("等待更新") ? reset : t("{time} 后重置", { time: reset })) : t("未提供重置时间")}
            </span>
          </button>
        )
      })}
      {liftTodayIntoHero && (
        <div className="cap-bento-today">
          <div className="flex min-w-0 flex-col gap-0.5">
            <span className="text-[10px] text-[var(--pn-capsule-text-3)]">{t("本地今日 Token")}</span>
            <span className="cap-num cap-mono text-sm font-bold text-[var(--pn-capsule-text)]" title={data.todayTokenNote ?? undefined}>
              {data.todayTokenText ?? "—"}
            </span>
          </div>
          <div className="flex shrink-0 flex-col items-end gap-0.5">
            <span className="text-[10px] text-[var(--pn-capsule-text-3)]">{t("活跃会话")}</span>
            <span className="cap-num cap-mono text-xs font-semibold text-[var(--pn-capsule-text-2)]">
              {sessionTotal > 0 ? t("{count} 条", { count: sessionTotal }) : t("空闲")}
            </span>
          </div>
        </div>
      )}
    </>
  ) : bucketView ? (
    <ZcodeBucketQuota view={bucketView} plan={null} size="island" columns={1} />
  ) : data.localMetrics ? (
    <>
      <div className="cap-bento-card">
        <span className="text-[10.5px] text-[var(--pn-capsule-text-3)]">{t("本机今日 Token")}</span>
        <b className="cap-num cap-mono text-base font-bold">{data.localMetrics.token ?? "—"}</b>
      </div>
      <div className="cap-bento-card">
        <span className="text-[10.5px] text-[var(--pn-capsule-text-3)]">{t("今日上报积分")}</span>
        <b className="cap-num cap-mono text-base font-bold">{data.localMetrics.credits ?? "—"}</b>
      </div>
    </>
  ) : (
    <>
      <div className="cap-bento-card">
        <span className="text-[10.5px] text-[var(--pn-capsule-text-3)]">{data.apiToday?.tokenLabel ?? t("今日 Token")}</span>
        <b className="cap-num cap-mono text-base font-bold">{data.apiToday?.token ?? "—"}</b>
      </div>
      <div className="cap-bento-card">
        <span className="text-[10.5px] text-[var(--pn-capsule-text-3)]">
          {data.apiToday?.costEstimated ? t("本机费用（估算）") : t("今日费用")}
        </span>
        <b className={cn("cap-num cap-mono text-base font-bold", data.apiToday?.costEstimated && "cap-o")}>
          {data.apiToday?.cost ?? "—"}
        </b>
      </div>
    </>
  )

  const notes = [
    !unregisteredLocal && data.enrollNotice && data.enrollNotice.text,
    showQuotas && data.quotaMessage,
    data.localMetrics?.message,
    !showQuotas && !data.localMetrics && data.apiMessage,
    !showQuotas && !data.localMetrics && data.connectionLabel && t("连接：{name}", { name: data.connectionLabel }),
    data.balanceText && (data.balanceTimeText
      ? t("网关余额 {balance}（{time}）", { balance: data.balanceText, time: data.balanceTimeText })
      : t("网关余额 {balance}", { balance: data.balanceText })),
    data.todayTokenNote,
  ].filter(Boolean) as string[]
  const footnoteItems = [...notes, data.sourceText].filter(Boolean) as string[]
  const footnoteCompact = footnoteItems.join(" · ")
  const footnoteFull = footnoteItems.join("\n")

  const breakdown = sourceBreakdownView(data.sourceBreakdown ?? null, compactTokens)
  const sectionTitle = sessionTotal > 0 ? (data.sessionSectionTitle ?? t("运行中的会话 · {count}", { count: sessionTotal })) : t("本轮 Token")
  const pokeable = !dragging && linkage.poke_reaction

  return (
    <IslandContour
      width={shellW}
      height={shellH}
      radii={targetRadii}
      dockEdge={activeVisualEdge}
      open={open}
      edgeTab={view === "edgeTab"}
      dragging={dragging}
      scroll={scroll}
      overflowVisible={pullingOrb}
      zoom={zoom}
      glow={glow}
      reduced={isReduced}
      ariaLabel={t("{platform} 灵动岛", { platform: data.platformName })}
      title={reason}
      expr={expr}
      bubble={bubbleSpec}
      onHitRects={onHitRects}
      onDoubleClick={(event) => {
        if (!open) { onOpenChange(true); return }
        if ((event.target as HTMLElement).closest("button, [role=button], [role=combobox], input, a")) return
        collapse()
      }}
      onPointerEnter={() => { setHover(true); onHoverChange?.(true) }}
      onPointerLeave={() => { setHover(false); onHoverChange?.(false) }}
    >
      <div
        className="cap-layer cap-cl cap-toggle"
        data-orb-compact={view === "capsule" && !showBotSlot ? "true" : undefined}
        role="button"
        tabIndex={open ? -1 : 0}
        aria-expanded={false}
        aria-label={t("{platform}{conn}，{expr}。{hint}", {
          platform: data.platformName,
          conn: attributed ? t("（{name}）", { name: attributed.name }) : "",
          expr: t(BOT_NAMES[expr]),
          hint: view === "edgeTab" ? t("悬停 400ms 探出，双击打开卡片") : t("按 Enter 展开"),
        })}
        inert={open}
        onKeyDown={(event) => { if (event.key === "Enter" || event.key === " ") { event.preventDefault(); onOpenChange(true) } }}
      >
        {orbDetached ? (
          (orbApproaching || view === "edgeTab") ? (
            <m.button
              key="orb-recall-socket"
              type="button"
              data-orb-socket="true"
              initial={isReduced ? false : { scale: 0.55, opacity: 0 }}
              animate={{ scale: 1, opacity: 1 }}
              transition={SPRING.island}
              title={orbApproaching ? t("松手即可让小 Bot 回归原位") : t("独立小 Bot 外出中 · 点击一键召回回巢")}
              aria-label={t("召回独立 Bot 圆球")}
              onPointerDown={(e) => e.stopPropagation()}
              onDoubleClick={(e) => e.stopPropagation()}
              onClick={(e) => {
                e.stopPropagation()
                onRecallOrb?.()
              }}
              className="relative grid shrink-0 cursor-pointer place-items-center rounded-full border border-dashed border-[var(--pn-capsule-green)]/85 bg-[var(--pn-capsule-green)]/[0.10] text-[10px] font-semibold text-[var(--pn-capsule-green)] shadow-[0_0_12px_rgba(61,214,140,0.28)] transition-transform hover:scale-105 active:scale-95"
              style={{ width: view === "edgeTab" ? 28 : 32, height: view === "edgeTab" ? 28 : 32 }}
            >
              <span className="size-2 rounded-full bg-[var(--pn-capsule-green)] animate-pulse" />
            </m.button>
          ) : null
        ) : (
          <m.span
            key="capsule-bot-home"
            initial={isReduced ? false : { scale: 0.65, opacity: 0.4 }}
            animate={{ scale: 1, opacity: 1 }}
            transition={SPRING.orbRecall}
            className="relative inline-flex shrink-0"
            style={
              pullMotion
                ? {
                    x: pullMotion.x,
                    y: pullMotion.y,
                    scale: pullMotion.scale,
                    zIndex: pullingOrb ? 4 : undefined,
                    willChange: pullingOrb ? "transform" : undefined,
                  }
                : undefined
            }
          >
            {pullingOrb && pullMotion && (
              <svg
                aria-hidden
                width={64}
                height={64}
                viewBox="-32 -32 64 64"
                className="pointer-events-none absolute left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 overflow-visible"
              >
                <line
                  ref={pullMotion.tetherRef}
                  x1={0}
                  y1={0}
                  x2={0}
                  y2={0}
                  stroke="var(--pn-capsule-green)"
                  strokeOpacity={0.45}
                  strokeWidth={6}
                  strokeLinecap="round"
                />
              </svg>
            )}
            <Bot
              certainty={data.writingLevel}
              size={view === "edgeTab" ? 28 : 32}
              ringWidth={2}
              ringGap={view === "edgeTab" ? 1.2 : 1.5}
              inset={view === "edgeTab" ? 2 : 3}
              rings={ringsFor(false)}
              expr={pullingOrb ? "surprise" : expr}
              prop={view === "edgeTab" ? "none" : activeProp}
              shot={shot}
              reduced={isReduced}
              pokeable={pokeable}
              lookAtPhysical={lookAtPhysical}
              onFacePointerDown={onBotFacePointerDown}
              suppressPokeClickRef={suppressPokeClickRef}
              dockEdge={dockEdge}
              ticker={open || view === "edgeTab" || relay || showTheaterPill || pullingOrb ? null : ticker}
            />
          </m.span>
        )}
        {view === "edgeTab" && writing && <span className="cap-pulse" />}
        <span ref={mainRef} className="cap-main">
          {collapsedMain}
          {!showTheaterPill && segment.visible && (
            <>
              <span className="cap-hair" />
              <LiveTokens
                countKey={writing ? data.carriedCountKey : undefined}
                tokens={segment.value}
                text={data.deltaText ?? null}
                source={segment.source}
                unknown={segment.unknown}
              />
            </>
          )}
          {!showTheaterPill && concurrentPeers.length > 0 ? (
            <>
              <span className="cap-hair" />
              <ConcurrentPeerStack peers={concurrentPeers} onCycle={data.onCycleConcurrent} />
            </>
          ) : (
            !showTheaterPill && relayOn && agents.length > 0 && <>{!relay && <span className="cap-hair" />}<AgentStack agents={agents} activity={gateway!.activity} now={now} /></>
          )}
        </span>
        {relay?.phase === "in" && <span className="cap-flow" />}
      </div>

      <div ref={exRef} className="cap-layer cap-ex" inert={!open}>
        {panelMode === "controls" && controlPanel ? (
          <div className="cap-sec">{controlPanel}</div>
        ) : (
          <>
            <div className="cap-sec cap-hd">
              <div className="cap-id">
                <div className="cap-nm">
                  <PlatformLogo platform={activeLogo} size={15} />
                  {data.platformName}
                  <span className={cn("cap-chip", data.localMetrics ? "" : data.kind === "auth" ? "cap-g" : "cap-b")}>
                    {data.localMetrics ? t("本机") : data.kind === "auth" ? "Auth" : "API"}
                  </span>
                </div>
                <div className="cap-st"><i style={{ background: statusColor }} /><span className="truncate">{statusText}</span></div>
              </div>
              {open && (
                <div className="cap-hd-actions">
                  {connectionControl ? (
                    <IslandConnectionTrigger
                      open={Boolean(connectionMenuOpen)}
                      followActive={connectionControl.followActive}
                      canFollowActive={Boolean(connectionControl.onSelectFollowActive)}
                      loading={connectionControl.loading}
                      onToggle={() => onConnectionMenuOpenChange?.(!connectionMenuOpen)}
                    />
                  ) : (
                    connectionSwitcher
                  )}
                  {controlPanel && (
                    <button
                      type="button"
                      aria-label={t("窗口控制")}
                      title={t("窗口控制（也可右键胶囊直达）")}
                      onPointerDown={(e) => e.stopPropagation()}
                      onDoubleClick={(e) => e.stopPropagation()}
                      onClick={(e) => {
                        e.stopPropagation()
                        onConnectionMenuOpenChange?.(false)
                        onPanelModeChange?.("controls")
                      }}
                      className="cap-gear-btn"
                    >
                      <Icon name="sliders" size="xs" />
                    </button>
                  )}
                </div>
              )}
            </div>

            {open && connectionMenuOpen && connectionControl && (
              <div className="cap-sec">
                <IslandConnectionDrawer
                  {...connectionControl}
                  onClose={() => onConnectionMenuOpenChange?.(false)}
                />
              </div>
            )}

            <div className="cap-sec cap-hero-compact">
              <div className="cap-orb-l">
                <Bot
                  certainty={data.writingLevel}
                  size={104}
                  ringWidth={7}
                  ringGap={4}
                  inset={20}
                  rings={ringsFor(true)}
                  expr={expr}
                  prop={activeProp}
                  shot={shot}
                  reduced={isReduced}
                  pokeable={pokeable}
                  lookAtPhysical={lookAtPhysical}
                  onFacePointerDown={onBotFacePointerDown}
                  suppressPokeClickRef={suppressPokeClickRef}
                  dockEdge={dockEdge}
                  ticker={open ? ticker : null}
                  focus={focused}
                  display={display}
                  interactive={showQuotas}
                  onRingHover={onRingHover}
                  onRingClick={togglePin}
                  pinnedRing={pinRing}
                />
              </div>
              <div className="cap-bento-stack">{legend}</div>
            </div>

        {approvalAlert && (approvalAlert.kind === "waiting_approval" || approvalAlert.kind === "waiting_input" || approvalAlert.kind === "turn_complete") && (
          <div className="cap-sec cap-hook-banner">
            <div className="flex min-w-0 items-center gap-2">
              <PlatformLogo platform={approvalAlert.platform as PlatformId} size={14} />
              <span className="cap-wdot" />
              <span className="truncate text-xs font-semibold text-[var(--pn-capsule-orange)]">
                {approvalAlert.platformName} · {approvalAlert.summary}
              </span>
            </div>
            {isTauri && (
              <button
                type="button"
                className="cap-fix shrink-0"
                onClick={() => {
                  if (approvalAlert.sessionId) {
                    void api.openMainSession(approvalAlert.platform, approvalAlert.sessionId).catch(() => {})
                  } else {
                    void api.openMainSection("sessions").catch(() => {})
                  }
                }}
              >
                {t("查看会话")}
              </button>
            )}
          </div>
        )}

        {(sessionTotal > 0 || showDelta) && (
          <div className="cap-sec cap-col">
            <div className="cap-sh">
              <span>{sectionTitle}</span>
              <em>
                <AnimatedTokens
                  tokens={writing ? (data.liveDelta ?? data.deltaTokens) : segment.value}
                  text={data.deltaText}
                  countKey={writing ? data.deltaCountKey : undefined}
                  className="!text-[11px] !text-[var(--pn-capsule-green)]"
                />
              </em>
            </div>
            {sessionTotal > 0 && (
              <SessionList
                sessions={data.sessions!}
                showUnknownTag={data.sessionStatusUnknown}
                showSource
                onOpen={isTauri ? (session) => void api.openMainSession(data.platform, session.id).catch(() => {}) : undefined}
              />
            )}
          </div>
        )}

        {data.crossPlatformSessions && data.crossPlatformSessions.length > 0 && (
          <div className="cap-sec cap-col">
            <div className="cap-sh">
              <span>{t("跨平台活跃 · {count}", { count: data.crossPlatformSessions.length })}</span>
            </div>
            <div className="cap-src">
              {data.crossPlatformSessions.map((item) => (
                <button
                  key={`${item.platform}:${item.id}`}
                  type="button"
                  className="cap-xplat-row"
                  onClick={
                    isTauri
                      ? () => void api.openMainSession(item.platform, item.id).catch(() => {})
                      : undefined
                  }
                >
                  <PlatformLogo platform={item.platform} size={13} />
                  <span className="min-w-0 flex-1 truncate text-left text-xs text-[var(--pn-capsule-text)]" title={item.title}>
                    {item.title}
                  </span>
                  {item.connectionName && (
                    <span className={cn("max-w-[84px] shrink-0 truncate text-[10px]", item.confidence === "active_config" ? "cap-c" : "cap-t3")}>
                      {item.confidence === "active_config" ? t("{name} · 本机", { name: item.connectionName }) : item.connectionName}
                    </span>
                  )}
                  <b className="cap-num cap-mono text-[11px] cap-g">
                    {item.deltaTokens != null ? `+${compactQuotaNumber(item.deltaTokens)}` : item.state === "running" ? t("运行中") : t("活跃")}
                  </b>
                </button>
              ))}
            </div>
          </div>
        )}

        {breakdown && (
          <div className="cap-sec cap-col">
            <div className="cap-sh">
              <span>{t("今日按来源")}</span>
              {breakdown.coverage && <em className="cap-src-cov">{breakdown.coverage}</em>}
            </div>
            <div className="cap-src">
              {breakdown.rows.map((row) => (
                <div key={row.id} className="cap-src-row"><span title={row.name}>{row.name}</span><b className="cap-num">{row.value}</b></div>
              ))}
              {breakdown.more > 0 && <div className="cap-src-row cap-src-more"><span>{t("另有 {count} 个来源", { count: breakdown.more })}</span></div>}
            </div>
          </div>
        )}

        {relayOn && <GatewaySection status={gateway!.status!} activity={gateway!.activity} agents={agents} now={now} />}

        {data.todayTokenText && showQuotas && !liftTodayIntoHero && (
          <div className="cap-sec cap-foot">
            <div className="cap-row">
              <span className="cap-l">{t("本地今日 Token")}</span>
              <span className="cap-v cap-num" title={data.todayTokenNote ?? undefined}>{data.todayTokenText}</span>
            </div>
          </div>
        )}

        <div className="cap-sec cap-foot-compact">
          <span className="cap-foot-note" title={footnoteFull || undefined}>
            {footnoteCompact || t("今日用量明细")}
          </span>
          <span className="cap-lnk shrink-0 gap-3">
            {canViewRecap && onOpenRecap && (
              <button type="button" onClick={onOpenRecap}>{t("今日回顾")}</button>
            )}
            {isTauri && (
              <button type="button" onClick={() => void api.openMainUsage(data.platform, data.usageConnectionId ?? null).catch(() => {})}>
                {t("用量明细 →")}
              </button>
            )}
          </span>
        </div>
          </>
        )}
      </div>
    </IslandContour>
  )
}
