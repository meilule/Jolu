import { useI18n,type t as translateFn } from "@/i18n"
import { isTauri,listenEvent,type Candidate,type ConnectionDto } from "@/lib/api"
import { EVENTS } from "@/lib/events"
import { createLatestGate } from "@/lib/latestGate"
import { providersApi } from "@/lib/providersApi"
import { queryCache } from "@/lib/queryCache"
import type { ApiProtocol,Connection,ConnectionKind,PlatformId } from "@/types"
import { useMemo,useSyncExternalStore } from "react"

/**
 * 连接管理（§6.3）
 *
 * 连接只有官方订阅（auth）与 API Key（api）两种；本地会话记录是统计来源，
 * 不在此列。凭证原值永不进入前端——后端只给 masked。
 */

/** 「更新」按钮只剩忙碌态；结果文案交给主面板的 Toast 播报，按钮不再自己闪一下再复位 */
export type FetchState = "idle" | "loading"

/** 一次「更新」的结局，调用方据此决定弹什么 */
export type FetchOutcome =
  | { kind: "updated" }
  | { kind: "same" }
  | { kind: "notfound"; message: string }
  | { kind: "mismatch"; message: string }
  | { kind: "error"; message: string }

interface ConnectionsSnapshot {
  rawDtos: ConnectionDto[]
  candidates: Candidate[]
  loading: boolean
  candidateLoading: boolean
  live: boolean
  error: string | null
  fetchState: Record<string, FetchState>
  scanned: string[]
}

function toConnection(d: ConnectionDto, t: typeof translateFn): Connection {
  return {
    id: d.id,
    edition: d.edition ?? null,
    accountEmail: d.account_email ?? null,
    platformId: d.platform as PlatformId,
    kind: d.kind as ConnectionKind,
    // API 连接把脱敏标识并进名称，便于区分同平台多个 Key
    name: d.kind === "api" && d.masked ? `${d.name} · ${d.masked}` : d.name,
    baseName: d.name,
    label: d.kind === "api" ? "API Key" : d.label,
    masked: d.masked,
    status: d.status,
    lastSyncText: d.last_sync_text ?? t("从未同步"),
    baseUrl: d.base_url,
    model: d.model,
    effort: d.effort,
    context1m: d.context_1m,
    protocol: d.protocol ?? null,
    supportedProtocols: d.supported_protocols,
    protocolUrls: d.protocol_urls,
    serve_enabled: d.serve_enabled ?? false,
    slug: d.slug ?? null,
    poolSlug: d.pool_slug ?? d.slug ?? null,
    poolRank: d.pool_rank ?? 0,
    autoCheckin: d.auto_checkin ?? true,
    unredacted: d.unredacted ?? false,
    startChannel: d.start_channel ?? null,
    billingMode: d.billing_mode ?? "auto",
    priceMultiplier: d.price_multiplier ?? 1,
    budgetDailyUsd: d.budget_daily_usd ?? null,
    budgetMonthlyUsd: d.budget_monthly_usd ?? null,
    budgetAction: d.budget_action ?? "alert",
    hasQuotaExtras: d.has_quota_extras ?? false,
    quotaExtrasHint: d.quota_extras_hint ?? null,
  }
}

const initialCached = queryCache.get<ConnectionDto[]>("connection-dtos")
let initialized = initialCached !== null
const loadGate = createLatestGate()
const listeners = new Set<() => void>()

let snapshot: ConnectionsSnapshot = {
  rawDtos: initialCached ?? [],
  candidates: [],
  loading: isTauri && !initialized,
  candidateLoading: false,
  live: false,
  error: null,
  fetchState: {},
  scanned: [],
}

let started = false
let stopScheduled = false
let listenGen = 0
let unlisten: (() => void) | undefined
let candidatesInFlight: Promise<void> | null = null

function updateSnapshot(updater: (prev: ConnectionsSnapshot) => ConnectionsSnapshot): void {
  const next = updater(snapshot)
  if (next === snapshot) return
  snapshot = next
  listeners.forEach((listener) => listener())
}

function getSnapshot(): ConnectionsSnapshot {
  return snapshot
}

// 挂载、连接变化事件、操作后都会调 reload：只认最新一次的结果（见 lib/latestGate.ts）
async function reload(): Promise<void> {
  if (!isTauri) return
  const isLatest = loadGate.begin()
  if (!initialized && !snapshot.loading) {
    updateSnapshot((prev) => (prev.loading ? prev : { ...prev, loading: true }))
  }
  try {
    const list = await providersApi.listConnections()
    if (!isLatest()) return
    queryCache.set("connection-dtos", list)
    initialized = true
    updateSnapshot((prev) => ({
      ...prev,
      rawDtos: list,
      live: true,
      error: null,
      loading: false,
    }))
  } catch (reason) {
    if (!isLatest()) return
    updateSnapshot((prev) => ({
      ...prev,
      live: false,
      error: String(reason),
      loading: false,
    }))
  }
}

async function refreshCandidates(): Promise<void> {
  if (!isTauri) return
  if (candidatesInFlight) return candidatesInFlight
  updateSnapshot((prev) => ({ ...prev, candidateLoading: true }))
  candidatesInFlight = (async () => {
    try {
      const candidates = await providersApi.discoverConnections()
      updateSnapshot((prev) => ({ ...prev, candidates }))
    } finally {
      candidatesInFlight = null
      updateSnapshot((prev) => ({ ...prev, candidateLoading: false }))
    }
  })()
  return candidatesInFlight
}

function start(): void {
  if (started) return
  started = true
  const gen = ++listenGen
  if (!isTauri) return
  void listenEvent(EVENTS.CONNECTIONS_CHANGED, () => {
    if (started && gen === listenGen) void reload()
  })
    .then((un) => {
      if (!started || gen !== listenGen) {
        un()
        return
      }
      unlisten = un
      // 先订阅再读取，避免错过数据库启动完成时的恢复通知。
      void reload()
    })
    .catch((reason) => {
      if (!started || gen !== listenGen) return
      updateSnapshot((prev) => ({ ...prev, error: String(reason), loading: false }))
    })
}

function stop(): void {
  if (!started) return
  started = false
  listenGen++
  loadGate.invalidate()
  const off = unlisten
  unlisten = undefined
  off?.()
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  stopScheduled = false
  start()
  return () => {
    listeners.delete(listener)
    if (listeners.size === 0 && !stopScheduled) {
      stopScheduled = true
      queueMicrotask(() => {
        if (stopScheduled && listeners.size === 0) {
          stopScheduled = false
          stop()
        }
      })
    }
  }
}

/** 行内「更新」：重读本机配置刷新已有连接的 Key 与地址。失败不破坏现有连接 */
async function fetchCreds(id: string): Promise<FetchOutcome> {
  updateSnapshot((prev) => ({ ...prev, fetchState: { ...prev.fetchState, [id]: "loading" } }))
  try {
    const r = await providersApi.fetchCredentials(id)
    updateSnapshot((prev) => ({ ...prev, scanned: r.scanned }))
    if (r.ok) {
      await reload()
      return r.changed ? { kind: "updated" } : { kind: "same" }
    }
    // 后端把「本机配置指向别的服务」和「压根没找到」都塞在 message 里，按关键词分流
    return r.message.includes(/* i18n-ignore */ "不同")
      ? { kind: "mismatch", message: r.message }
      : { kind: "notfound", message: r.message }
  } catch (reason) {
    return { kind: "error", message: String(reason) }
  } finally {
    updateSnapshot((prev) => ({ ...prev, fetchState: { ...prev.fetchState, [id]: "idle" } }))
  }
}

async function add(input: {
  service?: string | null
  protocol?: ApiProtocol | null
  supported_protocols?: ApiProtocol[] | null
  protocol_urls?: Partial<Record<ApiProtocol, string>> | null
  edition?: string | null
  platform: string
  kind: "auth" | "api"
  name: string
  secret?: string | null
  base_url?: string | null
  /** 手动添加的可选默认参数（画布 18） */
  model?: string | null
  effort?: string | null
  context_1m?: boolean | null
  serve?: boolean
  models?: string[] | null
}) {
  await providersApi.addConnection(input)
  await reload()
}

/** 移除只断开连接，历史统计保留 */
async function remove(id: string) {
  await providersApi.removeConnection(id)
  await reload()
}

async function replaceApiKey(id: string, secret: string, syncDirect?: boolean | null): Promise<string[]> {
  const synced = await providersApi.replaceApiKey(id, secret, syncDirect)
  await reload()
  return synced
}

/** 改名只动显示名称；后端会同步刷新灵动岛的名称快照 */
async function rename(id: string, name: string) {
  await providersApi.renameConnection(id, name)
  await reload()
}

async function setPaused(id: string, paused: boolean) {
  await providersApi.setConnectionPaused(id, paused)
  await reload()
}

async function readLocal(platform: string, kind: "auth" | "api", name?: string, edition?: string, serve?: boolean) {
  const summary = await providersApi.readLocalConnections(platform, kind, name, edition, serve)
  await reload()
  return summary
}

export function useConnections() {
  const { t } = useI18n()
  const snap = useSyncExternalStore(subscribe, getSnapshot, getSnapshot)
  const connections = useMemo(() => snap.rawDtos.map((d) => toConnection(d, t)), [snap.rawDtos, t])

  return {
    readLocal,
    setPaused,
    connections,
    candidates: snap.candidates,
    loading: snap.loading,
    candidateLoading: snap.candidateLoading,
    live: snap.live,
    error: snap.error,
    reload,
    refreshCandidates,
    fetchState: snap.fetchState,
    scanned: snap.scanned,
    fetchCreds,
    add,
    remove,
    replaceApiKey,
    rename,
  }
}
