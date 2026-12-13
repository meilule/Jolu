import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { intlLocale as currentIntlLocale, translateDynamic, useI18n } from "@/i18n"
import { EVENTS } from "@/lib/events"
import { invoke, isTauri, listenEvent } from "@/lib/api"
import { checkinApi, type CheckinRecordDto, type CheckinUpdate } from "@/lib/checkinApi"
import { demoCheckinApi } from "@/mock/checkin"
import {
  CHECKIN_EDITIONS, STATE_LABELS, applyCheckinUpdate, checkinAccountLabel, checkinSummary, checkinTargets,
  currentOutcome, initialCheckinAccount, rewardLabel, uniqueCheckinAccounts, type CheckinAccount, type CheckinEdition,
} from "@/lib/dailyCheckin"
import { checkinPeriodDisplay } from "@/lib/checkinStats"
import { localZone, zoneName } from "@/lib/usageStats"
import { cn } from "@/lib/utils"
import { Icon } from "@/icons"
import { Collapse, StampDrop } from "@/motion"
import {
  Banner, Button, Card, Checkbox, Count, EmptyState, IconButton, PageActions, QuotaRing, SkeletonLines,
  StatusPill, Switch, Tabs, type StatusTone,
} from "@/ui"
import { useToast } from "@/components/ui/Toast"
import { AccountConnectDialog } from "@/components/providers/AccountConnectDialog"
import { connectionProviderId, type ProviderId } from "@/lib/providerCatalog"
import { CheckinProviderDialog, CheckinRemoveAccountDialog } from "@/components/checkin/CheckinDialogs"
import { CheckinAccountDetailsDialog } from "@/components/checkin/CheckinAccountStats"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { useAccountSelection, type AccountSelection } from "@/hooks/useAccountSelection"
import { AccountBatchToolbar, BatchAccountDeleteDialog, type BatchAccountTarget } from "@/components/providers/AccountBatchControls"
import { removeAccounts, type BatchAccountDeleteResult } from "@/lib/accountActions"
import { providersApi } from "@/lib/providersApi"
type Activity = { kind: "refresh" | "claim"; done: number; total: number; name: string } | null
type CouponFilter = "all" | "ready" | "claimed" | "auto"
type LogFilter = "all" | "today" | "errors" | "history"

const PRIVACY_KEY = "jolu:checkin:hideAccounts"
const CLAIM_CONCURRENCY = 4
const checkinSource: typeof checkinApi = isTauri ? checkinApi : demoCheckinApi

async function withSuspendInhibit<T>(fn: () => Promise<T>): Promise<T> {
  if (!isTauri) return fn()
  let acquired = false
  try {
    await invoke<void>("set_suspend_inhibit", { inhibit: true })
    acquired = true
  } catch {
    // 非桌面端或宿主不支持防挂起指令时安全降级
  }
  try {
    return await fn()
  } finally {
    if (acquired) {
      void invoke<void>("set_suspend_inhibit", { inhibit: false }).catch(() => {})
    }
  }
}

interface CouponItem {
  key: string
  entry: CheckinEdition
  account: CheckinAccount | null
  pausedCount: number
}

function compactNumber(n: number): string {
  if (n >= 1_000_000_000) return `${+(n / 1_000_000_000).toFixed(1)}B`
  if (n >= 1_000_000) return `${+(n / 1_000_000).toFixed(0)}M`
  if (n >= 10_000) return `${+(n / 1_000).toFixed(1)}K`
  return n.toLocaleString(currentIntlLocale(), { maximumFractionDigits: 2 })
}

function failedUpdate(account: CheckinAccount, message: string, state: "failed" | "unknown" = "failed"): CheckinUpdate {
  return {
    id: account.id,
    account_key: null,
    account: null,
    checked_at: Date.now(),
    statistics: null,
    outcome: { state, message, reward: null, unit: account.outcome.unit, period_key: null, reset_at: null },
  }
}

/**
 * 融合 I-Fusion · 一键签到：4×2 竖版光泽礼券、双圈圆章落印、自动签到双档巡检与可折叠日志舱。
 */
export function CheckinView({ active = true, visible = true }: { active?: boolean; visible?: boolean }) {
  const { t, intlLocale, isEn } = useI18n()
  const [connecting, setConnecting] = useState<ProviderId | null>(null)
  const connectingRef = useRef<ProviderId | null>(null)
  const [choosingProvider, setChoosingProvider] = useState(false)
  const choosingProviderRef = useRef(false)
  const openConnection = (provider: ProviderId | null) => {
    if (!provider) return
    connectingRef.current = provider
    setConnecting(provider)
  }

  const openZcodeClient = async () => {
    if (!isTauri) return
    try {
      await invoke<void>("open_zcode_client")
    } catch (error) {
      setError(String(error))
    }
  }

  const [accounts, setAccounts] = useState<CheckinAccount[]>([])
  const [records, setRecords] = useState<CheckinRecordDto[]>([])
  const [autoEnabled, setAutoEnabled] = useState(false)
  const [autoSaving, setAutoSaving] = useState(false)
  const [loaded, setLoaded] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [activity, setActivity] = useState<Activity>(null)
  const [freshStamps, setFreshStamps] = useState<Set<string>>(() => new Set())
  const [detailsAccount, setDetailsAccount] = useState<{ account: CheckinAccount; entry: CheckinEdition } | null>(null)
  const [removingAccount, setRemovingAccount] = useState<CheckinAccount | null>(null)
  const removingAccountRef = useRef<CheckinAccount | null>(null)
  const [removing, setRemoving] = useState(false)
  const [removeError, setRemoveError] = useState<string | null>(null)
  const selection = useAccountSelection(accounts)
  const [batchTargets, setBatchTargets] = useState<BatchAccountTarget[] | null>(null)
  const batchTargetsRef = useRef<BatchAccountTarget[] | null>(null)
  const [batchDeleting, setBatchDeleting] = useState(false)
  const [hidden, setHidden] = useState(() => {
    try { return localStorage.getItem(PRIVACY_KEY) === "1" } catch { return false }
  })
  const [statusFilter, setStatusFilter] = useState<CouponFilter>("all")
  const [logFilter, setLogFilter] = useState<LogFilter>("all")
  const [logOpen, setLogOpen] = useState(true)
  const [dayTick, tick] = useState(0)
  const alive = useRef(true)
  const operating = useRef(false)
  const activeRef = useRef(active)
  activeRef.current = active
  const pendingRefresh = useRef(false)
  const lastFocusRefreshRef = useRef(0)
  const refreshRef = useRef<() => Promise<void>>(async () => {})
  const toast = useToast()

  const refresh = useCallback(async (notify = false) => {
    if (connectingRef.current || choosingProviderRef.current || removingAccountRef.current || batchTargetsRef.current) {
      pendingRefresh.current = true
      return
    }
    if (operating.current) return
    operating.current = true
    pendingRefresh.current = false
    lastFocusRefreshRef.current = Date.now()
    if (alive.current) {
      setError(null)
      setActivity({ kind: "refresh", done: 0, total: 0, name: "" })
    }
    try {
      const data = await checkinSource.overview()
      if (!alive.current) return
      let rows = data.accounts.map(initialCheckinAccount)
      setAccounts(rows)
      setRecords(data.records)
      if (typeof data.auto_checkin_enabled === "boolean") setAutoEnabled(data.auto_checkin_enabled)
      setLoaded(true)
      const targets = rows.filter((a) => a.connection_status !== "paused" && CHECKIN_EDITIONS.some((e) => e.manual && e.platform === a.platform && e.edition === a.edition))
      let cursor = 0
      let done = 0
      if (targets.length > 0) {
        await withSuspendInhibit(async () => {
          await Promise.all(Array.from({ length: Math.min(3, targets.length) }, async () => {
            while (alive.current && cursor < targets.length) {
              const account = targets[cursor++]
              let update: CheckinUpdate
              try { update = await checkinSource.status(account.id) }
              catch { update = failedUpdate(account, t("签到状态读取失败，请重新查询")) }
              if (notify && alive.current && activeRef.current && update.account_key !== null) {
                try { await providersApi.connectionQuota(account.id, true) } catch { /* 额度区独立展示查询失败 */ }
              }
              if (!alive.current) return
              rows = applyCheckinUpdate(rows, update)
              setAccounts(rows)
              setActivity({ kind: "refresh", done: ++done, total: targets.length, name: "" })
            }
          }))
        })
      }
      if (notify && alive.current) {
        const summary = checkinSummary(rows)
        const detail = summary.errors
          ? t("{ready} 个待盖章 · {claimed} 个已盖章 · {errors} 个需处理", { ready: summary.ready, claimed: summary.claimed, errors: summary.errors })
          : t("{ready} 个待盖章 · {claimed} 个已盖章", { ready: summary.ready, claimed: summary.claimed })
        if (summary.errors) toast.warn(t("签到状态已刷新"), detail)
        else toast.success(t("签到状态已刷新"), detail)
      }
    } catch {
      if (alive.current) {
        setError(t("签到账号或记录读取失败，请重新读取。"))
        if (notify) toast.danger(t("签到状态刷新失败"), t("签到账号或记录读取失败，请重新读取。"))
      }
    } finally {
      operating.current = false
      if (alive.current) {
        setActivity(null)
        if (pendingRefresh.current) void refreshRef.current()
      }
    }
  }, [toast, t])
  refreshRef.current = refresh

  useEffect(() => {
    alive.current = true
    void refresh()
    const offs: Array<() => void> = []
    const onChanged = () => {
      if (!alive.current) return
      if (operating.current) pendingRefresh.current = true
      else if (activeRef.current) void refresh()
    }
    void listenEvent(EVENTS.CONNECTIONS_CHANGED, onChanged).then((un) => { if (alive.current) offs.push(un); else un() }).catch(() => {})
    void listenEvent(EVENTS.DAILY_CHECKIN_CHANGED, onChanged).then((un) => { if (alive.current) offs.push(un); else un() }).catch(() => {})
    return () => { alive.current = false; offs.forEach((off) => off()) }
  }, [refresh])

  useEffect(() => {
    if (!active) return
    const onFocus = () => {
      if (document.visibilityState !== "visible") return
      const now = Date.now()
      if (now - lastFocusRefreshRef.current < 15_000) return
      lastFocusRefreshRef.current = now
      void refresh()
    }
    const timer = window.setInterval(() => {
      tick((value) => value + 1)
      if (document.visibilityState === "visible") void refresh()
    }, 60_000)
    window.addEventListener("focus", onFocus)
    document.addEventListener("visibilitychange", onFocus)
    if (loaded && !operating.current) {
      lastFocusRefreshRef.current = Date.now()
      void refresh()
    }
    return () => {
      window.clearInterval(timer)
      window.removeEventListener("focus", onFocus)
      document.removeEventListener("visibilitychange", onFocus)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, refresh])

  const queryOne = async (account: CheckinAccount) => {
    if (operating.current) return
    operating.current = true
    setActivity({ kind: "refresh", done: 0, total: 1, name: account.name })
    try {
      const result = await checkinSource.status(account.id)
      if (alive.current) setAccounts((rows) => applyCheckinUpdate(rows, result))
    } catch {
      if (alive.current) setAccounts((rows) => applyCheckinUpdate(rows, failedUpdate(account, t("签到状态读取失败，请重新查询"))))
    } finally {
      operating.current = false
      if (alive.current) { setActivity(null); if (pendingRefresh.current) void refresh() }
    }
  }

  const runClaim = async (selected?: CheckinAccount) => {
    if (operating.current) return
    const targets = checkinTargets(selected ? [selected] : accounts).filter((a) => a.platform !== "zcode")
    if (!targets.length) return
    operating.current = true
    let rows = accounts
    let cursor = 0
    let finished = 0
    let claimed = 0
    let failures = 0
    const activeNames = new Map<string, string>()
    const currentName = () => activeNames.values().next().value ?? ""
    setActivity({ kind: "claim", done: 0, total: targets.length, name: "" })
    try {
      await withSuspendInhibit(async () => {
        await Promise.all(Array.from({ length: Math.min(CLAIM_CONCURRENCY, targets.length) }, async () => {
          while (alive.current && cursor < targets.length) {
            const account = targets[cursor++]
            if (!checkinTargets(rows).some((a) => a.id === account.id)) {
              finished++
              if (alive.current) setActivity({ kind: "claim", done: finished, total: targets.length, name: currentName() })
              continue
            }
            const displayName = hidden ? t("账号") : account.name
            activeNames.set(account.id, displayName)
            if (alive.current) setActivity({ kind: "claim", done: finished, total: targets.length, name: displayName })
            let update: CheckinUpdate
            try { update = await checkinSource.claim(account.id, account.account_key!) }
            catch { update = failedUpdate(account, t("领取结果尚未确认，请先刷新状态核实"), "unknown") }
            finally { activeNames.delete(account.id) }
            rows = applyCheckinUpdate(rows, update)
            if (update.outcome.state === "claimed") {
              claimed++
              if (alive.current) setFreshStamps((prev) => new Set(prev).add(account.id))
            } else {
              failures++
            }
            finished++
            if (alive.current) {
              setAccounts(rows)
              setActivity({ kind: "claim", done: finished, total: targets.length, name: currentName() })
            }
          }
        }))
      })
      if (alive.current) {
        const title = failures
          ? t("本次盖章完成：{claimed} 个已盖章，{failures} 个需处理", { claimed, failures })
          : t("本次盖章完成：{claimed} 个已盖章", { claimed })
        if (failures) toast.warn(title, t("请查看对应礼券卡状态；未自动重试领取。"))
        else toast.success(title)
        try { setRecords((await checkinSource.overview()).records) }
        catch { setError(t("签到操作已结束，但最新记录读取失败，请刷新状态。")) }
      }
    } finally {
      operating.current = false
      if (alive.current) { setActivity(null); if (pendingRefresh.current) void refresh() }
    }
  }

  const toggleGlobalAuto = async (next: boolean) => {
    if (autoSaving) return
    setAutoSaving(true)
    const prev = autoEnabled
    setAutoEnabled(next)
    try {
      const saved = await checkinSource.setAutoEnabled(next)
      setAutoEnabled(saved)
      toast.success(saved ? t("已开启自动签到") : t("已关闭自动签到"), saved ? t("应用启动时自动补签，并在每日 00:05 / 10:05 自动巡检盖章") : undefined)
    } catch (err) {
      setAutoEnabled(prev)
      toast.danger(t("保存自动签到设置失败"), String(err))
    } finally {
      setAutoSaving(false)
    }
  }

  const toggleAccountAuto = async (account: CheckinAccount) => {
    const next = !(account.auto_checkin ?? true)
    setAccounts((rows) => rows.map((r) => (r.id === account.id ? { ...r, auto_checkin: next } : r)))
    try {
      await checkinSource.setAccountAuto(account.id, next)
      toast.success(next ? t("已为此账号启用自动签") : t("已暂停此账号的自动签"))
    } catch (err) {
      setAccounts((rows) => rows.map((r) => (r.id === account.id ? { ...r, auto_checkin: !next } : r)))
      toast.danger(t("更新失败"), String(err))
    }
  }

  const summary = checkinSummary(accounts)
  const claimableReadyCount = checkinTargets(accounts).filter((a) => a.platform !== "zcode").length
  const unresolved = accounts.filter((a) => !CHECKIN_EDITIONS.some((e) => e.platform === a.platform && e.edition === a.edition))
  const operationBusy = activity !== null || removingAccount !== null || batchTargets !== null || batchDeleting
  const busy = operationBusy || selection.active

  const closeRemove = () => {
    if (operating.current) return
    removingAccountRef.current = null
    setRemovingAccount(null)
    setRemoveError(null)
    if (pendingRefresh.current) void refresh()
  }

  const removeAccount = async () => {
    const account = removingAccountRef.current
    if (!account || operating.current) return
    operating.current = true
    setRemoving(true)
    setRemoveError(null)
    try {
      await providersApi.removeConnection(account.id)
      if (!alive.current) return
      setAccounts((rows) => rows.filter((row) => row.id !== account.id))
      removingAccountRef.current = null
      setRemovingAccount(null)
      toast.success(t("账号已删除"), t("已移除 Jolu 中的连接，签到记录保留。"))
      pendingRefresh.current = true
    } catch (reason) {
      if (alive.current) setRemoveError(String(reason))
    } finally {
      operating.current = false
      if (alive.current) {
        setRemoving(false)
        if (!removingAccountRef.current && pendingRefresh.current) void refresh()
      }
    }
  }

  const closeBatch = () => {
    if (operating.current) return
    batchTargetsRef.current = null
    setBatchTargets(null)
    if (pendingRefresh.current) void refresh()
  }

  const removeSelected = async (ids: string[]): Promise<BatchAccountDeleteResult> => {
    if (operating.current) return { deletedIds: [], failed: ids.map((id) => ({ id, message: t("当前操作尚未结束，请稍后重试") })) }
    const confirmed = new Set(batchTargetsRef.current?.map((target) => target.id))
    const accepted = ids.filter((id) => confirmed.has(id))
    operating.current = true
    setBatchDeleting(true)
    try {
      const result = await withSuspendInhibit(() => removeAccounts(accepted, providersApi.removeConnection))
      if (alive.current) {
        const deleted = new Set(result.deletedIds)
        setAccounts((rows) => rows.filter((row) => !deleted.has(row.id)))
        selection.discard(result.deletedIds)
        if (result.failed.length) toast.warn(t("已删除 {deleted} 个账号，{failed} 个未删除", { deleted: result.deletedIds.length, failed: result.failed.length }), t("失败账号已保留，可在确认窗口重试。"))
        else toast.success(t("已删除 {deleted} 个账号", { deleted: result.deletedIds.length }), t("签到记录保留，原工具登录不受影响。"))
        pendingRefresh.current = true
      }
      return result
    } finally {
      operating.current = false
      if (alive.current) setBatchDeleting(false)
    }
  }

  const privacy = () => setHidden((value) => {
    try { localStorage.setItem(PRIVACY_KEY, value ? "0" : "1") } catch { /* ignore */ }
    return !value
  })

  // 仅展示实际已连接的账号礼券，未连接的平台不占空位，统一由末尾「添加签到账号」入口新增
  const couponItems = useMemo<CouponItem[]>(() => {
    const out: CouponItem[] = []
    for (const entry of CHECKIN_EDITIONS) {
      const allForEdition = accounts.filter((a) => a.platform === entry.platform && a.edition === entry.edition)
      const displayed = selection.active
        ? allForEdition
        : uniqueCheckinAccounts(allForEdition.filter((a) => a.connection_status !== "paused"))
      for (const acc of displayed) {
        out.push({ key: `acc:${acc.id}`, entry, account: acc, pausedCount: 0 })
      }
    }
    return out
  }, [accounts, selection.active])

  const matchesCouponFilter = (item: CouponItem, filter: CouponFilter): boolean => {
    if (filter === "all" || selection.active) return true
    if (filter === "auto") {
      if (!item.entry.manual) return true
      return Boolean(item.account && item.entry.platform !== "zcode" && (item.account.auto_checkin ?? true))
    }
    if (!item.account) return false
    const st = currentOutcome(item.account).state
    if (filter === "ready") return st === "ready"
    if (filter === "claimed") return st === "claimed"
    return true
  }

  const visibleCoupons = useMemo(
    () => couponItems.filter((item) => matchesCouponFilter(item, statusFilter)),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [couponItems, statusFilter, selection.active],
  )
  const readyCount = couponItems.filter((item) => matchesCouponFilter(item, "ready")).length
  const claimedCount = couponItems.filter((item) => matchesCouponFilter(item, "claimed")).length
  const autoFilterCount = couponItems.filter((item) => matchesCouponFilter(item, "auto")).length

  const actionableTotal = summary.ready + summary.claimed
  const progressPercent = actionableTotal > 0 ? Math.round((summary.claimed / actionableTotal) * 100) : null

  const todayMidnightMs = useMemo(() => {
    void dayTick
    const now = new Date()
    return new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime()
  }, [dayTick])

  const todayClaimedRewardText = useMemo(() => {
    const todayClaims = records.filter((r) => r.created_ms >= todayMidnightMs && r.outcome.state === "claimed" && r.outcome.reward !== null && r.platform !== "zcode")
    if (todayClaims.length === 0) return null
    const total = todayClaims.reduce((sum, r) => sum + (r.outcome.reward ?? 0), 0)
    return total > 0 ? t("已入账 +{amount}", { amount: compactNumber(total) }) : null
  }, [records, todayMidnightMs, t])

  const filteredRecords = useMemo(() => {
    return records.filter((r) => {
      if (logFilter === "today") return r.created_ms >= todayMidnightMs && r.outcome.state === "claimed"
      if (logFilter === "errors") return r.outcome.state !== "claimed" && r.outcome.state !== "ready"
      if (logFilter === "history") return r.created_ms < todayMidnightMs
      return true
    })
  }, [records, logFilter, todayMidnightMs])

  const tzRaw = isEn ? localZone() : zoneName(localZone())
  const tzLabel = tzRaw === /* i18n-ignore */ "本地" ? t("本地") : tzRaw

  return (
    <section aria-label={t("每日签到")} className="@container flex min-w-0 flex-col gap-3.5">
      {/* 页头操作槽（融合 I-Fusion：仅本页可见时挂入页头 Portal，防止保活隐藏态串到其他页面） */}
      <PageActions active={visible}>
        <IconButton
          icon="refresh"
          label={t("刷新签到状态")}
          kind="surface"
          size="sm"
          disabled={busy}
          onClick={() => void refresh(true)}
        />
        <IconButton
          icon={hidden ? "eyeOff" : "eye"}
          label={hidden ? t("显示账号") : t("隐藏账号")}
          kind="surface"
          size="sm"
          onClick={privacy}
        />
        {!selection.active && (
          <AccountBatchToolbar
            selection={selection}
            total={accounts.length}
            disabled={operationBusy || !loaded}
            onDelete={() => undefined}
          />
        )}
        <Button kind="soft" size="sm" icon="add" disabled={busy} onClick={() => { choosingProviderRef.current = true; setChoosingProvider(true) }}>
          {t("添加账号")}
        </Button>
      </PageActions>

      {/* 批量选择展开条 */}
      {selection.active && (
        <div data-checkin-batch-toolbar>
          <AccountBatchToolbar
            selection={selection}
            total={accounts.length}
            disabled={operationBusy || !loaded}
            onDelete={() => {
              if (operating.current) return
              const targets = accounts.filter((account) => selection.selected.has(account.id)).map((account) => {
                const entry = CHECKIN_EDITIONS.find((item) => item.platform === account.platform && item.edition === account.edition)
                return {
                  id: account.id,
                  label: checkinAccountLabel(account, hidden),
                  provider: entry ? `${t(entry.name)} ${t(entry.region)}` : t("版本未识别"),
                  current: account.id.startsWith("monitor:native:"),
                }
              })
              if (!targets.length) return
              batchTargetsRef.current = targets
              setBatchTargets(targets)
            }}
          />
        </div>
      )}

      {/* 顶部总览与自动签到控制条（融合 I-Fusion） */}
      <Card className="flex-row flex-wrap items-center gap-3.5 px-4 py-3">
        <div data-checkin-toolbar className="flex min-w-0 flex-1 flex-wrap items-center gap-3.5">
          <div className="flex min-w-[230px] items-center gap-3">
            <QuotaRing size="sm" usedPercent={progressPercent}>
              {loaded && actionableTotal > 0 ? `${summary.claimed}/${actionableTotal}` : "—"}
            </QuotaRing>
            <div className="flex min-w-0 flex-col gap-0.5">
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-[14.5px] font-bold text-jn-text">
                  {activity?.kind === "refresh"
                    ? t("正在查询签到状态…")
                    : error
                      ? t("状态可能已过期，请刷新核实")
                      : !loaded
                        ? t("读取签到状态…")
                        : claimableReadyCount > 0
                          ? t("今日 {claimed}/{total} 已盖章 · {ready} 个待签", { claimed: summary.claimed, total: actionableTotal, ready: claimableReadyCount })
                          : actionableTotal > 0
                            ? t("今日 {claimed}/{total} 已全部盖章", { claimed: summary.claimed, total: actionableTotal })
                            : t("尚未连接可签到账号")}
                </span>
                {todayClaimedRewardText && <StatusPill tone="success">{todayClaimedRewardText}</StatusPill>}
              </div>
              <span className="truncate text-[11px] text-jn-text-3">
                {summary.errors > 0
                  ? t("{errors} 个登录异常阻断 · 今天 00:00 / 10:00 分档开启 · {zone}时区", { errors: summary.errors, zone: tzLabel })
                  : t("今天 00:00 / 10:00 分档开启 · {zone}时区", { zone: tzLabel })}
              </span>
            </div>
          </div>

          {/* 自动签到总开关胶囊 */}
          <div
            className={cn(
              "flex h-9 items-center gap-2 rounded-full border px-3",
              autoEnabled ? "border-jn-primary-soft bg-jn-primary-wash" : "border-jn-line bg-jn-well",
            )}
          >
            <Icon name="spark" size="xs" className={autoEnabled ? "text-jn-primary" : "text-jn-text-3"} />
            <span className="text-[12px] font-bold text-jn-text">{t("自动签到")}</span>
            <Switch
              size="sm"
              checked={autoEnabled}
              disabled={autoSaving || busy}
              label={t("自动签到总开关")}
              onChange={(next) => void toggleGlobalAuto(next)}
            />
            <span className="hidden text-[11px] text-jn-text-2 @[1080px]:inline">{t("启动补签 + 00:05 / 10:05")}</span>
          </div>

          <span className="min-w-0 flex-1" />

          <Tabs
            style="segment"
            value={selection.active ? "all" : statusFilter}
            onChange={(next) => { if (!selection.active) setStatusFilter(next) }}
            items={[
              { key: "all" as const, label: t("全部 {count}", { count: couponItems.length }) },
              { key: "ready" as const, label: t("待签 {count}", { count: readyCount }) },
              { key: "claimed" as const, label: t("已盖章 {count}", { count: claimedCount }) },
              { key: "auto" as const, label: t("自动签 {count}", { count: autoFilterCount }) },
            ]}
          />

          <Button
            kind="primary"
            size="sm"
            icon="check"
            disabled={busy || claimableReadyCount === 0}
            loading={activity?.kind === "claim"}
            onClick={() => void runClaim()}
          >
            {claimableReadyCount > 0 ? t("一键盖章 ({count})", { count: claimableReadyCount }) : t("一键盖章")}
          </Button>
        </div>
      </Card>

      {error && (
        <Banner tone="warning" action={<Button size="sm" kind="danger" disabled={busy} onClick={() => void refresh()}>{t("重新读取")}</Button>}>
          {error}
        </Banner>
      )}

      {!loaded && busy ? (
        <Card><SkeletonLines lines={4} /></Card>
      ) : (
        <>
          {unresolved.length > 0 && (
            <Banner tone="warning" action={selection.active ? undefined : <Button size="sm" kind="ghost" disabled={busy} onClick={() => openConnection("claude")}>{t("连接账号")}</Button>}>
              {t("{count} 个账号的版本无法核实，请重新授权对应版本。", { count: unresolved.length })}
            </Banner>
          )}

          {/* 竖版光泽礼券网格：锁定 224–246px × 348px 竖长比例，只展示已连接账号 + 末尾添加卡 */}
          {visibleCoupons.length === 0 && (statusFilter !== "all" || selection.active) ? (
            <Card>
              <EmptyState
                icon="check"
                title={t("当前筛选下没有礼券卡")}
                reason={t("切换上方筛选分类，或点击「全部」查看全部已连接账号。")}
                action={<Button kind="soft" size="sm" onClick={() => setStatusFilter("all")}>{t("查看全部")}</Button>}
              />
            </Card>
          ) : (
            <div className="grid grid-cols-1 gap-4 px-1.5 pt-1.5 pb-4 @[480px]:grid-cols-2 @[720px]:grid-cols-3 @[940px]:grid-cols-4 @[1240px]:grid-cols-5 @[1500px]:grid-cols-6">
              {visibleCoupons.map((item) => (
                <CheckinCouponCard
                  key={item.key}
                  item={item}
                  autoGlobalEnabled={autoEnabled}
                  freshStamp={item.account ? freshStamps.has(item.account.id) : false}
                  busy={busy}
                  hidden={hidden}
                  selection={selection}
                  selectionDisabled={operationBusy}
                  onConnect={() => openConnection(connectionProviderId({ platformId: item.entry.platform, edition: item.entry.edition }))}
                  onQuery={(acc) => void queryOne(acc)}
                  onClaim={(acc) => void runClaim(acc)}
                  onToggleAccountAuto={(acc) => void toggleAccountAuto(acc)}
                  onOpenDetails={(acc) => setDetailsAccount({ account: acc, entry: item.entry })}
                  onRemove={(acc) => {
                    if (operating.current) return
                    removingAccountRef.current = acc
                    setRemovingAccount(acc)
                    setRemoveError(null)
                  }}
                  onOpenZcodeClient={() => void openZcodeClient()}
                />
              ))}

              {/* 末位虚线引导卡：+ 添加签到账号（与已连接礼券同宽同高） */}
              {statusFilter === "all" && !selection.active && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => { choosingProviderRef.current = true; setChoosingProvider(true) }}
                  className="jn-coupon-add jn-interactive flex h-[348px] flex-col items-center justify-center gap-2.5 whitespace-normal rounded-[22px] p-5 text-center disabled:opacity-45"
                >
                  <span className="grid size-[46px] place-items-center rounded-[15px] border border-jn-primary-soft bg-jn-surface text-jn-primary shadow-[0_4px_12px_rgba(22,168,98,0.14)]">
                    <Icon name="add" size="md" />
                  </span>
                  <span className="text-[14px] font-bold text-jn-text">{t("添加签到账号")}</span>
                  <span className="max-w-[186px] whitespace-normal text-[11px] leading-relaxed text-jn-text-3">
                    {t("支持连接同一平台的多个独立账号，分别追踪每日积分、Credits 与礼包。")}
                  </span>
                  <span className="jn-coupon-btn-mint mt-1 inline-flex h-7 items-center gap-1 rounded-full px-3 text-[11px] font-semibold">
                    <Icon name="add" size="xs" />
                    {t("选择供应商连接")}
                  </span>
                </button>
              )}
            </div>
          )}

          {/* 下层通栏：签到与自动巡检日志舱（可折叠 + 4 档筛选） */}
          <Card className="gap-2.5 p-4">
            <div className="flex flex-wrap items-center gap-2">
              <Icon name="listChecks" size="sm" className="shrink-0 text-jn-primary" />
              <span className="text-[13.5px] font-bold text-jn-text">{t("签到与自动巡检日志")}</span>
              <Count>{filteredRecords.length}</Count>
              <Tabs
                style="segment"
                value={logFilter}
                onChange={setLogFilter}
                items={[
                  { key: "all" as const, label: t("全部") },
                  { key: "today" as const, label: t("今日入账") },
                  { key: "errors" as const, label: t("异常阻断") },
                  { key: "history" as const, label: t("历史记录") },
                ]}
              />
              <span className="min-w-0 flex-1" />
              <button
                type="button"
                onClick={() => setLogOpen((v) => !v)}
                className="jn-interactive inline-flex h-7 items-center gap-1 rounded-full bg-jn-well px-3 text-[11.5px] font-medium text-jn-text-2 hover:text-jn-text"
              >
                {logOpen ? t("收起日志") : t("展开日志")}
                <Icon name={logOpen ? "collapse" : "expand"} size="xs" />
              </button>
            </div>

            <Collapse open={logOpen}>
              {filteredRecords.length === 0 ? (
                <p className="py-5 text-center text-xs text-jn-text-3">
                  {records.length === 0 ? t("在任一礼券卡上点「立即签到盖章」或等待自动巡检后，记录会显示在这里。") : t("当前筛选下没有签到记录。")}
                </p>
              ) : (
                <ol className="flex max-h-60 flex-col gap-1.5 overflow-y-auto pt-1 pr-0.5">
                  {filteredRecords.map((record) => {
                    const entry = CHECKIN_EDITIONS.find((e) => e.platform === record.platform && e.edition === record.edition)
                    const claimed = record.outcome.state === "claimed"
                    const unauthorized = record.outcome.state === "unauthorized"
                    const isZcode = record.platform === "zcode"
                    const isAuto = record.source === "auto"
                    const pillTone: StatusTone = claimed ? "success" : isZcode ? "info" : unauthorized ? "warning" : "neutral"
                    const pillText = claimed
                      ? (isAuto ? t("自动签到") : t("手动盖章"))
                      : isZcode
                        ? t("礼包提醒")
                        : unauthorized
                          ? t("异常阻断")
                          : t(STATE_LABELS[record.outcome.state])
                    const isToday = record.created_ms >= todayMidnightMs
                    const timeStr = isToday
                      ? t("今天 {time}", { time: new Date(record.created_ms).toLocaleTimeString(intlLocale, { hour: "2-digit", minute: "2-digit" }) })
                      : new Date(record.created_ms).toLocaleString(intlLocale, { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" })
                    return (
                      <li
                        key={record.id}
                        className={cn(
                          "flex flex-wrap items-center gap-2.5 rounded-[12px] px-3 py-2 text-xs",
                          unauthorized ? "bg-jn-warning-soft/55" : claimed ? "bg-jn-primary-wash/55" : "bg-jn-well",
                        )}
                      >
                        <time dateTime={new Date(record.created_ms).toISOString()} className="min-w-[84px] shrink-0 font-mono text-[11px] text-jn-text-3">
                          {timeStr}
                        </time>
                        <StatusPill tone={pillTone}>{pillText}</StatusPill>
                        <span className="font-semibold text-jn-text">
                          {entry ? `${t(entry.name)} ${t(entry.region)}` : record.platform}
                        </span>
                        <span className="font-mono text-[11px] text-jn-text-3">
                          {hidden ? t("账号已隐藏") : record.name}
                        </span>
                        <span className="min-w-[160px] flex-1 truncate text-[11.5px] text-jn-text-2" title={translateDynamic(record.outcome.message)}>
                          {translateDynamic(record.outcome.message)}
                        </span>
                        {record.outcome.reward !== null ? (
                          <span className="tnum shrink-0 font-mono text-[11.5px] font-bold text-jn-primary-ink">
                            +{rewardLabel(record.outcome)}
                          </span>
                        ) : unauthorized ? (
                          <button
                            type="button"
                            onClick={() => openConnection(connectionProviderId({ platformId: record.platform, edition: record.edition }))}
                            className="shrink-0 font-semibold text-jn-warning hover:underline"
                          >
                            {t("重新登录 →")}
                          </button>
                        ) : null}
                      </li>
                    )
                  })}
                </ol>
              )}
            </Collapse>
          </Card>
        </>
      )}

      {visible && detailsAccount && (
        <CheckinAccountDetailsDialog
          open
          onOpenChange={(open) => { if (!open) setDetailsAccount(null) }}
          accountId={detailsAccount.account.id}
          statistics={detailsAccount.account.statistics}
          official={currentOutcome(detailsAccount.account).official_statistics}
          identityKey={detailsAccount.account.connection_status === "paused" ? null : detailsAccount.entry.manual ? detailsAccount.account.account_key : detailsAccount.account.account ?? null}
          active={active}
          showHistory={detailsAccount.entry.manual}
          accountLabel={checkinAccountLabel(detailsAccount.account, hidden)}
          providerLabel={`${t(detailsAccount.entry.name)} ${t(detailsAccount.entry.region)}`}
          statusMessage={
            detailsAccount.account.connection_status === "paused"
              ? t("已暂停查询，配置与历史保留。")
              : detailsAccount.account.checked_at === null
                ? t("还没有查询过签到状态")
                : translateDynamic(currentOutcome(detailsAccount.account).message)
          }
          removeDisabled={busy}
          onRemove={() => {
            const target = detailsAccount.account
            setDetailsAccount(null)
            removingAccountRef.current = target
            setRemovingAccount(target)
            setRemoveError(null)
          }}
        />
      )}

      {visible && connecting && (
        <div data-checkin-connect-dialog>
          <AccountConnectDialog
            platform={connecting}
            onClose={() => { connectingRef.current = null; setConnecting(null); if (pendingRefresh.current) void refresh() }}
            onSaved={() => { pendingRefresh.current = true }}
          />
        </div>
      )}
      {visible && choosingProvider && (
        <CheckinProviderDialog
          onClose={() => { choosingProviderRef.current = false; setChoosingProvider(false); if (pendingRefresh.current) void refresh() }}
          onPick={(provider) => { choosingProviderRef.current = false; setChoosingProvider(false); openConnection(provider) }}
        />
      )}
      {visible && removingAccount && (
        <CheckinRemoveAccountDialog
          account={checkinAccountLabel(removingAccount, hidden)}
          busy={removing}
          error={removeError}
          onClose={closeRemove}
          onConfirm={() => void removeAccount()}
        />
      )}
      {visible && batchTargets && (
        <BatchAccountDeleteDialog
          targets={batchTargets}
          hidden={hidden}
          onClose={closeBatch}
          onConfirm={removeSelected}
        />
      )}
    </section>
  )
}

/**
 * 单张竖版光泽礼券卡（融合 I-Fusion：三类机制诚实区分 + 左右撕票齿口 + 双圈圆章落印）。
 */
function CheckinCouponCard({
  item,
  autoGlobalEnabled,
  freshStamp,
  busy,
  hidden,
  selection,
  selectionDisabled,
  onConnect,
  onQuery,
  onClaim,
  onToggleAccountAuto,
  onOpenDetails,
  onRemove,
  onOpenZcodeClient,
}: {
  item: CouponItem
  autoGlobalEnabled: boolean
  freshStamp: boolean
  busy: boolean
  hidden: boolean
  selection: AccountSelection
  selectionDisabled: boolean
  onConnect: () => void
  onQuery: (account: CheckinAccount) => void
  onClaim: (account: CheckinAccount) => void
  onToggleAccountAuto: (account: CheckinAccount) => void
  onOpenDetails: (account: CheckinAccount) => void
  onRemove: (account: CheckinAccount) => void
  onOpenZcodeClient: () => void
}) {
  const { t, intlLocale, isEn } = useI18n()
  const { entry, account, pausedCount } = item
  const isZcode = entry.platform === "zcode"
  const outcome = account ? currentOutcome(account) : null
  const ready = outcome?.state === "ready"
  const claimed = outcome?.state === "claimed"
  const unauthorized = outcome?.state === "unauthorized"
  const accountPaused = account?.connection_status === "paused"
  const label = account ? checkinAccountLabel(account, hidden) : (pausedCount ? t("{count} 个账号已暂停", { count: pausedCount }) : t("尚未连接账号"))
  const accountAuto = account ? (account.auto_checkin ?? true) : false
  const autoSlot = entry.platform === "qoder" ? t("10:05 档") : t("00:05 档")

  const weekStat = account ? checkinPeriodDisplay(account.statistics, "week", outcome?.official_statistics) : null
  const monthStat = account ? checkinPeriodDisplay(account.statistics, "month", outcome?.official_statistics) : null
  const rawWeekDays = account?.statistics?.week.days ?? outcome?.official_statistics?.week?.days ?? 0
  const litDots = Math.max(0, Math.min(7, Number.isFinite(rawWeekDays) ? rawWeekDays : 0))

  const couponTone = unauthorized
    ? "warning"
    : isZcode
      ? "zcode"
      : !entry.manual
        ? (entry.platform === "workbuddy" ? "auto-active" : "inactive")
        : ready
          ? "ready"
          : entry.platform === "workbuddy"
            ? "claimed-teal"
            : "claimed"

  const checkedTimeText = account?.checked_at
    ? new Date(account.checked_at).toLocaleTimeString(intlLocale, { hour: "2-digit", minute: "2-digit" })
    : t("今日")

  const entryTitle = `${t(entry.name)} ${t(entry.region)}`
  const weekDaysText = isEn ? (weekStat?.days ?? "—") : (weekStat?.days?.replace(/\s+/g, "") ?? "—")
  const monthDaysText = isEn ? (monthStat?.days ?? "—") : (monthStat?.days?.replace(/\s+/g, "") ?? "—")
  const showOutcomeMessage = Boolean(
    account &&
      account.checked_at !== null &&
      outcome &&
      !ready &&
      !claimed &&
      !unauthorized &&
      outcome.message.trim(),
  )
  const descText = unauthorized
    ? t("凭证已过期，重登后恢复领取")
    : showOutcomeMessage && outcome
      ? translateDynamic(outcome.message)
      : t(entry.description)

  return (
    <article
      aria-label={entryTitle}
      data-checkin-edition={entry.id}
      data-checkin-account={account?.id}
      data-coupon-tone={couponTone}
      className={cn(
        "jn-coupon-card group relative flex h-[348px] min-w-0 flex-col justify-between overflow-hidden rounded-[22px] border-[1.5px] px-[15px] pt-[17px] pb-[14px]",
        selection.active && account && selection.selected.has(account.id) && "ring-2 ring-jn-primary ring-inset",
      )}
    >
      {/* 材质层：高光内框 + 票顶挂孔 + 右上珠光球 + 悬停移光 24° 主/副高光束 + 品牌柔雾水印 */}
      <span aria-hidden className="pointer-events-none absolute inset-[1px] rounded-[21px] border border-white/85 dark:border-white/12" />
      <span aria-hidden className="pointer-events-none absolute top-[7px] left-1/2 h-[4.5px] w-9 -translate-x-1/2 rounded-full border border-white/85 bg-black/[0.07] dark:border-white/12 dark:bg-white/12" />
      <span aria-hidden className="jn-coupon-orb pointer-events-none absolute -top-[56px] -right-[42px] h-[186px] w-[196px] rounded-full" />
      <span aria-hidden className="jn-coupon-glare jn-coupon-glare-main pointer-events-none absolute -top-[48px] left-[16px] h-[460px] w-[86px] rotate-[24deg]" />
      <span aria-hidden className="jn-coupon-glare jn-coupon-glare-sub pointer-events-none absolute -top-[48px] left-[120px] h-[460px] w-[22px] rotate-[24deg]" />
      <span
        aria-hidden
        className={cn(
          "pointer-events-none absolute right-[-8px] top-[116px] -rotate-[11deg] transition-transform duration-300 group-hover:scale-105",
          entry.platform === "qoder"
            ? "opacity-[0.07] blur-[1.5px]"
            : isZcode
              ? "opacity-[0.12] blur-[2px]"
              : "opacity-[0.15] blur-[9px]",
        )}
      >
        <PlatformLogo platform={entry.platform} size={120} />
      </span>

      {/* 1 · 礼券头部：瓷感图标 + 完整平台/版本标题 + 账号 + 自动签胶囊行（操作钮放右侧不挤标题） */}
      <div className="relative z-10 flex flex-col gap-2">
        <div className="flex items-start gap-2">
          {selection.active && account && (
            <Checkbox
              label={t("选择账号 {label}", { label })}
              checked={selection.selected.has(account.id)}
              disabled={selectionDisabled}
              onChange={() => selection.toggle(account.id)}
              className="mt-1"
            />
          )}
          <span className="grid size-8 shrink-0 place-items-center rounded-[10px] border border-white/90 bg-jn-surface shadow-[0_3px_10px_rgba(11,31,21,0.08)] dark:border-white/12">
            <PlatformLogo platform={entry.platform} size={18} />
          </span>
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            <div className="flex min-w-0 items-center gap-1.5">
              <span className="truncate text-[13.5px] leading-snug font-bold text-jn-text">{t(entry.name)}</span>
              <span className="shrink-0 rounded-full bg-jn-surface/85 px-1.5 py-[1px] text-[10px] font-medium text-jn-text-3 shadow-[0_1px_2px_rgba(11,31,21,0.04)]">
                {t(entry.region)}
              </span>
            </div>
            <span className="truncate font-mono text-[10.5px] text-jn-text-3" title={hidden ? undefined : label}>
              {label}
            </span>
          </div>
        </div>

        {/* 机制胶囊 + 右侧轻量详情/删除图标（不挤压首行标题） */}
        <div className="flex min-w-0 items-center justify-between gap-1.5">
          {isZcode ? (
            <span className="inline-flex min-w-0 items-center gap-1 truncate rounded-full border border-jn-info/25 bg-jn-info-soft/90 px-2 py-0.5 text-[10.5px] font-semibold text-jn-info">
              <Icon name="gift" size="xs" className="shrink-0" />
              <span className="truncate">{claimed ? t("本批礼包已领取") : ready || outcome?.state === "unsupported" ? t("新礼包 · 客户端领") : t("活动礼包检测")}</span>
            </span>
          ) : !entry.manual ? (
            <span className={cn(
              "inline-flex min-w-0 items-center gap-1 truncate rounded-full border px-2 py-0.5 text-[10.5px] font-semibold",
              entry.platform === "workbuddy"
                ? "border-jn-info/20 bg-jn-surface/85 text-jn-info"
                : "border-jn-line bg-jn-surface/80 text-jn-text-2",
            )}>
              <Icon name="spark" size="xs" className="shrink-0" />
              <span className="truncate">{entry.platform === "workbuddy" ? t("活跃任务自动结算") : t("官方未开放每日签到")}</span>
            </span>
          ) : account ? (
            unauthorized ? (
              <span className="inline-flex min-w-0 items-center gap-1 truncate rounded-full border border-jn-warning/35 bg-jn-warning-soft/90 px-2 py-0.5 text-[10.5px] font-semibold text-jn-warning">
                <Icon name="warning" size="xs" className="shrink-0" />
                <span className="truncate">{t("登录过期 · 自动签暂停")}</span>
              </span>
            ) : (
              <button
                type="button"
                disabled={busy}
                onClick={() => onToggleAccountAuto(account)}
                className={cn(
                  "jn-interactive inline-flex min-w-0 items-center gap-1 truncate rounded-full border px-2 py-0.5 text-[10.5px] font-semibold",
                  accountAuto && autoGlobalEnabled
                    ? "border-jn-primary/30 bg-jn-surface/88 text-jn-primary-ink"
                    : "border-jn-line bg-jn-surface/80 text-jn-text-3 hover:text-jn-text",
                )}
              >
                <Icon name={accountAuto ? "check" : "clock"} size="xs" className="shrink-0" />
                <span className="truncate">
                  {accountAuto
                    ? (autoGlobalEnabled ? t("自动签 · {slot}", { slot: autoSlot }) : t("待开自动总开关"))
                    : t("自动签：未开")}
                </span>
              </button>
            )
          ) : <span />}

          {account && !selection.active && (
            <div className="flex shrink-0 items-center gap-0.5">
              <button
                type="button"
                aria-label={t("查看详情 {label}", { label })}
                title={t("查看详情与统计")}
                onClick={() => onOpenDetails(account)}
                className="jn-interactive grid size-5.5 place-items-center rounded-[6px] bg-jn-surface/75 text-jn-text-3 hover:bg-jn-surface hover:text-jn-text"
              >
                <Icon name="fileText" size="xs" />
              </button>
              <button
                type="button"
                aria-label={t("删除账号 {label}", { label })}
                title={t("删除账号")}
                disabled={busy}
                onClick={() => onRemove(account)}
                className="jn-interactive grid size-5.5 place-items-center rounded-[6px] bg-jn-surface/75 text-jn-text-3 hover:bg-jn-danger-soft hover:text-jn-danger disabled:opacity-45"
              >
                <Icon name="delete" size="xs" />
              </button>
            </div>
          )}
        </div>
      </div>

      {/* 2 · 中部奖励主数字 + 右侧翡翠墨晕双圈圆章 / 可点击待盖章虚线靶圈 */}
      <div className="relative z-10 flex min-h-[92px] items-center justify-between gap-2 py-1">
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="text-[10.5px] text-jn-text-3">
            {!entry.manual
              ? (entry.platform === "workbuddy" ? t("奖励结算方式") : t("区域策略"))
              : isZcode
                ? t("本批活动额度")
                : claimed
                  ? t("今日已入账")
                  : t("今日可领奖励")}
          </span>
          <div className="flex items-baseline gap-1">
            {!entry.manual ? (
              <span className="text-[22px] leading-tight font-bold text-jn-text">
                {entry.platform === "workbuddy" ? t("自动入账") : t("无需签到")}
              </span>
            ) : account && outcome?.reward !== null && outcome?.reward !== undefined ? (
              <>
                <span className={cn(
                  "tnum font-mono text-[26px] leading-tight font-extrabold tracking-tight",
                  unauthorized ? "text-jn-text" : isZcode ? "text-jn-info" : "text-jn-primary-ink",
                )}>
                  {isZcode ? compactNumber(outcome.reward) : `+${compactNumber(outcome.reward)}`}
                </span>
                <span className="text-[11px] font-semibold text-jn-text-2">{translateDynamic(outcome.unit)}</span>
              </>
            ) : (
              <span className="font-mono text-[22px] leading-tight font-bold text-jn-text">
                {claimed ? t("已领取") : entry.platform === "qoder" ? "+Credits" : isZcode ? t("礼包额度") : t("+积分")}
              </span>
            )}
          </div>
          <span
            title={descText}
            className={cn(
              "line-clamp-2 text-[10.5px] leading-snug",
              unauthorized ? "font-medium text-jn-warning" : showOutcomeMessage ? "text-jn-text-2" : "text-jn-text-3",
            )}
          >
            {descText}
          </span>
        </div>

        {/* 双圈翡翠墨晕圆章 / 待盖章虚线靶圈（仅手动每日签到平台展示印章，ZCode 与免签不伪造盖章） */}
        {entry.manual && !isZcode && account && (
          claimed ? (
            <div className="relative flex size-[86px] shrink-0 items-center justify-center">
              <span aria-hidden className="jn-coupon-stamp-halo pointer-events-none absolute -inset-2.5 rounded-full" />
              <StampDrop fresh={freshStamp}>
                <div
                  aria-label={t("已签到圆章")}
                  className="jn-coupon-stamp grid size-[82px] rotate-[10deg] place-items-center rounded-full"
                >
                  <div className="flex size-[68px] flex-col items-center justify-center rounded-full border border-dashed border-jn-primary/70 text-center">
                    <span className="text-[11px] leading-none font-extrabold tracking-wide text-jn-primary-ink">{t("已签到")}</span>
                    <span className="mt-1 font-mono text-[9.5px] leading-none font-semibold text-jn-primary">{checkedTimeText}</span>
                  </div>
                </div>
              </StampDrop>
            </div>
          ) : ready ? (
            <button
              type="button"
              disabled={busy}
              onClick={() => onClaim(account)}
              title={t("点击立即签到盖章")}
              className="jn-interactive relative grid size-[80px] shrink-0 place-items-center rounded-full border-[1.5px] border-dashed border-jn-primary/45 bg-jn-surface/60 text-center hover:border-jn-primary hover:bg-jn-surface/85 disabled:opacity-50"
            >
              <span aria-hidden className="pointer-events-none absolute inset-[6px] rounded-full border border-jn-primary/20" />
              <span className="flex flex-col items-center gap-0.5">
                <Icon name="check" size="xs" className="text-jn-primary" />
                <span className="text-[10.5px] font-bold text-jn-primary-ink">{t("待盖章")}</span>
              </span>
            </button>
          ) : null
        )}
      </div>

      {/* 3 · 撕票齿口虚线 + 悬浮磨砂下联副券操作舱 */}
      <div className="relative z-10 flex flex-col gap-2.5">
        <div className="relative flex items-center">
          <span aria-hidden className="absolute -left-[22px] size-3.5 rounded-full border border-jn-line bg-jn-stage" />
          <div className="w-full border-t border-dashed border-black/12 dark:border-white/14" />
          <span aria-hidden className="absolute -right-[22px] size-3.5 rounded-full border border-jn-line bg-jn-stage" />
        </div>

        <div className="jn-coupon-cabin flex flex-col gap-2 rounded-[14px] p-2.5">
          {account && entry.manual && !isZcode ? (
            <div className="flex items-center justify-between gap-1.5 text-[10px]">
              <div className="flex shrink-0 items-center gap-[3px]" aria-label={t("本周已签 {days} 天", { days: litDots })}>
                {Array.from({ length: 7 }, (_, idx) => (
                  <span
                    key={idx}
                    className={cn(
                      "size-1.5 rounded-full",
                      idx < litDots ? (unauthorized ? "bg-jn-warning" : "bg-jn-primary") : "bg-jn-track",
                    )}
                  />
                ))}
              </div>
              <span className="truncate font-mono text-jn-text-3">
                {t("周 {week} · 月 {month}", { week: weekDaysText, month: monthDaysText })}
              </span>
            </div>
          ) : (
            <div className="flex items-center justify-between text-[10.5px] text-jn-text-3">
              <span>{account ? t("账号连接正常") : (pausedCount ? t("{count} 个账号已暂停", { count: pausedCount }) : t("连接后同步额度与记录"))}</span>
              {account && <span>{t("点右上角看额度")}</span>}
            </div>
          )}

          {/* 底部主操作钮（按状态还原画板 h3sqr 瓷感配色） */}
          {!account ? (
            <button
              type="button"
              disabled={busy || (!entry.manual && entry.platform === "trae")}
              onClick={onConnect}
              className={cn(
                "jn-interactive inline-flex h-[30px] w-full items-center justify-center gap-1 rounded-[9px] text-[11.5px] font-semibold disabled:opacity-50",
                !entry.manual && entry.platform === "trae" ? "jn-coupon-btn-porcelain" : "jn-coupon-btn-mint",
              )}
            >
              {!entry.manual && entry.platform === "trae" ? t("官方暂未开放") : t("+ 连接账号跟踪额度")}
            </button>
          ) : accountPaused ? (
            <button type="button" disabled className="jn-coupon-btn-porcelain inline-flex h-[30px] w-full items-center justify-center rounded-[9px] text-[11.5px] font-semibold opacity-60">
              {t("已暂停查询")}
            </button>
          ) : isZcode ? (
            <button
              type="button"
              disabled={busy}
              onClick={onOpenZcodeClient}
              className="jn-coupon-btn-zcode jn-interactive inline-flex h-[30px] w-full items-center justify-center gap-1 rounded-[9px] text-[11.5px] font-semibold disabled:opacity-50"
            >
              <Icon name="external" size="xs" />
              {t("去 ZCode 客户端领取")}
            </button>
          ) : !entry.manual ? (
            <button
              type="button"
              onClick={() => onOpenDetails(account)}
              className="jn-coupon-btn-porcelain jn-interactive inline-flex h-[30px] w-full items-center justify-center rounded-[9px] text-[11.5px] font-semibold"
            >
              {t("查看额度详情")}
            </button>
          ) : unauthorized ? (
            <button
              type="button"
              disabled={busy}
              onClick={onConnect}
              className="jn-coupon-btn-warning jn-interactive inline-flex h-[30px] w-full items-center justify-center gap-1 rounded-[9px] text-[11.5px] font-semibold disabled:opacity-50"
            >
              <Icon name="refresh" size="xs" />
              {t("重新登录恢复自动签")}
            </button>
          ) : ready ? (
            <button
              type="button"
              disabled={busy}
              onClick={() => onClaim(account)}
              className="jn-coupon-btn-ready jn-interactive inline-flex h-[30px] w-full items-center justify-center gap-1 rounded-[9px] text-[11.5px] font-bold disabled:opacity-50"
            >
              <Icon name="check" size="xs" />
              {t("立即签到盖章")}
            </button>
          ) : claimed ? (
            <button
              type="button"
              onClick={() => onOpenDetails(account)}
              className="jn-coupon-btn-porcelain jn-interactive inline-flex h-[30px] w-full items-center justify-center rounded-[9px] text-[11.5px] font-semibold"
            >
              {t("查看当期记录")}
            </button>
          ) : (
            <button
              type="button"
              disabled={busy}
              onClick={() => onQuery(account)}
              className="jn-coupon-btn-mint jn-interactive inline-flex h-[30px] w-full items-center justify-center gap-1 rounded-[9px] text-[11.5px] font-semibold disabled:opacity-50"
            >
              <Icon name="refresh" size="xs" />
              {outcome ? t(STATE_LABELS[outcome.state]) : t("查询签到状态")}
            </button>
          )}
        </div>
      </div>
    </article>
  )
}
