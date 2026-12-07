import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react"
import { translateDynamic, useI18n } from "@/i18n"
import { EVENTS } from "@/lib/events"
import type { DeltaPhase } from "@/components/island/TokenDelta"
import type { IslandData } from "@/components/island/UsageIsland"
import { CLAUDE_QUOTAS, LOCAL_SOURCE, RUNNING_SESSION_TEXT, SESSIONS, TOTAL_DELTA_TEXT } from "@/mock/data"
import { useSettings } from "@/hooks/useSettings"
import { useConnectionKind, useLiveUsage } from "@/hooks/useLiveUsage"
import { useConnections } from "@/hooks/useConnections"
import { shouldRefreshConnection } from "@/lib/refreshScope"
import { useApiUsage, useBalance, useCostEstimate, useQuota } from "@/hooks/useQuota"
import { toQuotaWindows } from "@/lib/quotaMap"
import {
  api,
  compactTokens,
  isTauri,
  listenEvent,
  resolveIslandLinkage,
  type AgentHookAlertDto,
  type LocalActiveAccountDto,
  type PlatformLiveBriefDto,
  type SourceBreakdownDto,
} from "@/lib/api"
import type { MainContextDto } from "@/lib/events"
import { SIGNAL_LABEL, SIGNAL_SHOW_MS, emptySignals, stepSignals, type ActiveSignal } from "@/lib/islandSignals"
import {
  cycleDynamicFocus,
  emptyDynamicFollowState,
  IGNORED_UNREGISTERED_STORAGE_KEY,
  readIgnoredUnregistered,
  stepDynamicFollow,
  unregisteredCredentialKey,
  writeIgnoredUnregistered,
} from "@/lib/islandDynamicFollow"
import { islandIdFromSearch, islandProfile } from "@/lib/islandProfile"
import { authQuotaRows } from "@/lib/authQuotaRows"
import type { IslandMode, PlatformId } from "@/types"
import { platformConfig, isFetchOnlyPlatform } from "@/lib/platforms"
import { connectionDisplayLabel, connectionLogoId } from "@/lib/connectionIdentity"
import { useSourceMetrics } from "@/hooks/useSourceMetrics"
import { useCollectionStatus } from "@/hooks/useCollectionStatus"
import { balanceSnapshotTime, connectionQueries, islandActiveConnection, islandAttribution, islandConnectionStatus, islandCost, relayQuotaConnection, todayTokenView, usageJumpConnection } from "@/lib/islandPresentation"
import { dockQuotaView } from "@/lib/dockQuotaView"
import { carriedDeltaCountKey, carriedDeltaView, latchSessionDelta } from "@/lib/carriedDelta"
import { islandWriting } from "@/lib/islandWriting"
import { onUsageChanged } from "@/lib/usageChanges"
import { useGatewayActivity } from "@/hooks/useGatewayActivity"
import { useAutomationWaiting } from "@/hooks/useAutomationWaiting"

export interface IslandWindowModelInput {
  /** 胶囊样式：模型入口只在胶囊下订阅，经典样式不查询、不监听 */
  capsule: boolean
  /** 当前形态：停靠且未探出时卡片不可见，余额 / 组织用量 / 本机费用暂停查询 */
  mode: IslandMode
  peek: boolean
  /** 原生拖动中：暂停逐帧追数 */
  dragging: boolean
}

/**
 * 经典与胶囊两个容器共用的数据装配。
 *
 * 两种样式读同一份设置、同一批查询；差别只在“何时需要这些数字”：
 * 形态与拖动由容器传进来（`mode` / `peek` / `dragging`），这里据此决定要不要查。
 * 数据表达式与拆分前逐字一致——拆容器不能顺带改数据语义。
 */
export function useIslandWindowModel({ capsule, mode, peek, dragging }: IslandWindowModelInput) {
  const { t, intlLocale, locale } = useI18n()
  const [quotaNow, setQuotaNow] = useState(() => Date.now())

  useEffect(() => {
    const timer = window.setInterval(() => setQuotaNow(Date.now()), 30_000)
    return () => window.clearInterval(timer)
  }, [])

  // 本岛身份：URL 带 clone 参数的是分身，否则是本体；连接与停靠按身份从设置里取
  const { settings } = useSettings()
  const cloneId = useMemo(() => islandIdFromSearch(window.location.search), [])
  const linkage = resolveIslandLinkage(settings.island_linkage)
  const ownProfile = islandProfile(settings, cloneId)
  const { connections, loading: connectionsLoading } = useConnections()
  // 4.2b #9 跟随主窗口：只有本体岛、开关打开时才听主窗口在看哪个连接；用户点「解除」后，
  // 直到主窗口换了连接之前都不再跟随
  const followOn = isTauri && !cloneId && linkage.follow_main
  const [mainContext, setMainContext] = useState<MainContextDto | null>(null)
  const [unfollowed, setUnfollowed] = useState<string | null>(null)
  useEffect(() => {
    if (!followOn) { setMainContext(null); return }
    let disposed = false
    void api.mainContext().then((value) => { if (!disposed) setMainContext(value) }).catch(() => {})
    const off = listenEvent(EVENTS.MAIN_CONTEXT, (value) => { if (!disposed) setMainContext(value) })
    return () => { disposed = true; void off.then((un) => un()).catch(() => {}) }
  }, [followOn])
  const contextKey = mainContext?.connection_id ? `${mainContext.page}:${mainContext.connection_id}` : null
  const followed = followOn && contextKey && unfollowed !== contextKey
    ? connections.find((c) => c.id === mainContext?.connection_id && c.status !== "paused") ?? null
    : null

  // ---------- 1A 全平台活跃监听 + 3A 本机切号防呆 + 4B 等待确认提醒（仅本体岛启用） ----------
  const primaryDynamicScope = isTauri && !cloneId
  const [liveOverview, setLiveOverview] = useState<PlatformLiveBriefDto[]>([])
  const [activeAccounts, setActiveAccounts] = useState<LocalActiveAccountDto[]>([])
  const [hookAlerts, setHookAlerts] = useState<AgentHookAlertDto[]>([])
  const [dynamicClock, setDynamicClock] = useState(() => Date.now())
  const followStateRef = useRef(emptyDynamicFollowState())
  const pendingTurnQuotaRefreshRef = useRef<string | null>(null)

  useEffect(() => {
    if (!primaryDynamicScope) {
      setLiveOverview([])
      setActiveAccounts([])
      setHookAlerts([])
      return
    }
    let disposed = false
    let overviewTimer = 0
    let lastOverviewPullAt = 0
    const OVERVIEW_THROTTLE_MS = 80
    const offs: Array<() => void> = []
    const bind = (p: Promise<() => void>) =>
      void p.then((un) => { if (disposed) un(); else offs.push(un) }).catch(() => {})

    const fetchOverviewNow = () => {
      lastOverviewPullAt = Date.now()
      void api.islandLiveOverview().then((rows) => {
        if (!disposed) {
          setLiveOverview(rows)
          setDynamicClock(Date.now())
        }
      }).catch(() => {})
    }

    // 首事件零延迟立即拉取，连续高频流式推送按 80ms 节流尾随补齐，避免纯尾去抖在持续输出期被饿死
    const pullOverview = () => {
      const elapsed = Date.now() - lastOverviewPullAt
      if (elapsed >= OVERVIEW_THROTTLE_MS) {
        window.clearTimeout(overviewTimer)
        overviewTimer = 0
        fetchOverviewNow()
        return
      }
      if (overviewTimer === 0) {
        overviewTimer = window.setTimeout(() => {
          overviewTimer = 0
          fetchOverviewNow()
        }, OVERVIEW_THROTTLE_MS - elapsed)
      }
    }

    void api.islandLiveOverview().then((rows) => { if (!disposed) setLiveOverview(rows) }).catch(() => {})
    void api.islandActiveAccounts().then((rows) => { if (!disposed) { setActiveAccounts(rows); setDynamicClock(Date.now()) } }).catch(() => {})
    if (linkage.agent_hooks) {
      void api.islandAgentHooksState().then((rows) => { if (!disposed) { setHookAlerts(rows); setDynamicClock(Date.now()) } }).catch(() => {})
    } else {
      setHookAlerts([])
    }

    bind(listenEvent(EVENTS.LIVE_USAGE, () => pullOverview()))
    bind(listenEvent(EVENTS.ACTIVE_ACCOUNT_CHANGED, (rows) => {
      if (!disposed) {
        setActiveAccounts(rows)
        setDynamicClock(Date.now())
      }
    }))
    bind(listenEvent(EVENTS.CONNECTIONS_CHANGED, () => {
      void api.islandActiveAccounts().then((rows) => {
        if (!disposed) {
          setActiveAccounts(rows)
          setDynamicClock(Date.now())
        }
      }).catch(() => {})
    }))
    bind(listenEvent(EVENTS.AGENT_HOOK_CHANGED, (rows) => {
      if (!disposed) {
        setHookAlerts(rows)
        setDynamicClock(Date.now())
      }
    }))

    return () => {
      disposed = true
      window.clearTimeout(overviewTimer)
      offs.forEach((off) => off())
    }
  }, [primaryDynamicScope, linkage.agent_hooks])

  const followActiveEnabled = primaryDynamicScope && linkage.follow_active && !followed
  const baselineConnection = islandActiveConnection(ownProfile.connection_id, connections, ownProfile.platform)

  const [ignoredUnregKeys, setIgnoredUnregKeys] = useState<Set<string>>(() => readIgnoredUnregistered())
  useEffect(() => {
    const onStorage = (event: StorageEvent) => {
      if (event.key === null || event.key === IGNORED_UNREGISTERED_STORAGE_KEY) {
        setIgnoredUnregKeys(readIgnoredUnregistered())
      }
    }
    window.addEventListener("storage", onStorage)
    return () => window.removeEventListener("storage", onStorage)
  }, [])

  const dynamicOut = useMemo(() => {
    const out = stepDynamicFollow(
      followStateRef.current,
      {
        enabled: followActiveEnabled,
        strictWriting: linkage.strict_writing,
        configuredPlatform: ownProfile.platform,
        overview: liveOverview,
        activeAccounts,
        hookAlerts: linkage.agent_hooks ? hookAlerts : [],
        currentConnectionId: followStateRef.current.focusedPlatform
          ? (connections.find((c) => c.platformId === followStateRef.current.focusedPlatform && c.status !== "paused")?.id ?? baselineConnection?.id ?? null)
          : (baselineConnection?.id ?? null),
        ignoredUnregistered: ignoredUnregKeys,
        nowMs: Math.max(quotaNow, dynamicClock),
      },
      (plat) => translateDynamic(platformConfig(plat as PlatformId).name),
    )
    followStateRef.current = out.state
    if (out.refreshQuotaConnectionId) {
      pendingTurnQuotaRefreshRef.current = out.refreshQuotaConnectionId
    }
    return out
  }, [
    followActiveEnabled,
    linkage.strict_writing,
    linkage.agent_hooks,
    ownProfile.platform,
    liveOverview,
    activeAccounts,
    hookAlerts,
    connections,
    baselineConnection?.id,
    ignoredUnregKeys,
    quotaNow,
    dynamicClock,
    locale,
  ])

  // 到期自动唤醒防抖驻留（2.4s）与轻提示（1.5s），无需轮询
  useEffect(() => {
    const deadlines = [
      dynamicOut.state.holdUntilMs,
      dynamicOut.activeCue?.untilMs ?? null,
    ].filter((ms): ms is number => ms !== null)
    if (deadlines.length === 0) return
    const earliest = Math.min(...deadlines)
    const waitMs = Math.max(20, earliest - Date.now() + 15)
    const timer = window.setTimeout(() => setDynamicClock(Date.now()), waitMs)
    return () => window.clearTimeout(timer)
  }, [dynamicOut.state.holdUntilMs, dynamicOut.activeCue?.untilMs])

  const handleCycleConcurrent = useCallback(() => {
    const activePlatforms = liveOverview
      .filter((b) => b.running_count > 0 || (!linkage.strict_writing && b.recent_count > 0))
      .map((b) => b.platform)
    followStateRef.current = cycleDynamicFocus(
      followStateRef.current,
      activePlatforms,
      (plat) => translateDynamic(platformConfig(plat as PlatformId).name),
      Date.now(),
    )
    setDynamicClock(Date.now())
  }, [liveOverview, linkage.strict_writing, locale])

  const dynamicConnection = followActiveEnabled && dynamicOut.targetConnectionId
    ? connections.find((c) => c.id === dynamicOut.targetConnectionId && c.status !== "paused") ?? null
    : null

  const suppressForLocalOnly = Boolean(
    dynamicOut.localOnlyMode && (followActiveEnabled || !ownProfile.connection_id),
  )

  const profile = followed
    ? { ...ownProfile, platform: followed.platformId, kind: followed.kind, connection_id: followed.id, connection_name: followed.name }
    : followActiveEnabled
      ? {
          ...ownProfile,
          platform: dynamicOut.targetPlatform,
          kind: dynamicOut.unregisteredLocal
            ? dynamicOut.unregisteredLocal.kind
            : (dynamicConnection?.kind ?? ownProfile.kind),
          connection_id: dynamicOut.unregisteredLocal || suppressForLocalOnly
            ? null
            : (dynamicConnection?.id ?? (dynamicOut.targetPlatform === ownProfile.platform ? ownProfile.connection_id : null)),
          connection_name: dynamicOut.unregisteredLocal || suppressForLocalOnly
            ? null
            : (dynamicConnection?.name ?? (dynamicOut.targetPlatform === ownProfile.platform ? ownProfile.connection_name : null)),
        }
      : ownProfile
  const islandPlatform = profile.platform
  const live = useLiveUsage(islandPlatform, true, settings.dnd, dragging)
  const collection = useCollectionStatus()
  // 接入方式来自本机真实配置，不写死
  const conn = useConnectionKind(islandPlatform)

  // 3A 陌生 Key 防呆：当本机生效了一把未录入 Jolu 的外部 Key 且未手动钉死其它连接时，清空已存连接引用，绝不张冠李戴展示旧账号额度
  const safeguardUnregistered = Boolean(
    dynamicOut.unregisteredLocal &&
    dynamicOut.unregisteredLocal.platform === islandPlatform &&
    (followActiveEnabled || !ownProfile.connection_id),
  )
  const effectiveLocalOnlyMode = !safeguardUnregistered && suppressForLocalOnly
    ? dynamicOut.localOnlyMode
    : null
  const [enrollingLocal, setEnrollingLocal] = useState(false)
  const [enrollNotice, setEnrollNotice] = useState<{ tone: "ok" | "warn" | "err"; text: string } | null>(null)
  useEffect(() => {
    setEnrollNotice(null)
  }, [islandPlatform])
  useEffect(() => {
    if (!enrollNotice || enrollNotice.tone === "err") return
    const timer = window.setTimeout(() => setEnrollNotice(null), 5_000)
    return () => window.clearTimeout(timer)
  }, [enrollNotice])

  const handleDismissUnregistered = useCallback(() => {
    const unreg = dynamicOut.unregisteredLocal
    if (!unreg) return
    const key = unregisteredCredentialKey(unreg)
    setIgnoredUnregKeys((prev) => {
      const next = new Set(prev)
      next.add(key)
      writeIgnoredUnregistered(next)
      return next
    })
    setEnrollNotice({ tone: "ok", text: t("已忽略此凭证，当前仅展示本机统计") })
  }, [dynamicOut.unregisteredLocal, t])

  const handleRestoreIgnoredUnregistered = useCallback(() => {
    const key = dynamicOut.ignoredCredentialKey
    if (!key) return
    setIgnoredUnregKeys((prev) => {
      const next = new Set(prev)
      next.delete(key)
      writeIgnoredUnregistered(next)
      return next
    })
  }, [dynamicOut.ignoredCredentialKey])

  const handleEnrollLocal = useCallback(() => {
    const unreg = dynamicOut.unregisteredLocal
    if (!isTauri || !unreg || enrollingLocal) return
    setEnrollingLocal(true)
    setEnrollNotice(null)
    void api
      .islandEnrollLocalAccount(unreg.platform, unreg.sourceAgent)
      .then(async (enrolled) => {
        if (!followActiveEnabled && enrolled.platform === ownProfile.platform) {
          await api.setIslandConnection(enrolled.connection_id, cloneId).catch(() => {})
        }
        const modelHint = enrolled.models_fetched > 0 ? t("（已同步 {count} 个模型）", { count: enrolled.models_fetched }) : ""
        setEnrollNotice({
          tone: enrolled.warning ? "warn" : "ok",
          text: enrolled.warning ?? t("已收录「{name}」{modelHint}", { name: enrolled.name, modelHint }),
        })
      })
      .catch((err) => {
        setEnrollNotice({ tone: "err", text: String(err) })
      })
      .finally(() => {
        setEnrollingLocal(false)
      })
  }, [dynamicOut.unregisteredLocal, enrollingLocal, followActiveEnabled, ownProfile.platform, cloneId, t])

  const active = safeguardUnregistered
    ? null
    : islandActiveConnection(profile.connection_id, connections, islandPlatform)
  // 连接归因（P0 / 2B）：收缩态那一行要说得出「哪条已存连接在跑」（exact / active_config / mapped）
  const activeConnection = safeguardUnregistered ? null : islandAttribution(live.attribution)
  const islandKind = safeguardUnregistered && dynamicOut.unregisteredLocal
    ? dynamicOut.unregisteredLocal.kind
    : (active?.kind ?? profile.kind)
  const localQuotaPlatform = (islandPlatform === "grok" || islandPlatform === "zcode") && islandKind === "auth"
  const queries = localQuotaPlatform
    ? { quota: null, balance: null, usage: null }
    : connectionQueries(active)
  // 停靠且未探出时，停靠条只画额度水位：额度照常轮询；余额、组织用量、本机费用与积分
  // 只在卡片里显示，此时暂停查询，探出或展开时立即补查（定时刷新走后端缓存，不额外打上游）。
  const cardsVisible = mode !== "docked" || peek
  const quota = useQuota(queries.quota)
  const grokLocalQuota = useQuota(null, "grok", islandPlatform === "grok" && islandKind === "auth")
  const zcodeLocalQuota = useQuota(null, "zcode", islandPlatform === "zcode" && islandKind === "auth")
  const balance = useBalance(queries.balance, cardsVisible)
  const officialApiUsage = useApiUsage(queries.usage, cardsVisible)
  const localCost = useCostEstimate(islandPlatform, "today", undefined, undefined, undefined, cardsVisible)
  useEffect(() => setQuotaNow(Date.now()), [islandPlatform])
  const nativeMonitor = isFetchOnlyPlatform(islandPlatform as PlatformId) && islandPlatform !== "grok" && islandKind !== "api"
  // 本机积分只有原生来源平台在卡片里展示；其他平台不查
  const sourceMetrics = useSourceMetrics(islandPlatform, "today", null, null, quotaNow, nativeMonitor && cardsVisible)
  const remainingQuota = islandPlatform === "grok" && islandKind === "auth" ? grokLocalQuota
    : islandPlatform === "zcode" && islandKind === "auth" ? zcodeLocalQuota : null
  const refreshing = useRef(false)
  const selectionRefreshKey = useRef<string | null>(null)
  const refreshGeneration = useRef(0)
  // 刷新反馈动画的序号：任一入口触发刷新都递增，岛的三种形态据此重放动画
  const [refreshSerial, setRefreshSerial] = useState(0)
  // 刷新是否进行中：驱动绿色流光循环，直到全部查询完成再收尾
  const [refreshActive, setRefreshActive] = useState(false)
  useEffect(() => {
    let disposed = false
    const offs: Array<() => void> = []
    const listen = (promise: Promise<() => void>) =>
      void promise.then((un) => { if (disposed) un(); else offs.push(un) }).catch(console.error)
    // 本平台统计真有变化才更新查询时刻（驱动本机积分重查），续期心跳与连续变化不逐条触发
    offs.push(onUsageChanged(islandPlatform, () => setQuotaNow(Date.now())))
    // 网络额度/余额/用量刷新，多个刷新事件共用同一防重入闸门。
    const refreshNetwork = (scanSessions: boolean) => {
      if (refreshing.current) return
      refreshing.current = true
      const generation = refreshGeneration.current
      setRefreshSerial((value) => value + 1)
      setRefreshActive(true)
      const jobs: Array<Promise<unknown>> = [quota.refresh(), balance.refresh(), officialApiUsage.refresh()]
      if (islandPlatform === "grok" && islandKind === "auth") jobs.push(grokLocalQuota.refresh())
      if (islandPlatform === "zcode" && islandKind === "auth") jobs.push(zcodeLocalQuota.refresh())
      if (scanSessions) jobs.push(api.scanLocalSessions())
      void Promise.all(jobs).catch(console.error).finally(() => {
        if (generation !== refreshGeneration.current) return
        refreshing.current = false
        setRefreshActive(false)
      })
    }
    // 右键“立即刷新”：连同本机会话一起重扫。
    listen(listenEvent(EVENTS.ISLAND_REFRESH, () => refreshNetwork(true)))
    // 连接管理“更新”凭证/网关、平台切换、监听器发现凭证变化：只需重查网络额度，
    // 会话由采集器/watcher 单独维护，不必在此重扫。
    listen(listenEvent(EVENTS.REFRESH_REQUESTED, (connectionId) => {
      if (shouldRefreshConnection(connectionId, active?.id)) refreshNetwork(false)
    }))
    if (pendingTurnQuotaRefreshRef.current && pendingTurnQuotaRefreshRef.current === active?.id) {
      pendingTurnQuotaRefreshRef.current = null
      refreshNetwork(false)
    }
    // 主面板「启用」完成后 settings-changed 与连接列表可能先后到达。
    // 等新连接实际成为灵动岛生效连接，再用它强制刷新额度与本机会话。
    const selectedKey = active?.id && profile.connection_id === active.id
      ? `${active.id}:${active.status}` : null
    if (selectionRefreshKey.current !== selectedKey) {
      selectionRefreshKey.current = selectedKey
      refreshGeneration.current += 1
      refreshing.current = false
      if (selectedKey) refreshNetwork(true)
      else setRefreshActive(false)
    }
    return () => { disposed = true; offs.forEach((off) => off()) }
  }, [active?.id, active?.status, profile.connection_id, islandPlatform, islandKind, queries.quota, quota.refresh, grokLocalQuota.refresh, zcodeLocalQuota.refresh, balance.refresh, officialApiUsage.refresh])
  const displayQuota = remainingQuota ?? quota
  const quotaWindows =
    displayQuota.state?.state === "ok" ? toQuotaWindows(displayQuota.state.windows, quotaNow) : null

  // 停靠条的额度形态：5h/7d 真实窗口 / 已确认无双窗口的彩虹双轨 / 未知空轨道。
  // 岛卡片与停靠条共用同一份查询结果，判定收敛在 dockQuotaView 一处。
  const quotaView = dockQuotaView({
    kind: islandKind,
    connected: localQuotaPlatform || Boolean(active && active.status !== "paused"),
    quotaQueried: localQuotaPlatform || Boolean(queries.quota),
    quotaLoading: displayQuota.loading,
    quotaState: displayQuota.state?.state ?? null,
    windows: quotaWindows,
  })
  const dockQuotas = quotaView.type === "windows" ? authQuotaRows(quotaView.windows) : authQuotaRows(undefined)

  // 采集异常按平台定界：只有当前灵动岛平台的来源出错时，会话状态才不可判定。
  // 其他平台的文件错误照常在来源说明里展示，但不把本平台会话打成「状态未知」。
  const sourceFailed = Boolean(
    collection.status && !collection.status.ok && collection.status.failed_sources.includes(islandPlatform),
  )

  // 模型入口只在胶囊样式下订阅；经典样式不查询、不监听。
  // 放在这里是因为 `working` 要把「网关请求在途」也算进去（§5.8），必须早于下面那次判定；
  // hook 调用顺序在每次渲染里都一样，位置前移不影响规则。
  const gateway = useGatewayActivity(capsule)
  // 4.2：网关正在调用另一条订阅连接时，额度环临时切到它（结果停留结束后回到本岛连接）
  const relayTarget = relayQuotaConnection(gateway.activity.shown, active?.id, connections, Boolean(cloneId))
  const relayQuotaQuery = useQuota(relayTarget?.id ?? null)
  const relayQuota = relayTarget && relayQuotaQuery.state?.state === "ok"
    ? { platform: relayTarget.platformId, name: relayTarget.name, windows: toQuotaWindows(relayQuotaQuery.state.windows, quotaNow) }
    : null

  // 胶囊的「正在写入」：三个信号任一为真（纯逻辑在 `lib/islandWriting.ts`，测试见同名 .test.mjs）
  //   1. 有 state === "running" 的会话（codex / claude 的生命周期来源；zcode 由后端按
  //      session.time_updated 推导，2026-11-14 起也能给出 running）；
  //   2. 网关转发有请求在途（只有 relay 模式才有事件，直连连接恒为 0）；
  //   3. 来源只给「最近活跃」窗口时（zcode 没有运行中会话的时刻），窗口内仍有写入——
  //      ZCode 的 model_usage 只在请求结束时落行，这是它唯一的落库痕迹。
  // 采集源出错（`sourceFailed`）只让展示的状态变「未知」，不再把「明明有请求在途」压成 false。
  const writingNow = Math.max(quotaNow, dynamicClock)
  const writing = islandWriting({
    sessions: live.sessions,
    recentWindow: live.activityKind === "recent",
    activeWindowSeconds: live.activeWindowSeconds,
    inFlight: gateway.relay ? gateway.activity.inFlight.length : 0,
    now: writingNow,
    sourceFailed,
    strict: linkage.strict_writing,
  })
  useEffect(() => {
    if (!writing.recentWrite || writing.lastWriteMs == null) return
    const windowMs = (live.activeWindowSeconds > 0 ? live.activeWindowSeconds : 90) * 1_000
    const waitMs = Math.max(50, writing.lastWriteMs + windowMs - Date.now() + 25)
    const timer = window.setTimeout(() => setDynamicClock(Date.now()), waitMs)
    return () => window.clearTimeout(timer)
  }, [writing.recentWrite, writing.lastWriteMs, live.activeWindowSeconds])
  const working = writing.working
  // 会话状态展示仍按来源可信度收敛：采集源出错时状态不可判定，逐条标「未知」。
  // 本轮增量取后端 running_tokens（只含 running 会话），拿不到就是 null——胶囊显示未知，
  // 不补 0、不拿示例数字。
  const islandSessions = sourceFailed
    ? live.sessions.map((session) => ({ ...session, state: "unknown" as const }))
    : live.sessions
  const liveDelta = sourceFailed ? null : live.runningDelta
  /* 胶囊收缩态尾部增量段的 A + B 组合（§5.7）：锁存值 ?? 今日累计。
     A 本轮终值锁存：进行中记下 running_tokens 的最新非零读数，结束后停在这个读数上，不跳变、
       不重新起跳；新一轮从 0 / 较小值往上走时被新值覆盖。锁存只存在这一处。
     B 今日累计兜底：应用重启（内存态锁存丢失）后、或当天第一笔还没落库时，显示 today_tokens。
     清空时机：今日累计归 0 / null（后端跨天重置、切换平台、重启后的初始快照）与手动刷新。
     不在前端判日期，也不在前端累加 Token。 */
  // 判定源放 ref：同一帧里 React 可能多次执行渲染体（严格模式、并发重放），
  // 按 ref 递推才能让每一步都拿到上一次的锁存值，不会互相覆盖成旧值。
  const latchedRef = useRef<number | null>(null)
  // 渲染用镜像是 state：锁存值变化要能自己触发一次更新，不依赖别处的状态碰巧跟着变。
  // 用 layout effect 同步，提交后、绘制前落定，不会出现一帧旧读数。
  const [latchedDelta, setLatchedDelta] = useState<number | null>(null)
  // 手动刷新（右键「立即刷新」、连接更新、平台切换）都走现有刷新入口：锁存一起清，
  // 本轮仍在写的会话会在下一次推送重新锁存；清掉后没有本轮值就回落到今日累计。
  const resetMark = useRef(refreshSerial)
  if (resetMark.current !== refreshSerial) {
    resetMark.current = refreshSerial
    latchedRef.current = null
  }
  const nextLatched = latchSessionDelta({
    previous: latchedRef.current,
    working,
    runningDelta: live.runningDelta,
    todayTokens: live.todayTokens,
  })
  if (nextLatched !== latchedRef.current) latchedRef.current = nextLatched
  useLayoutEffect(() => {
    setLatchedDelta((current) => (current === nextLatched ? current : nextLatched))
  }, [nextLatched])
  const carried = carriedDeltaView({
    latched: latchedDelta,
    todayTokens: live.todayTokens,
    sourceFailed,
  })
  const carriedDelta = carried.value
  const carriedSource = carried.source
  const carriedCountKey = carriedDeltaCountKey(carried.source, working)

  // 4.2「今日按来源」：只在胶囊卡片展开时查，本平台统计有变化时重查
  const [sourceBreakdown, setSourceBreakdown] = useState<SourceBreakdownDto | null>(null)
  const breakdownOn = capsule && isTauri && mode === "expanded"
  useEffect(() => {
    if (!breakdownOn) return
    let alive = true
    const load = () => void api.islandSourceBreakdown(islandPlatform)
      .then((value) => { if (alive) setSourceBreakdown(value) })
      .catch(() => { if (alive) setSourceBreakdown(null) })
    load()
    const off = onUsageChanged(islandPlatform, load)
    return () => { alive = false; off() }
  }, [breakdownOn, islandPlatform])

  // 4.2b #7 阈值 / 事件短时信号：只用已有数据在前端合成（纯逻辑 lib/islandSignals.ts）
  const signalState = useRef(emptySignals())
  const [signal, setSignal] = useState<ActiveSignal | null>(null)
  const shown = gateway.activity.shown
  const rejection = shown && shown.endedAt != null && shown.phase !== "ok" && (shown.statusCode === 429 || shown.statusCode === 402)
    ? `${shown.statusCode}@${shown.endedAt}` : null
  const usedPercents = (quotaWindows ?? []).map((w) => w.usedPercent).filter((n): n is number => n != null && Number.isFinite(n))
  const signalKey = `${usedPercents.join(",")}|${live.sessions.map((s) => s.id).join(",")}|${rejection ?? ""}|${islandPlatform}|${active?.id ?? ""}`
  useEffect(() => {
    if (!linkage.signals) { signalState.current = emptySignals(); return }
    const step = stepSignals(signalState.current, { usedPercents, sessionIds: live.sessions.map((s) => s.id), rejection }, Date.now())
    signalState.current = step.state
    if (!step.signal) return
    setSignal(step.signal)
    const timer = window.setTimeout(() => setSignal((current) => (current === step.signal ? null : current)), SIGNAL_SHOW_MS)
    return () => window.clearTimeout(timer)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [signalKey, linkage.signals])
  // 换平台 / 换连接时重建基线，免得把切换误报成「新会话」「跨过 80%」
  useEffect(() => { signalState.current = emptySignals(); setSignal(null) }, [islandPlatform, active?.id])

  // 「等额度」表情：本岛生效的连接上有自动化任务在等额度恢复（胶囊样式才读）
  const waitingIds = useAutomationWaiting(capsule)
  const automationWaiting = Boolean(active && waitingIds.has(active.id))

  // P1-4：今日 Token 的三态。`todayTokens` 为 null 时靠 coverage 区分
  // 「今天没有记录」（真零）与「有记录但都没给 Token」（未知）。纯逻辑在 islandPresentation。
  const todayView = todayTokenView({
    todayTokens: live.todayTokens,
    coverage: live.todayTokenCoverage,
    format: compactTokens,
  })

  const crossPlatformSessions = useMemo(() => {
    if (!primaryDynamicScope || mode !== "expanded") return []
    return liveOverview
      .filter((b) => b.platform !== islandPlatform)
      .flatMap((b) =>
        b.sessions.slice(0, 3).map((s) => ({
          platform: b.platform as PlatformId,
          platformName: translateDynamic(platformConfig(b.platform as PlatformId).name),
          id: s.session_id,
          title: s.title,
          state: (s.state !== "recent" ? s.state : "unknown") as "running" | "done" | "failed" | "unknown",
          deltaTokens: s.running_tokens ?? (s.delta_tokens > 0 ? s.delta_tokens : null),
          connectionName: s.attribution?.confidence && s.attribution.confidence !== "platform" ? s.attribution.name : null,
          confidence: s.attribution?.confidence ?? "platform",
        })),
      )
  }, [primaryDynamicScope, mode, liveOverview, islandPlatform, locale])

  const concurrentPeersView = useMemo(
    () =>
      dynamicOut.concurrentPeers.map((p) => ({
        ...p,
        platformName: translateDynamic(platformConfig(p.platform as PlatformId).name),
      })),
    [dynamicOut.concurrentPeers, locale],
  )

  const approvalAlertView = useMemo(() => {
    const alert = dynamicOut.approvalAlert
    if (!alert) return null
    return {
      platform: alert.platform,
      platformName: translateDynamic(platformConfig(alert.platform as PlatformId).name),
      kind: alert.kind,
      sessionId: alert.session_id,
      summary: alert.summary,
    }
  }, [dynamicOut.approvalAlert, locale])

  const fallbackPlatformName = translateDynamic(platformConfig(islandPlatform as PlatformId).name)
  const displayPlatformName = active ? connectionDisplayLabel(active, fallbackPlatformName) : fallbackPlatformName
  const displayLogoId = active ? connectionLogoId(active) : (islandPlatform as PlatformId)

  const sourceParts: string[] = []
  if (collection.status && !collection.status.ok) {
    sourceParts.push(t("采集异常：{errors}", { errors: collection.status.errors.join(t("；")) }))
  }
  if (officialApiUsage.state?.state === "ok") {
    sourceParts.push(t("API 用量来源：{source}", { source: officialApiUsage.state.source }))
  }
  sourceParts.push(t("统计来源：本机 {platform} 会话记录（无法按账号区分）", { platform: fallbackPlatformName }))
  sourceParts.push(
    live.activityKind === "running"
      ? t("按本轮开始／结束事件及会话存活状态判断；思考、等待输入及压缩期间保留会话与 Token")
      : islandPlatform === "zcode"
        ? t("{seconds} 秒内有新记录视为最近活跃；完成 / 失败 / 运行中按本机库的请求状态标注", { seconds: live.activeWindowSeconds })
        : t("{seconds} 秒内有新记录视为最近活跃", { seconds: live.activeWindowSeconds }),
  )
  const sourceText = sourceParts.join(" · ")

  const data: IslandData = isTauri || live.live
    ? {
        platform: islandPlatform as PlatformId,
        logoId: displayLogoId,
        platformName: displayPlatformName,
        // 本机 Token 与岛尾那一行取同一个三态值（P1-4）：无记录真零、全未知给破折号，
        // 部分覆盖时把说明接到 message 末尾，避免同屏出现两种口径。
        localMetrics: nativeMonitor ? {
          token: todayView.text,
          credits: sourceMetrics.data?.credits?.toLocaleString(intlLocale, { maximumFractionDigits: 4 }) ?? null,
          message: todayView.note ? t("{note}；本机留存记录，上报积分不等于余额。", { note: todayView.note }) : t("本机留存记录；上报积分不等于余额。"),
        } : undefined,
        kind: islandKind,
        // Auth 保持额度布局；未知值不回退成 API 用量。
        // 统一订阅条（批 6）：所有平台走同一条 quotas 渲染管道——
        // fetch-only 平台（Grok / ZCode / WorkBuddy 等）的后端同样返回 QuotaWindow[]，
        // 此前用 remainingMetrics 文本行渲染导致同一个岛上有两套订阅样式。
        quotas: islandKind === "auth" && islandPlatform === "codex" && quotaWindows
          ? authQuotaRows(quotaWindows, t("账号额度接口未返回该窗口"))
          : quotaWindows ?? undefined,
        quotaUnavailable: !quotaWindows,
        connected: localQuotaPlatform || Boolean(active && active.status !== "paused"),
        connectionId: active?.id ?? null,
        usageConnectionId: usageJumpConnection(live.attribution),
        // 收缩态那一行按置信度渲染：`exact` / `active_config` / `mapped` 显示连接名，
        // `platform` 或 null 保持现在的平台名。
        activeConnection,
        unregisteredLocal: safeguardUnregistered ? dynamicOut.unregisteredLocal : null,
        enrollingLocal,
        enrollNotice,
        onEnrollLocal: safeguardUnregistered ? handleEnrollLocal : undefined,
        onDismissUnregistered: safeguardUnregistered ? handleDismissUnregistered : undefined,
        localOnlyMode: effectiveLocalOnlyMode,
        onRestoreIgnoredUnregistered:
          effectiveLocalOnlyMode === "ignored_unregistered" ? handleRestoreIgnoredUnregistered : undefined,
        concurrentPeers: concurrentPeersView,
        onCycleConcurrent: concurrentPeersView.length > 0 ? handleCycleConcurrent : undefined,
        crossPlatformSessions,
        approvalAlert: approvalAlertView,
        dynamicCue: !settings.dnd && dynamicOut.activeCue
          ? { kind: dynamicOut.activeCue.kind, label: dynamicOut.activeCue.label }
          : null,
        // 4.2b：短时信号（免打扰或减少动效时只改颜色）、跟随主窗口
        signal: signal ? { kind: signal.kind, label: t(SIGNAL_LABEL[signal.kind]), at: signal.at, motion: !settings.dnd && !settings.reduce_motion } : null,
        following: followed
          ? {
              label: t("跟随中：{page} · {name}", {
                page: mainContext?.page === "usage" ? t("用量") : mainContext?.page === "providers" ? t("供应商") : t("主窗口"),
                name: followed.name,
              }),
              onUnfollow: () => setUnfollowed(contextKey),
            }
          : null,
        // 只有真正发起了额度查询、且结果是失败类状态时才算查询失败；不支持与加载中不算
        queryFailed: (localQuotaPlatform || Boolean(queries.quota)) && !displayQuota.loading
          && Boolean(displayQuota.state) && !["ok", "unsupported"].includes(displayQuota.state!.state),
        quotaMessage: active?.status === "paused" ? t("连接已断开，请在设置中重新连接")
          : quota.stale ? t("额度可能已过期，请刷新")
          : quota.loading && !quotaWindows ? t("正在查询额度…")
          : quota.state && quota.state.state !== "ok" ? quota.state.reason
          : islandPlatform !== "grok" && quotaWindows && !quotaWindows.some(w => w.key === "5h") ? t("当前连接未提供 5h 额度")
          : !quotaWindows && islandKind === "auth" ? t("暂无额度信息") : undefined,
        apiToday: {
          tokenLabel: officialApiUsage.state?.state === "ok" ? t("组织今日 Token") : t("本机今日 Token"),
          token: officialApiUsage.state?.state === "ok"
            ? t("{tokens} Token", { tokens: officialApiUsage.state.total_tokens.toLocaleString(intlLocale) })
            : todayView.text,
          ...islandCost(officialApiUsage.state?.state === "ok" ? officialApiUsage.state.cost_usd : null, localCost),
        },
        balanceText: queries.balance && balance.state?.state === "ok" ? `${balance.state.balance.toFixed(2)} ${balance.state.currency}` : undefined,
        balanceLevel: queries.balance && balance.state?.state === "ok" ? (balance.state.balance <= 0 ? "empty" : "healthy") : undefined,
        balanceTimeText: queries.balance && balance.state?.state === "ok" ? balanceSnapshotTime(balance.fetchedAt) ?? undefined : undefined,
        apiMessage: islandKind !== "api" ? undefined : active?.status === "paused" ? t("连接已断开，当前仅显示本机统计")
          : !active ? t("请先在连接管理中启用连接，当前仅显示本机统计")
          : queries.balance ? balance.stale ? t("余额可能已过期，请刷新") : balance.state && balance.state.state !== "ok" ? balance.state.reason : undefined
          : officialApiUsage.state?.state === "ok" ? officialApiUsage.state.cost_reason ?? undefined
          : officialApiUsage.state?.reason ?? (officialApiUsage.loading ? t("正在查询组织用量，暂显示本机统计") : undefined),
        todayTokenText: todayView.text,
        todayTokenNote: todayView.note,
        connectionLabel: active?.name ?? (profile.connection_id
          ? t("{name}（不可用）", { name: profile.connection_name ?? t("所选连接") })
          : conn.label ?? undefined),
        sessions: islandSessions,
        sessionStatusUnknown: sourceFailed,
        sessionCountText: sourceFailed && live.sessions.length > 0
          ? t("{count} 个会话状态未知", { count: live.sessions.length })
          : live.activityCountText,
        sessionSectionTitle: sourceFailed && live.sessions.length > 0
          ? t("{count} 个会话状态未知", { count: live.sessions.length })
          : live.activityCountText ?? undefined,
        // 逐帧追数由叶子组件经 LiveCountsContext 订阅，岛体本身不随每帧重渲染
        deltaCountKey: "total",
        deltaPhase: live.deltaPhase,
        // 胶囊收缩态用：是否有会话正在写入、本轮已写入的 Token 增量（未知为 null）。
        // 经典样式不读这两个字段。
        working,
        automationWaiting,
        writingLevel: writing.level,
        relayQuota,
        sourceBreakdown: breakdownOn ? sourceBreakdown : null,
        liveDelta,
        // 胶囊尾部增量段：锁存值 ?? 今日累计（§5.7），以及它来自哪一边（决定文案）。
        carriedDelta,
        carriedSource,
        carriedCountKey,
        status: safeguardUnregistered && dynamicOut.unregisteredLocal
          ? { tone: "warn", label: t("本机未保存凭证（{masked}）", { masked: dynamicOut.unregisteredLocal.masked }) }
          : effectiveLocalOnlyMode === "external_proxy"
            ? { tone: "success", label: t("外部代理托管 · 仅本机统计") }
            : effectiveLocalOnlyMode === "ignored_unregistered"
              ? { tone: "success", label: t("已忽略此凭证 · 仅本机统计") }
              : nativeMonitor && active?.status === "connected"
                ? { tone: "success", label: t("本机监控") }
                : islandConnectionStatus(active?.status ?? null, false, Boolean(profile.connection_id)),
        sourceText,
      }
    : {
        platform: "claude",
        logoId: "claude",
        platformName: "Claude",
        kind: "auth",
        quotas: CLAUDE_QUOTAS,
        sessions: SESSIONS,
        sessionCountText: RUNNING_SESSION_TEXT,
        deltaText: TOTAL_DELTA_TEXT,
        deltaPhase: "hold" as DeltaPhase,
        todayTokenText: "12.84M",
        status: { tone: "success", label: t("已连接") },
        sourceText: t("统计来源：{name}（{scope}）· 设计示例", { name: LOCAL_SOURCE.name, scope: LOCAL_SOURCE.scope }),
      }

  const mainWindowCenter = followed && mainContext?.main_center
    ? { x: mainContext.main_center[0], y: mainContext.main_center[1] }
    : null

  // 模型入口的数据在上面已经订阅（`working` 要读它的 inFlight），这里只把结果交给容器
  return {
    data,
    settings,
    linkage,
    mainWindowCenter,
    profile,
    cloneId,
    islandPlatform,
    connections,
    connectionsLoading,
    active,
    activeConnection,
    refreshActive,
    refreshSerial,
    /** 刷新防重入闸门：右键菜单据此显示“正在刷新” */
    refreshingRef: refreshing,
    quota,
    balance,
    quotaView,
    dockQuotas,
    quotaWindows,
    live,
    gateway,
  }
}
