import { isLocalOrLanUrl } from "@/components/settings/privacyMasking"
import { useToast } from "@/components/ui/Toast"
import { useLatestGate } from "@/hooks/useLatestGate"
import { useI18n } from "@/i18n"
import { Icon } from "@/icons"
import { isTauri,listenEvent } from "@/lib/api"
import { EVENTS } from "@/lib/events"
import { canLiveFetchModels, gatewayApi, type CatalogModelDto, type GroupMemberDto, type SourceUsageDto, type VendorPoolDto, type WiringStatusDto } from "@/lib/gatewayApi"
import { pageSnapshotsApi, type ProvidersRoutingSnapshotDto } from "@/lib/pageSnapshotsApi"
import { SNAPSHOT_CACHE_KEYS } from "@/lib/pagePrefetch"
import { queryCache } from "@/lib/queryCache"
import { connectionProviderEntry } from "@/lib/providerCatalog"
import { providersApi } from "@/lib/providersApi"
import { cn } from "@/lib/utils"
import type { Connection } from "@/types"
import { Button,Switch } from "@/ui"
import { useCallback,useEffect,useMemo,useState } from "react"

function canLiveFetchAccount(account: Connection): boolean {
  return canLiveFetchModels(account.platformId, account.kind)
}

export interface RoutingIndex {
  modelsBySlug: Map<string, string[]>
  labelsBySlug: Map<string, Map<string, string>>
  groupsBySlug: Map<string, { slug: string; position: number }[]>
  poolsBySlug: Map<string, VendorPoolDto>
  defaultConnection: string | null
  wiring: WiringStatusDto[]
  usage: SourceUsageDto[]
  reload: () => void
}

let lastProvidersRouting: ProvidersRoutingSnapshotDto | null = null

/** 模型池目录、厂商池与模型组合索引；账号卡与编辑弹窗共用一份（单次 Rust WAL 快照 + 跨切页缓存）。 */
export function useRoutingIndex(): RoutingIndex {
  const warm = lastProvidersRouting ?? queryCache.get<ProvidersRoutingSnapshotDto>(SNAPSHOT_CACHE_KEYS.providers)
  const [catalog, setCatalog] = useState<CatalogModelDto[]>(() => warm?.catalog ?? [])
  const [groups, setGroups] = useState<{ slug: string; members: GroupMemberDto[] }[]>(() => warm?.groups ?? [])
  const [pools, setPools] = useState<VendorPoolDto[]>(() => warm?.pools ?? [])
  const [defaultConnection, setDefault] = useState<string | null>(() => warm?.status.default_connection ?? null)
  const [wiring, setWiring] = useState<WiringStatusDto[]>(() => warm?.status.wiring ?? [])
  const [usage, setUsage] = useState<SourceUsageDto[]>(() => warm?.usage ?? [])
  const gate = useLatestGate()
  const reload = useCallback(() => {
    if (!isTauri) return
    const isLatest = gate.begin()
    void pageSnapshotsApi
      .providersRouting()
      .then((snap) => {
        if (!isLatest()) return
        lastProvidersRouting = snap
        queryCache.set(SNAPSHOT_CACHE_KEYS.providers, snap)
        setCatalog(snap.catalog)
        setGroups(snap.groups)
        setPools(snap.pools)
        setDefault(snap.status.default_connection)
        setWiring(snap.status.wiring)
        setUsage(snap.usage)
      })
      .catch(() => {
        const take = <T,>(apply: (value: T) => void) => (value: T) => { if (isLatest()) apply(value) }
        void gatewayApi.catalog().then(take(setCatalog)).catch(() => { if (isLatest()) setCatalog([]) })
        void gatewayApi.groupList().then(take(setGroups)).catch(() => { if (isLatest()) setGroups([]) })
        void gatewayApi.pools().then(take(setPools)).catch(() => { if (isLatest()) setPools([]) })
        void gatewayApi.status().then(take((status) => { setDefault(status.default_connection); setWiring(status.wiring) })).catch(() => undefined)
        void gatewayApi.sourceUsage().then(take(setUsage)).catch(() => { if (isLatest()) setUsage([]) })
      })
  }, [gate])
  useEffect(() => { reload() }, [reload])
  useEffect(() => {
    let disposed = false
    const offs: Array<() => void> = []
    const keep = (off: () => void) => { if (disposed) off(); else offs.push(off) }
    void listenEvent(EVENTS.GATEWAY_CATALOG_CHANGED, reload).then(keep)
    void listenEvent(EVENTS.CONNECTIONS_CHANGED, reload).then(keep)
    void listenEvent(EVENTS.GATEWAY_WIRING_CHANGED, reload).then(keep)
    return () => { disposed = true; offs.forEach((off) => off()) }
  }, [reload])

  const { modelsBySlug, labelsBySlug, groupsBySlug, poolsBySlug } = useMemo(() => {
    const nextModelsBySlug = new Map<string, string[]>()
    const nextLabelsBySlug = new Map<string, Map<string, string>>()
    for (const model of catalog) {
      if (!model.slug) continue
      let list = nextModelsBySlug.get(model.slug)
      if (!list) {
        list = []
        nextModelsBySlug.set(model.slug, list)
      }
      list.push(model.model)
      if (model.label) {
        let labels = nextLabelsBySlug.get(model.slug)
        if (!labels) {
          labels = new Map<string, string>()
          nextLabelsBySlug.set(model.slug, labels)
        }
        labels.set(model.model, model.label)
      }
    }
    const nextGroupsBySlug = new Map<string, { slug: string; position: number }[]>()
    for (const group of groups) {
      group.members.forEach((member, index) => {
        let list = nextGroupsBySlug.get(member.slug)
        if (!list) {
          list = []
          nextGroupsBySlug.set(member.slug, list)
        }
        if (!list.some((item) => item.slug === group.slug)) list.push({ slug: group.slug, position: index + 1 })
      })
    }
    const nextPoolsBySlug = new Map<string, VendorPoolDto>()
    for (const pool of pools) {
      nextPoolsBySlug.set(pool.pool_slug, pool)
    }
    return {
      modelsBySlug: nextModelsBySlug,
      labelsBySlug: nextLabelsBySlug,
      groupsBySlug: nextGroupsBySlug,
      poolsBySlug: nextPoolsBySlug,
    }
  }, [catalog, groups, pools])
  return { modelsBySlug, labelsBySlug, groupsBySlug, poolsBySlug, defaultConnection, wiring, usage, reload }
}

function useServeToggle(account: Connection, onChanged: () => void, hasModels: () => boolean) {
  const { t } = useI18n()
  const toast = useToast()
  const [busy, setBusy] = useState(false)
  const toggle = async () => {
    if (!isTauri || busy) return
    setBusy(true)
    const turningOn = !account.serve_enabled
    try {
      await gatewayApi.setServe(account.id, turningOn)
      toast.success(turningOn ? t("已把 {name} 加入模型池", { name: account.baseName }) : t("已把 {name} 移出模型池", { name: account.baseName }))
      onChanged()
      const alreadyHasModels = hasModels()
      if (turningOn && canLiveFetchAccount(account) && (!alreadyHasModels || account.platformId === "codex")) {
        try {
          await gatewayApi.refreshModels(account.id)
          onChanged()
        } catch (error) {
          if (!alreadyHasModels) {
            toast.danger(t("模型清单还没拉到"), t("{error}。可在模型池中点「刷新模型」重试", { error: String(error) }))
          }
        }
      }
    } catch (error) {
      toast.danger(t("操作失败"), String(error))
    } finally {
      setBusy(false)
    }
  }
  return { busy, toggle }
}

/** ZCode 竖卡背面紧凑双通道切换（S-04 背面③：自动 / Start / Coding） */
export function ZcodeChannelRow({
  account,
  compact = false,
  onChanged,
}: {
  account: Connection
  compact?: boolean
  onChanged: () => void
}) {
  const { t } = useI18n()
  const toast = useToast()
  const [busy, setBusy] = useState(false)
  const current = account.startChannel ?? "auto"
  const setChannel = async (channel: "auto" | "start-plan" | "coding-plan") => {
    if (!isTauri || busy || channel === current) return
    setBusy(true)
    try {
      await providersApi.setZcodeChannel(account.id, channel)
      toast.success(channel === "auto" ? t("订阅通道已切回自动") : channel === "start-plan" ? t("已锁定 Start Plan 通道") : t("已锁定 Coding Plan 通道"))
      onChanged()
    } catch (error) {
      toast.danger(t("切换失败"), String(error))
    } finally {
      setBusy(false)
    }
  }
  const choices = compact
    ? ([["auto", t("自动")], ["start-plan", "Start"], ["coding-plan", "Coding"]] as const)
    : ([["auto", t("自动")], ["start-plan", "Start Plan"], ["coding-plan", "Coding Plan"]] as const)
  return (
    <div
      className={cn(
        "flex shrink-0 items-center gap-1.5 rounded-[9px] border border-jn-line bg-jn-surface",
        compact ? "px-2 py-1" : "px-2.5 py-2",
      )}
      data-channel-row
    >
      <span className={cn("shrink-0 text-jn-text-3", compact ? "text-[10px]" : "text-[11px]")}>{t("通道")}</span>
      <div className="ml-auto flex items-center gap-0.5">
        {choices.map(([channel, label]) => (
          <button
            key={channel}
            type="button"
            disabled={busy || !isTauri}
            aria-pressed={current === channel}
            onClick={() => void setChannel(channel)}
            className={cn(
              "rounded-[6px] px-1.5 py-0.5 outline-none transition-colors focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-jn-focus disabled:opacity-50",
              compact ? "text-[10px]" : "text-[11px]",
              current === channel ? "bg-jn-primary-soft font-bold text-jn-primary-ink" : "text-jn-text-3 hover:bg-jn-well hover:text-jn-text",
            )}
          >
            {label}
          </button>
        ))}
      </div>
    </div>
  )
}

/** S-04 3D 竖卡背面底部的紧凑「参与模型池」开关条 */
export function RoutingCardRow({
  account,
  index,
  readOnly,
  onChanged,
  onOpenPool,
}: {
  account: Connection
  index: RoutingIndex
  readOnly?: boolean
  onChanged: () => void
  onOpenPool?: (poolSlug: string | null) => void
}) {
  const { t } = useI18n()
  const poolKey = account.poolSlug ?? account.slug ?? ""
  const pool = poolKey ? index.poolsBySlug.get(poolKey) ?? null : null
  const modelsCount = pool
    ? pool.models.filter((m) => m.enabled).length
    : (poolKey ? index.modelsBySlug.get(poolKey)?.length ?? 0 : 0)
  const peerCount = pool?.channels.length ?? (account.serve_enabled ? 1 : 0)
  const vendorTitle = connectionProviderEntry(account).name.replace(/\s*(Code|CLI|国内版|国际版|CN|Global)$/i, "") /* i18n-ignore */
  const { busy, toggle } = useServeToggle(account, () => { index.reload(); onChanged() }, () => modelsCount > 0)

  const label = !account.serve_enabled
    ? t("参与模型池")
    : peerCount > 1
      ? account.kind === "api"
        ? t("{vendor} {count} Key 轮替 →", { vendor: vendorTitle, count: peerCount })
        : t("{vendor} {count} 号轮替 →", { vendor: vendorTitle, count: peerCount })
      : t("已加入 {vendor} 模型池 →", { vendor: vendorTitle })

  return (
    <div
      className={cn(
        "flex h-[34px] shrink-0 items-center gap-1.5 rounded-[11px] border px-2.5",
        account.serve_enabled
          ? "border-jn-mint-2 bg-jn-primary-wash"
          : "border-jn-line bg-jn-well",
      )}
      data-routing-row
    >
      <Icon name="layers" size="xs" className={cn("shrink-0", account.serve_enabled ? "text-jn-primary" : "text-jn-text-3")} />
      {account.serve_enabled && onOpenPool ? (
        <button
          type="button"
          onClick={() => onOpenPool(poolKey || null)}
          className="min-w-0 flex-1 truncate text-left text-[10.5px] font-semibold text-jn-primary-ink hover:underline"
        >
          {label}
        </button>
      ) : (
        <span className={cn("min-w-0 flex-1 truncate text-[10.5px] font-semibold", account.serve_enabled ? "text-jn-primary-ink" : "text-jn-text-3")}>
          {label}
        </span>
      )}
      <Switch
        size="sm"
        checked={account.serve_enabled}
        disabled={busy || Boolean(readOnly) || !isTauri}
        label={account.serve_enabled ? t("移出模型池") : t("加入模型池")}
        onChange={() => void toggle()}
      />
    </div>
  )
}

/** S-06 ① 编辑连接弹窗内的极简模型池条（去掉前缀改名与权重配置，保留一键开关与直达模型池） */
export function RoutingEditSection({
  account,
  onChanged,
  onOpenPool,
}: {
  account: Connection
  onChanged: () => void
  onOpenPool?: (poolSlug: string | null) => void
}) {
  const { t } = useI18n()
  const toast = useToast()
  const index = useRoutingIndex()
  const [fetchingModels, setFetchingModels] = useState(false)
  const poolKey = account.poolSlug ?? account.slug ?? ""
  const pool = poolKey ? index.poolsBySlug.get(poolKey) ?? null : null
  const enabledModels = pool ? pool.models.filter((m) => m.enabled).length : (poolKey ? index.modelsBySlug.get(poolKey)?.length ?? 0 : 0)
  const totalModels = pool ? pool.models.length : enabledModels
  const othersCount = Math.max(0, (pool?.channels.length ?? 1) - 1)
  const vendorTitle = connectionProviderEntry(account).name
  const canFetch = canLiveFetchAccount(account)
  const { busy, toggle } = useServeToggle(account, () => { index.reload(); onChanged() }, () => totalModels > 0)
  const [unredactedBusy, setUnredactedBusy] = useState(false)
  const canSkipRedaction = account.kind === "api" && isLocalOrLanUrl(account.baseUrl)

  const toggleUnredacted = async (next: boolean) => {
    if (!isTauri || unredactedBusy) return
    setUnredactedBusy(true)
    try {
      await providersApi.connectionUnredactedSet(account.id, next)
      toast.success(
        next ? t("已对该本地供应商关闭脱敏") : t("已恢复对该供应商脱敏"),
        next ? t("发往该本机/局域网地址的请求将保留原文") : t("发往该地址的请求将按隐私设置脱敏"),
      )
      onChanged()
    } catch (error) {
      toast.danger(t("更新免脱敏设置失败"), String(error))
    } finally {
      setUnredactedBusy(false)
    }
  }

  const handleFetchModels = async () => {
    if (!isTauri || fetchingModels) return
    setFetchingModels(true)
    try {
      const models = await gatewayApi.refreshModels(account.id)
      index.reload()
      onChanged()
      toast.success(t("已拉取 {count} 个上游模型", { count: models.length }))
    } catch (error) {
      toast.danger(t("拉取上游模型失败"), String(error))
    } finally {
      setFetchingModels(false)
    }
  }

  const summary = !account.serve_enabled
    ? t("开启后自动并入同厂商模型池参与轮替兜底")
    : othersCount > 0
      ? account.kind === "api"
        ? t("已与另外 {others} 把 {vendor} Key 自动轮替 · 开启 {enabled}/{total} 个模型", { others: othersCount, vendor: vendorTitle, enabled: enabledModels, total: totalModels })
        : t("已与另外 {others} 个 {vendor} 账号自动轮替 · 开启 {enabled}/{total} 个模型", { others: othersCount, vendor: vendorTitle, enabled: enabledModels, total: totalModels })
      : t("已加入 {vendor} 模型池 · 开启 {enabled}/{total} 个模型", { vendor: vendorTitle, enabled: enabledModels, total: totalModels })

  return (
    <>
    <section
      className={cn(
        "flex flex-col gap-2 rounded-[16px] border p-3.5",
        account.serve_enabled ? "border-jn-primary-soft bg-jn-primary-wash" : "border-jn-line bg-jn-well",
      )}
      aria-label={t("参与模型池")}
    >
      <div className="flex items-center gap-2">
        <Icon name="layers" size="sm" className={account.serve_enabled ? "text-jn-primary" : "text-jn-text-3"} />
        <span className="min-w-0 flex-1 text-[13px] font-bold text-jn-text">{t("参与模型池")}</span>
        <Switch
          size="sm"
          checked={account.serve_enabled}
          disabled={busy || !isTauri}
          label={account.serve_enabled ? t("移出模型池") : t("加入模型池")}
          onChange={() => void toggle()}
        />
      </div>
      <div className="flex flex-wrap items-center justify-between gap-2 text-[11.5px]">
        <span className="min-w-0 flex-1 text-jn-text-2">{summary}</span>
        <div className="flex shrink-0 items-center gap-2">
          {canFetch && (
            <Button
              kind="ghost"
              size="sm"
              icon="refresh"
              loading={fetchingModels}
              disabled={busy || !isTauri}
              onClick={() => void handleFetchModels()}
            >
              {t("拉取上游模型")}
            </Button>
          )}
          {onOpenPool && (
            <button
              type="button"
              onClick={() => onOpenPool(poolKey || null)}
              className="shrink-0 font-bold text-jn-primary-ink hover:underline"
            >
              {t("去模型池管理 →")}
            </button>
          )}
        </div>
      </div>
    </section>
    {canSkipRedaction && (
      <section
        className={cn(
          "flex flex-col gap-1.5 rounded-[16px] border p-3.5",
          account.unredacted ? "border-jn-primary-soft bg-jn-primary-wash" : "border-jn-line bg-jn-well",
        )}
        aria-label={t("本机或局域网请求不脱敏")}
      >
        <div className="flex items-center gap-2">
          <Icon name="shield" size="sm" className={account.unredacted ? "text-jn-primary" : "text-jn-text-3"} />
          <span className="min-w-0 flex-1 text-[13px] font-bold text-jn-text">{t("请求不脱敏（本地 / 局域网）")}</span>
          <Switch
            size="sm"
            checked={Boolean(account.unredacted)}
            disabled={unredactedBusy || !isTauri}
            label={t("本地地址请求不脱敏")}
            onChange={(next) => void toggleUnredacted(next)}
          />
        </div>
        <p className="text-[11.5px] leading-relaxed text-jn-text-2">
          {t("仅限运行在本机或内网的模型（如 Ollama / LM Studio）；若该地址是会转发到外部厂商的本地代理，请保持关闭。")}
        </p>
      </section>
    )}
    </>
  )
}
