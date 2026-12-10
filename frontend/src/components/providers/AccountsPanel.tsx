import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react"
import * as Menu from "@radix-ui/react-dropdown-menu"
import { AlertTriangle, Blocks, Check, ChevronDown, CircleAlert, EyeClosed, Globe, KeyRound, LoaderCircle, Mail, Pencil, Plus, RefreshCw, ScanEye, Search, Ticket, Trash2 } from "lucide-react"
import { api, isTauri, type QuotaWindowDto } from "@/lib/api"
import { gatewayApi } from "@/lib/gatewayApi"
import { cn } from "@/lib/utils"
import { t, translateDynamic, useI18n } from "@/i18n"
import { CardFlip, SlideIndicator, useGlidePill } from "@/motion"
import {
  PROVIDERS, canStartVerify, connectionLogoId, connectionProviderEntry, connectionProviderId, editSaveState,
  fallsBackToManualModel, modelBusyAfter, modelFetchErrorText, protocolLabel, providerEntry, quotaExtrasKindForUrl,
  requestGate, validateConnectionName, type ModelBusy, type ProviderId,
} from "@/lib/providerCatalog"
import {
  accountQueries, filterAccounts, formatMoney, formatResetAt, formatSyncedAt, quotaTitle, quotaValue,
  redactAccountMessage, resetCreditsText, subscriptionDisplay,
} from "@/lib/accountDisplay"
import { accountCardPolicy, quotaBreakdown } from "@/lib/accountCardPolicy"
import { isPlanWindowKey } from "@/lib/providers/registry"
import { remainingPercent } from "@/lib/quota"
import { removeAccountWithReplacement, removeAccounts } from "@/lib/accountActions"
import { useConnections } from "@/hooks/useConnections"
import { useAccountSelection } from "@/hooks/useAccountSelection"
import { useSettings } from "@/hooks/useSettings"
import { useBalance, useQuota, type BalanceResult, type QuotaResult } from "@/hooks/useQuota"
import { SelectField } from "@/components/ui/SelectField"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { JoluButton } from "@/components/ui/JoluButton"
import { ModelPicker } from "@/components/providers/ConnectDialog"
import { ZcodeBucketQuota } from "@/components/providers/ZcodeBucketQuota"
import { QuotaPartDetails, QuotaPartList, RecentActivityList } from "@/components/providers/QuotaPartList"
import { AccountBatchToolbar, BatchAccountDeleteDialog, type BatchAccountTarget } from "@/components/providers/AccountBatchControls"
import { Tip } from "@/components/ui/Tip"
import { useToast } from "@/components/ui/Toast"
import { Icon } from "@/icons"
import { Button as UiButton, Checkbox as UiCheckbox, Dialog as UiDialog, StatusPill, type StatusTone } from "@/ui"
import type { Connection, ConnectionKind, PlatformId } from "@/types"
import { RoutingCardRow, RoutingEditSection, ZcodeChannelRow, useRoutingIndex, type RoutingIndex } from "./RoutingBlock"
import { BillingEditSection, parseBillingMultiplier, type BillingMode } from "./BillingEditSection"
import { QuotaExtrasSection } from "./QuotaExtrasSection"

const PrivacyContext = createContext(false)
const PRIVACY_KEY = "jolu.accounts.hide-sensitive"

function PrivacyMosaic({ label, length }: { label: string; length: number }) {
  const { t } = useI18n()
  return <span role="img" aria-label={t("{label}已隐藏", { label })} className="privacy-mosaic" style={{ width: `${Math.min(26, Math.max(8, length))}ch` }} />
}

function SensitiveValue({ value, label, icon: IconComp = Mail, compact = false }: { value: string | null | undefined; label: string; icon?: typeof Mail; compact?: boolean }) {
  const { t } = useI18n()
  const hidden = useContext(PrivacyContext)
  return (
    <span className={cn("flex min-w-0 shrink-0 items-center gap-2 rounded-md bg-jn-surface px-2 text-[12px] text-jn-text-3", compact ? "h-5" : "h-7")}>
      <IconComp aria-hidden className="size-3.5 shrink-0" />
      {hidden && value ? <PrivacyMosaic label={label} length={value.length} /> : <span className="min-w-0 truncate" title={value || undefined}>{value || t("{label}未获取", { label })}</span>}
    </span>
  )
}

function displayName(account: Connection, hidden: boolean) {
  return hidden && (account.baseName.includes("@") || (Boolean(account.accountEmail) && account.baseName.includes(account.accountEmail!))) ? t("账号") : account.baseName
}

function billingSummaryText(account: Connection): string {
  const mode = account.billingMode ?? "auto"
  if (mode === "free") return t("免费计 $0")
  const mult = account.priceMultiplier ?? 1
  const multStr = `${Number(mult.toFixed(2))}x`
  const modeStr = mode === "api" ? t("实付") : mode === "subscription" ? t("等价") : t("自动")
  return `${multStr} ${modeStr}`
}

function badgeToneFor(logoId: string, platformId: string, unauthorized: boolean): string {
  if (unauthorized) return "danger"
  if (logoId === "claude" || platformId === "claude") return "claude"
  if (logoId === "codex" || platformId === "codex") return "codex"
  if (logoId === "gemini" || platformId === "gemini") return "gemini"
  if (logoId === "zcode" || platformId === "zcode") return "zcode"
  if (logoId === "deepseek" || platformId === "deepseek") return "deepseek"
  if (logoId === "workbuddy" || logoId === "qoder" || logoId === "trae" || logoId === "croli" || platformId === "workbuddy" || platformId === "qoder" || platformId === "trae" || platformId === "croli") return "jade"
  if (logoId === "kimi" || logoId === "grok" || platformId === "kimi" || platformId === "grok") return "silver"
  return "violet"
}

const CLI_PLATFORMS: readonly PlatformId[] = ["claude", "codex"]

type PoolFilter = "all" | "serving" | "unpooled"
type Conn = ReturnType<typeof useConnections>

/**
 * S-04 账号管理（3D 竖版光泽工牌卡 + 4 类背面档案全覆盖）与 S-06 批量入池 / 编辑 / 删除影响提示。
 */
export function AccountsPanel({
  conn,
  onConnect,
  onOpenPool,
  target,
  onTargetHandled,
}: {
  conn: Conn
  onConnect: (platform: ProviderId) => void
  onOpenPool?: (poolSlug: string | null) => void
  target?: { connectionId: string | null; providerId?: ProviderId | null; nonce: number } | null
  onTargetHandled?: () => void
}) {
  const { t } = useI18n()
  const [hidden, setHidden] = useState(() => {
    try { return localStorage.getItem(PRIVACY_KEY) === "true" } catch { return false }
  })
  const togglePrivacy = () => {
    setHidden((value) => {
      const next = !value
      try { localStorage.setItem(PRIVACY_KEY, String(next)) } catch { /* ignore */ }
      return next
    })
    if (!hidden) setQuery("")
  }

  const toast = useToast()
  const cfg = useSettings()
  const [platform, setPlatform] = useState<ProviderId | null>(target?.providerId ?? null)
  const [kind, setKind] = useState<ConnectionKind | null>(null)
  const [poolFilter, setPoolFilter] = useState<PoolFilter>("all")
  const [query, setQuery] = useState("")
  const [current, setCurrent] = useState<string[]>([])
  const [flippedIds, setFlippedIds] = useState<Set<string>>(() => new Set())
  const [removing, setRemoving] = useState<Connection | null>(null)
  const [promoting, setPromoting] = useState<Connection | null>(null)
  const [editing, setEditing] = useState<Connection | null>(null)
  const routing = useRoutingIndex()

  const [batchTargets, setBatchTargets] = useState<BatchAccountTarget[] | null>(null)
  const [batchBusy, setBatchBusy] = useState(false)
  const batchRunning = useRef(false)
  const gridRef = useRef<HTMLDivElement>(null)
  const handledTarget = useRef<number | null>(null)
  const [locatedId, setLocatedId] = useState<string | null>(null)

  useEffect(() => {
    gridRef.current?.scrollTo({ top: 0 })
  }, [platform, query, kind, poolFilter])

  useEffect(() => {
    if (!isTauri) return
    let stopped = false
    void api.currentConnections().then((ids) => { if (!stopped) setCurrent(ids) }).catch(() => { if (!stopped) setCurrent([]) })
    return () => { stopped = true }
  }, [conn.connections])

  const accounts = conn.connections
  const baseFiltered = useMemo(() => filterAccounts(accounts, platform, query, kind), [accounts, platform, query, kind])
  const inPoolCount = useMemo(() => baseFiltered.filter((a) => a.serve_enabled).length, [baseFiltered])
  const outPoolCount = baseFiltered.length - inPoolCount
  const visible = useMemo(() => {
    if (poolFilter === "serving") return baseFiltered.filter((a) => a.serve_enabled)
    if (poolFilter === "unpooled") return baseFiltered.filter((a) => !a.serve_enabled)
    return baseFiltered
  }, [baseFiltered, poolFilter])

  const selection = useAccountSelection(visible)

  const handleBatchServe = async (enabled: boolean) => {
    if (!isTauri || batchRunning.current || selection.selectedIds.length === 0) return
    batchRunning.current = true
    setBatchBusy(true)
    try {
      const results = await gatewayApi.setServeMany(selection.selectedIds, enabled)
      const okCount = results.filter((r) => r.ok).length
      const failCount = results.length - okCount
      if (failCount === 0) {
        toast.success(enabled ? t("已将 {count} 个账号加入模型池", { count: okCount }) : t("已将 {count} 个账号移出模型池", { count: okCount }))
      } else {
        const firstErr = results.find((r) => !r.ok)?.error ?? t("部分账号不支持")
        toast.warn(t("已处理 {ok} 个，{fail} 个未变更", { ok: okCount, fail: failCount }), firstErr)
      }
      selection.exit()
      routing.reload()
      await conn.reload()
    } catch (err) {
      toast.danger(t("批量操作失败"), String(err))
    } finally {
      batchRunning.current = false
      setBatchBusy(false)
    }
  }

  const batchToolbar = (
    <AccountBatchToolbar
      selection={selection}
      total={visible.length}
      disabled={batchBusy || conn.loading || Boolean(conn.error) || Boolean(removing) || Boolean(promoting) || Boolean(editing)}
      onBatchServe={(enabled) => void handleBatchServe(enabled)}
      onDelete={() => {
        if (batchRunning.current) return
        setBatchTargets(visible.filter((account) => selection.selected.has(account.id)).map((account) => ({
          id: account.id,
          label: account.baseName,
          provider: connectionProviderEntry(account).name,
          current: current.includes(account.id),
        })))
      }}
    />
  )

  const currentCount = accounts.filter((a) => current.includes(a.id)).length

  useEffect(() => {
    if (!target || handledTarget.current === target.nonce) return
    if (target.providerId !== undefined && !target.connectionId) {
      setPlatform(target.providerId ?? null)
      setKind(null)
      setPoolFilter("all")
      setQuery("")
      handledTarget.current = target.nonce
      onTargetHandled?.()
      return
    }
    if (target.connectionId) {
      setPlatform(null)
      setKind(null)
      setPoolFilter("all")
      setQuery("")
    }
  }, [target, onTargetHandled])

  useEffect(() => {
    if (!target?.connectionId || handledTarget.current === target.nonce || conn.loading || conn.error || platform || kind || query || poolFilter !== "all") return
    if (!accounts.some((account) => account.id === target.connectionId)) {
      handledTarget.current = target.nonce
      toast.warn(t("该账号已不存在"), t("账号可能已被删除，请在账号管理中检查"))
      onTargetHandled?.()
      return
    }
    const element = [...(gridRef.current?.querySelectorAll<HTMLElement>("[data-account-id]") ?? [])].find((card) => card.dataset.accountId === target.connectionId)
    if (!element) return
    element.scrollIntoView({ block: "nearest", behavior: cfg.settings.reduce_motion ? "auto" : "smooth" })
    setLocatedId(target.connectionId)
    setFlippedIds((prev) => new Set(prev).add(target.connectionId!))
    handledTarget.current = target.nonce
    onTargetHandled?.()
  }, [target, conn.loading, conn.error, accounts, platform, kind, query, poolFilter, toast, onTargetHandled, cfg.settings.reduce_motion])

  useEffect(() => {
    if (!locatedId) return
    const timer = window.setTimeout(() => setLocatedId(null), 4000)
    return () => window.clearTimeout(timer)
  }, [locatedId])

  const setFlipped = (id: string, next: boolean) => {
    setFlippedIds((prev) => {
      const copy = new Set(prev)
      if (next) copy.add(id)
      else copy.delete(id)
      return copy
    })
  }

  if (!conn.loading && !conn.error && !accounts.length && !batchTargets) {
    return (
      <>
        <Header total={0} current={0} onAdd={() => onConnect("claude")} hidden={hidden} onTogglePrivacy={togglePrivacy} />
        <EmptyState
          title={t("还没有账号")}
          desc={t("添加账号后，账号的额度、余额与模型池状态会显示在这里。")}
          action={<JoluButton variant="primary" onClick={() => onConnect("claude")}><Plus aria-hidden className="text-jn-on-primary" />{t("添加账号")}</JoluButton>}
        />
      </>
    )
  }

  return (
    <PrivacyContext.Provider value={hidden}>
      <div className="@container flex min-h-0 flex-1 flex-col gap-3" data-account-panel>
        <Header
          total={accounts.length}
          current={currentCount}
          flippedCount={flippedIds.size}
          onCollapseAll={() => setFlippedIds(new Set())}
          onAdd={() => onConnect(platform ?? "claude")}
          hidden={hidden}
          onTogglePrivacy={togglePrivacy}
          addDisabled={selection.active || batchBusy}
          disabled={batchBusy}
          batchControl={!selection.active ? batchToolbar : undefined}
        />
        {selection.active && batchToolbar}

        {/* S-04 筛选条：单行呈现搜索 + 类型分段 + 供应商下拉 + 右侧「全部 / 已入池 / 未入池」 */}
        <fieldset disabled={batchBusy} className="flex shrink-0 flex-wrap items-center gap-2">
          <label className="flex h-9 w-[204px] items-center gap-2 rounded-full border-[1.5px] border-transparent bg-jn-surface px-3.5 shadow-jn-surface focus-within:border-jn-primary">
            <Search aria-hidden className="size-3.5 shrink-0 text-jn-text-3" />
            <input
              type={hidden ? "password" : "text"}
              autoComplete="off"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder={t("搜索用户名、邮箱、连接名称")}
              aria-label={t("搜索账号")}
              className="min-w-0 flex-1 bg-transparent text-xs text-jn-text outline-none placeholder:text-jn-text-3"
            />
          </label>
          <KindSegment kind={kind} onChange={setKind} />
          <ProviderFilter accounts={accounts.filter((account) => !kind || account.kind === kind)} value={platform} onChange={setPlatform} />
          <span className="min-w-0 flex-1" />
          <PoolFilterSegment value={poolFilter} inPool={inPoolCount} outPool={outPoolCount} onChange={setPoolFilter} />
        </fieldset>

        {conn.error && (
          <div role="alert" className="flex items-center justify-between gap-3 rounded-[14px] bg-jn-danger-soft px-4 py-2.5 text-xs text-jn-danger">
            <span>{t("账号列表读取失败：{error}", { error: hidden ? redactAccountMessage(conn.error) : conn.error })}</span>
            <UiButton size="sm" kind="danger" disabled={batchBusy} onClick={() => void conn.reload()}>{t("重新读取")}</UiButton>
          </div>
        )}
        {conn.loading && !accounts.length && <p role="status" className="text-xs text-jn-text-3">{t("正在读取账号…")}</p>}

        {visible.length ? (
          <div className="relative min-h-0 flex-1">
            <div
              ref={gridRef}
              role="list"
              aria-label={t("账号列表")}
              data-account-grid
              className="absolute inset-0 grid content-start gap-3.5 overflow-y-auto px-1 pt-1 pb-5 grid-cols-1 @[480px]:grid-cols-2 @[720px]:grid-cols-3 @[940px]:grid-cols-4 @[1240px]:grid-cols-5 @[1500px]:grid-cols-6"
              style={{ scrollbarGutter: "stable" }}
            >
              {visible.map((account, index) => (
                <AccountFlipCard
                  key={account.id}
                  account={account}
                  current={current.includes(account.id)}
                  located={locatedId === account.id}
                  flipped={!selection.active && flippedIds.has(account.id)}
                  onFlip={(next) => setFlipped(account.id, next)}
                  selecting={selection.active}
                  selected={selection.selected.has(account.id)}
                  disabled={batchBusy}
                  selectionLabel={hidden ? t("选择账号 {index}", { index: index + 1 }) : t("选择账号 {name}", { name: account.baseName })}
                  onToggle={() => { if (!batchRunning.current) selection.toggle(account.id) }}
                  onRemove={() => setRemoving(account)}
                  onPromote={() => setPromoting(account)}
                  onEdit={() => setEditing(account)}
                  onReauth={() => onConnect(connectionProviderId(account) ?? "claude")}
                  onOpenPool={onOpenPool}
                  routing={routing}
                  onRoutingChanged={() => { routing.reload(); void conn.reload() }}
                  onResume={() => {
                    void conn.setPaused(account.id, false)
                      .then(() => toast.success(t("已恢复 {name} 的查询", { name: account.baseName })))
                      .catch((reason) => toast.danger(t("恢复查询失败"), String(reason)))
                  }}
                />
              ))}
            </div>
          </div>
        ) : accounts.length > 0 && (
          <EmptyState
            title={t("没有找到匹配的账号")}
            desc={t("切换账号类型、入池状态、供应商，或清除搜索条件。")}
            action={
              <>
                <UiButton kind="ghost" size="sm" disabled={batchBusy} onClick={() => { setQuery(""); setPlatform(null); setKind(null); setPoolFilter("all") }}>{t("清除筛选")}</UiButton>
                <UiButton kind="soft" size="sm" icon="add" disabled={selection.active || batchBusy} onClick={() => onConnect(platform ?? "claude")}>{t("添加账号")}</UiButton>
              </>
            }
          />
        )}

        <p className="flex shrink-0 items-center justify-between gap-3 text-[11px] text-jn-text-3">
          <span>{t("点击任意账号卡 3D 翻转查看额度明细、模型池开关与操作；仅显示供应商实际提供的信息。")}</span>
          <span className="shrink-0">{visible.length > 8 ? t("共 {count} 个 · 滚轮查看更多", { count: visible.length }) : t("共 {count} 个", { count: visible.length })}</span>
        </p>

        {batchTargets && (
          <BatchAccountDeleteDialog
            targets={batchTargets}
            hidden={hidden}
            onClose={() => { if (!batchRunning.current) setBatchTargets(null) }}
            onConfirm={async (ids) => {
              if (batchRunning.current) throw new Error(t("正在删除账号，请稍候"))
              const allowed = new Set(batchTargets.map((account) => account.id))
              if (ids.some((id) => !allowed.has(id))) throw new Error(t("删除目标已变化，请关闭确认后重新选择"))
              batchRunning.current = true
              setBatchBusy(true)
              try {
                const result = await removeAccounts(ids, api.removeConnection)
                selection.discard(result.deletedIds)
                routing.reload()
                await conn.reload()
                return result
              } finally {
                batchRunning.current = false
                setBatchBusy(false)
              }
            }}
          />
        )}

        {removing && (
          <RemoveDialog
            account={removing}
            current={current.includes(removing.id)}
            alternatives={accounts.filter((a) => connectionProviderId(removing) !== null && connectionProviderId(a) === connectionProviderId(removing) && a.id !== removing.id)}
            poolRemainingCount={
              removing.serve_enabled
                ? accounts.filter((a) => a.id !== removing.id && a.serve_enabled && (a.poolSlug ?? a.slug) === (removing.poolSlug ?? removing.slug)).length
                : null
            }
            islandUsers={islandUsers(removing.id, cfg.settings)}
            onClose={() => setRemoving(null)}
            onConfirm={async (replacement) => {
              await removeAccountWithReplacement(removing.id, replacement, { enable: api.enableConnection, remove: conn.remove })
              toast.success(t("已删除 {name}", { name: removing.baseName }), replacement ? t("已切换到替代账号；历史统计保留") : t("配置与凭据已移除，历史统计保留"))
              setRemoving(null)
              routing.reload()
              await conn.reload()
            }}
          />
        )}

        {promoting && (
          <PromoteDialog
            account={promoting}
            onClose={() => setPromoting(null)}
            onConfirm={async () => {
              const note = await api.enableConnection(promoting.id)
              toast.success(t("已将「{name}」设为当前账号", { name: promoting.baseName }), note)
              setPromoting(null)
              await conn.reload()
            }}
          />
        )}

        {editing && (
          <EditDialog
            account={accounts.find((a) => a.id === editing.id) ?? editing}
            routing={
              <RoutingEditSection
                account={accounts.find((a) => a.id === editing.id) ?? editing}
                onChanged={() => { routing.reload(); void conn.reload() }}
                onOpenPool={onOpenPool ? (slug) => { setEditing(null); onOpenPool(slug) } : undefined}
              />
            }
            onBillingOverridesChanged={() => void conn.reload()}
            others={accounts.filter((a) => a.id !== editing.id)}
            onClose={() => setEditing(null)}
            onSave={async (name, secret, model, billing) => {
              const baseChanged = name !== editing.baseName || Boolean(secret)
              if (secret && model) {
                await api.updateConnection({ id: editing.id, name, base_url: editing.baseUrl, secret, model, effort: editing.effort, context_1m: editing.context1m })
              } else {
                if (name !== editing.baseName) await conn.rename(editing.id, name)
                if (secret) await conn.replaceApiKey(editing.id, secret)
              }
              if (billing) {
                await api.connectionUpdateBilling(editing.id, billing.mode, billing.multiplier)
              }
              if (baseChanged || billing) {
                await conn.reload()
              }
              const detail = secret
                ? (model ? t("密钥与默认模型已更新") : t("密钥已更换并通过验证"))
                : billing
                  ? t("计费规则已同步更新，费用统计将按新规则重算")
                  : undefined
              toast.success(t("已保存 {name}", { name }), detail)
              setEditing(null)
            }}
          />
        )}
      </div>
    </PrivacyContext.Provider>
  )
}

function islandUsers(id: string, settings: ReturnType<typeof useSettings>["settings"]): string[] {
  const users: string[] = []
  if (settings.island_connection_id === id) users.push(t("灵动岛本体"))
  settings.island_clones.forEach((clone, index) => { if (clone.connection_id === id) users.push(t("灵动岛分身 {index}", { index: index + 1 })) })
  return users
}

function Header({
  total,
  current,
  flippedCount = 0,
  onCollapseAll,
  onAdd,
  hidden,
  onTogglePrivacy,
  batchControl,
  addDisabled = false,
  disabled = false,
}: {
  total: number
  current: number
  flippedCount?: number
  onCollapseAll?: () => void
  onAdd: () => void
  hidden: boolean
  onTogglePrivacy: () => void
  batchControl?: ReactNode
  addDisabled?: boolean
  disabled?: boolean
}) {
  const { t } = useI18n()
  return (
    <div className="flex min-h-9 shrink-0 flex-wrap items-center justify-between gap-3">
      <div className="flex flex-wrap items-baseline gap-2.5">
        <span className="text-[15px] font-bold text-jn-text">{t("账号管理", undefined, "accounts")}</span>
        <span className="text-xs text-jn-text-3">
          {flippedCount > 0
            ? t("{total} 个账号 · {current} 个当前使用 · 已翻开 {flippedCount} 张背面档案", { total, current, flippedCount })
            : t("{total} 个账号 · {current} 个当前使用", { total, current })}
        </span>
        {flippedCount > 1 && onCollapseAll && (
          <button type="button" onClick={onCollapseAll} className="text-xs font-semibold text-jn-primary-ink hover:underline">
            {t("全部翻回封面")}
          </button>
        )}
      </div>
      <div className="flex items-center gap-2">
        {batchControl}
        <JoluButton size="sm" variant="outline" disabled={disabled} aria-pressed={hidden} onClick={onTogglePrivacy}>
          {hidden ? <ScanEye aria-hidden strokeWidth={1.6} /> : <EyeClosed aria-hidden strokeWidth={1.6} />}
          {hidden ? t("显示敏感信息") : t("隐藏敏感信息")}
        </JoluButton>
        <JoluButton size="sm" variant="primary" disabled={disabled || addDisabled} onClick={onAdd}>
          <Plus aria-hidden className="text-jn-on-primary" />{t("添加账号")}
        </JoluButton>
      </div>
    </div>
  )
}

function KindSegment({ kind, onChange }: { kind: "auth" | "api" | null; onChange: (next: "auth" | "api" | null) => void }) {
  const { t } = useI18n()
  const hoverGlide = useGlidePill({
    selector: "button",
    background: "color-mix(in oklab, var(--jn-surface) 65%, transparent)",
    skipActive: true,
  })
  return (
    <div ref={hoverGlide} role="group" aria-label={t("账号类型")} className="relative inline-flex h-9 items-center gap-0.5 rounded-full bg-jn-well p-1">
      {([
        [null, t("全部类型")],
        ["auth", t("官方订阅", undefined, "accounts")],
        ["api", t("第三方 API Key")],
      ] as const).map(([value, label]) => {
        const active = kind === value
        return (
          <button
            key={value ?? "all"}
            type="button"
            aria-pressed={active}
            onClick={() => onChange(value)}
            className={cn(
              "jn-interactive jn-no-press relative isolate inline-flex h-7 items-center rounded-full px-3 text-xs font-semibold outline-none",
              active ? "text-jn-text" : "text-jn-text-2 hover:text-jn-text",
            )}
          >
            {active && <SlideIndicator layoutId="accounts-kind-seg" radius={9999} className="-z-10 bg-jn-surface shadow-jn-surface" />}
            {label}
          </button>
        )
      })}
    </div>
  )
}

/** S-04 入池状态筛选栏（全部 / 已入池 / 未入池） */
function PoolFilterSegment({
  value,
  inPool,
  outPool,
  onChange,
}: {
  value: PoolFilter
  inPool: number
  outPool: number
  onChange: (next: PoolFilter) => void
}) {
  const { t } = useI18n()
  return (
    <div role="group" aria-label={t("模型池状态")} className="relative inline-flex h-9 items-center gap-0.5 rounded-full bg-jn-well p-1">
      {([
        ["all", t("全部")],
        ["serving", t("已入池 {count}", { count: inPool })],
        ["unpooled", t("未入池 {count}", { count: outPool })],
      ] as const).map(([key, label]) => {
        const active = value === key
        return (
          <button
            key={key}
            type="button"
            aria-pressed={active}
            onClick={() => onChange(key)}
            className={cn(
              "jn-interactive jn-no-press relative isolate inline-flex h-7 items-center rounded-full px-2.5 text-xs font-semibold outline-none",
              active ? "text-jn-text" : "text-jn-text-2 hover:text-jn-text",
            )}
          >
            {active && <SlideIndicator layoutId="accounts-pool-seg" radius={9999} className="-z-10 bg-jn-surface shadow-jn-surface" />}
            {label}
          </button>
        )
      })}
    </div>
  )
}

function ProviderFilter({ accounts, value, onChange }: { accounts: readonly Connection[]; value: ProviderId | null; onChange: (platform: ProviderId | null) => void }) {
  const { t } = useI18n()
  const count = (id: ProviderId) => accounts.filter((a) => connectionProviderId(a) === id).length
  const item = (key: string, label: string, selected: boolean, onSelect: () => void, platform?: ProviderId) => (
    <Menu.Item
      key={key}
      onSelect={onSelect}
      className={cn(
        "flex h-9 min-w-0 cursor-pointer select-none items-center gap-2 rounded-[10px] border px-2.5 text-xs outline-none",
        selected ? "border-jn-primary bg-jn-primary-wash font-semibold text-jn-primary-ink" : "border-jn-line text-jn-text data-[highlighted]:bg-jn-well",
      )}
    >
      <span aria-hidden className="grid size-4 shrink-0 place-items-center">{platform ? <PlatformLogo platform={platform} size={16} /> : <Blocks className="size-4" />}</span>
      <span className="min-w-0 truncate" title={label}>{label}</span>
    </Menu.Item>
  )
  return (
    <Menu.Root modal={false}>
      <Menu.Trigger
        className={cn(
          "jn-interactive flex h-9 items-center gap-1.5 rounded-full border px-3.5 text-xs font-semibold outline-none data-[state=open]:bg-jn-well",
          value !== null ? "border-jn-primary bg-jn-primary-soft text-jn-primary-ink" : "border-jn-line bg-jn-surface text-jn-text-2 hover:bg-jn-well hover:text-jn-text",
        )}
      >
        {value !== null
          ? <span aria-hidden className="grid size-4 shrink-0 place-items-center"><PlatformLogo platform={value} size={16} /></span>
          : <Blocks aria-hidden className="size-3.5 shrink-0 text-jn-text-3" />}
        {value !== null ? t(providerEntry(value).name) : t("全部供应商")}
        <ChevronDown aria-hidden className="jn-chevron size-3.5 text-jn-text-3" />
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content align="start" sideOffset={6} collisionPadding={12} style={{ maxHeight: "var(--radix-dropdown-menu-content-available-height)" }} className="jn-popover z-[140] grid w-[528px] max-w-[calc(100vw-24px)] grid-cols-3 gap-2 overflow-y-auto rounded-[18px] border border-jn-line bg-jn-surface p-3 shadow-jn-surface">
          {item("all", t("全部供应商 · {count}", { count: accounts.length }), value === null, () => onChange(null))}
          {PROVIDERS.map((entry) => item(entry.id, t("{name} · {count}", { name: t(entry.name), count: count(entry.id) }), value === entry.id, () => onChange(entry.id), entry.id))}
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  )
}

function EmptyState({ title, desc, action }: { title: string; desc: string; action: ReactNode }) {
  return (
    <div className="flex flex-col items-start gap-3 rounded-jn-card border border-jn-line bg-jn-surface p-6 shadow-jn-surface">
      <span className="text-base font-semibold text-jn-text">{title}</span>
      <span className="text-xs text-jn-text-3">{desc}</span>
      <div className="flex gap-2.5">{action}</div>
    </div>
  )
}

/**
 * B-CardFlip + S-04 竖版长方形光泽 3D 翻面卡（固定高 340px，正反等高原地翻转）。
 */
function AccountFlipCard({
  account,
  current,
  located,
  flipped,
  onFlip,
  selecting = false,
  selected = false,
  disabled = false,
  selectionLabel,
  onToggle,
  onRemove,
  onPromote,
  onEdit,
  onReauth,
  onOpenPool,
  onResume,
  routing,
  onRoutingChanged,
}: {
  account: Connection
  routing: RoutingIndex
  onRoutingChanged: () => void
  current: boolean
  located?: boolean
  flipped: boolean
  onFlip: (next: boolean) => void
  selecting?: boolean
  selected?: boolean
  disabled?: boolean
  selectionLabel?: string
  onToggle?: () => void
  onRemove: () => void
  onPromote: () => void
  onEdit: () => void
  onReauth: () => void
  onOpenPool?: (poolSlug: string | null) => void
  onResume: () => void
}) {
  const { t } = useI18n()
  const hidden = useContext(PrivacyContext)
  const [detailsOpen, setDetailsOpen] = useState(false)
  const entry = connectionProviderEntry(account)
  const paused = account.status === "paused"
  const canPromote = !current && CLI_PLATFORMS.includes(account.platformId) && !account.id.startsWith("browser:")
  const queries = accountQueries(account)
  const quota = useQuota(queries.quota)
  const balance = useBalance(queries.balance)
  const policy = accountCardPolicy(account, quota.state, balance.state)
  const isApi = account.kind === "api"
  const email = account.accountEmail ?? (quota.state?.state === "ok" ? quota.state.account?.email : null)
  const hostText = useMemo(() => {
    if (!account.baseUrl) return null
    try { return new URL(account.baseUrl).host } catch { return account.baseUrl }
  }, [account.baseUrl])

  const unauthorized =
    account.status === "expired" ||
    account.status === "invalid" ||
    quota.state?.state === "unauthorized" ||
    balance.state?.state === "unauthorized"

  const refresh = !queries.quota && !queries.balance ? null : {
    ...(policy.showQuota ? quota : balance),
    loading: quota.loading || balance.loading,
    stale: quota.stale || balance.stale,
    refresh: async () => { await Promise.all([queries.quota && quota.refresh(), queries.balance && balance.refresh()]) },
  }

  const extrasKind = isApi ? quotaExtrasKindForUrl(account.baseUrl) : null
  const needsExtrasSetup = Boolean(extrasKind && !account.hasQuotaExtras)
  const showBalanceSection =
    isApi &&
    !policy.showQuota &&
    (policy.showBalance || (balance.loading && !quota.loading && quota.state?.state === "unsupported"))

  const emptyReason =
    isApi && balance.state && balance.state.state !== "ok" && balance.state.state !== "unsupported"
      ? balance.state.reason
      : quota.state && quota.state.state !== "ok"
        ? quota.state.reason
        : balance.state && balance.state.state !== "ok"
          ? balance.state.reason
          : t("供应商未返回可展示的额度或余额")

  const name = displayName(account, hidden)
  const logoId = connectionLogoId(account)
  const poolKey = account.poolSlug ?? account.slug ?? ""
  const poolPeers = poolKey ? (routing.poolsBySlug.get(poolKey)?.channels.length ?? 1) : 1

  const statusTone: StatusTone = paused
    ? "neutral"
    : unauthorized
      ? "danger"
      : current
        ? "success"
        : "info"
  const statusText = paused
    ? t("已暂停")
    : unauthorized
      ? t("认证失效")
      : current
        ? t("当前使用")
        : isApi
          ? t("已连接")
          : t("正常", undefined, "accountStatus")

  const subscription = subscriptionDisplay(quota.state?.state === "ok" ? quota.state.account : null)
  const hasBuckets = account.platformId === "zcode" && policy.windows.some((w) => !isPlanWindowKey(w.key))
  const breakdown = quotaBreakdown(policy.windows, quota.state?.state === "ok" ? quota.state.account?.amount_ranges : null)
  const recentActivity = quota.state?.state === "ok" ? quota.state.account?.recent_activity ?? [] : []
  const firstWin = policy.windows[0] ?? null
  const secondWin = policy.windows[1] ?? null
  const firstRemaining = firstWin && typeof firstWin.used_percent === "number" && Number.isFinite(firstWin.used_percent)
    ? remainingPercent(firstWin.used_percent)
    : null

  const badgeTone = badgeToneFor(logoId, account.platformId, unauthorized)

  const frontFace = (
    <div
      data-badge-tone={badgeTone}
      data-badge-current={current && !unauthorized ? "true" : undefined}
      onClick={() => {
        if (selecting) onToggle?.()
        else onFlip(true)
      }}
      className={cn(
        "jn-badge-front group relative flex h-[340px] w-full cursor-pointer select-none flex-col justify-between overflow-hidden rounded-[22px] border-[1.5px] px-[15px] pt-4 pb-[14px]",
        located && "ring-2 ring-jn-primary ring-inset",
      )}
    >
      {/* 1 · 1px 高光内框 */}
      <span aria-hidden className="pointer-events-none absolute inset-[1px] rounded-[21px] border border-white/65 dark:border-white/10" />
      {/* 2 · 工牌挂孔暗纹 */}
      <span aria-hidden className="pointer-events-none absolute top-[7px] left-1/2 h-[4.5px] w-9 -translate-x-1/2 rounded-full bg-jn-text/10" />
      {/* 3 · 右上珠光球 */}
      <span aria-hidden className="jn-badge-orb pointer-events-none absolute -top-[58px] -right-[42px] h-[180px] w-[190px] rounded-full" />
      {/* 4 · Glare 双道 24° 斜向高光带 */}
      <span aria-hidden className="jn-badge-glare-main pointer-events-none absolute -top-[44px] left-[18px] h-[430px] w-[82px] rotate-[24deg]" />
      <span aria-hidden className="jn-badge-glare-sub pointer-events-none absolute -top-[44px] left-[118px] h-[430px] w-[20px] rotate-[24deg]" />
      {/* 5 · 双层 -12° 品牌大水印（柔雾 + 锐廓） */}
      <span aria-hidden className="pointer-events-none absolute top-[92px] -right-[14px] -rotate-[12deg] opacity-[0.20] blur-[12px] transition-transform duration-300 group-hover:scale-105">
        <PlatformLogo platform={logoId} size={146} />
      </span>
      <span aria-hidden className="pointer-events-none absolute top-[98px] -right-[8px] -rotate-[12deg] opacity-[0.14] blur-[0.8px] transition-transform duration-300 group-hover:scale-105">
        <PlatformLogo platform={logoId} size={132} />
      </span>

      {/* 正面顶栏：状态胶囊 + 翻面按钮 */}
      <div className="relative z-10 flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          {selecting && (
            <span onClick={(e) => e.stopPropagation()}>
              <UiCheckbox aria-label={selectionLabel ?? t("选择账号")} checked={selected} disabled={disabled} onChange={() => onToggle?.()} />
            </span>
          )}
          <StatusPill tone={statusTone}>{statusText}</StatusPill>
        </div>
        {!selecting && (
          <button
            type="button"
            aria-label={t("翻转 {name} 查看背面详情", { name: account.baseName })}
            onClick={(e) => { e.stopPropagation(); onFlip(true) }}
            className="jn-interactive inline-flex h-6 items-center gap-1 rounded-full border border-white/80 bg-white/85 px-2.5 text-[10.5px] font-semibold text-jn-text-2 shadow-[0_1px_4px_rgba(11,31,21,0.06)] backdrop-blur-xs hover:bg-white hover:text-jn-text dark:border-white/10 dark:bg-jn-surface/85 dark:hover:bg-jn-surface"
          >
            <Icon name="refresh" size="xs" />
            {t("翻面")}
          </button>
        )}
      </div>

      {/* 正面中区：浮雕白底品牌图标 + 套餐标 + 账号名 + 轻池标 */}
      <div className="relative z-10 flex flex-col gap-2 pt-2">
        <div className="flex items-center justify-between gap-2">
          <span className="grid size-11 shrink-0 place-items-center rounded-[14px] border border-white/90 bg-white/92 shadow-[0_4px_12px_rgba(11,31,21,0.08)] dark:border-white/12 dark:bg-jn-surface/92">
            <PlatformLogo platform={logoId} size={24} />
          </span>
          <span className="inline-flex max-w-[132px] items-center truncate rounded-full border border-white/80 bg-white/85 px-2.5 py-0.5 text-[10.5px] font-semibold text-jn-text-2 shadow-[0_1px_3px_rgba(11,31,21,0.05)] backdrop-blur-xs dark:border-white/10 dark:bg-jn-surface/85">
            <span className="truncate">{policy.plan ? translateDynamic(policy.plan) : (isApi ? (account.protocol ? protocolLabel(account.protocol) : "API Key") : t("官方订阅", undefined, "accounts"))}</span>
          </span>
        </div>
        <div className="flex flex-col gap-0.5 pt-1">
          <span className="truncate text-[18.5px] leading-snug font-bold tracking-[-0.015em] text-jn-text" title={hidden ? undefined : account.baseName}>
            {name !== account.baseName ? <PrivacyMosaic label={t("账号名称")} length={account.baseName.length} /> : name}
          </span>
          <span className="truncate text-[11.5px] text-jn-text-2">
            {entry.name}
            {(email || hostText || account.masked) && " · "}
            {hidden && (email || hostText || account.masked)
              ? t("已隐藏")
              : (email ?? hostText ?? account.masked)}
          </span>
        </div>
        {account.serve_enabled && (
          <span className="inline-flex max-w-full items-center gap-1 self-start rounded-full border border-jn-primary-soft/90 bg-white/80 px-2.5 py-0.5 text-[10.5px] font-semibold text-jn-primary-ink backdrop-blur-xs dark:bg-jn-primary-wash/90">
            <Icon name="layers" size="xs" className="shrink-0 text-jn-primary" />
            <span className="truncate">
              {poolPeers > 1 ? (isApi ? t("已入模型池 · {count} Key 轮替", { count: poolPeers }) : t("已入模型池 · {count} 号轮替", { count: poolPeers })) : t("已加入模型池")}
            </span>
          </span>
        )}
      </div>

      {/* 正面底部磨砂光泽底舱 */}
      <div className="jn-badge-tray relative z-10 flex flex-col gap-1.5 rounded-[15px] p-3 backdrop-blur-sm">
        {paused ? (
          <div className="flex items-center justify-between text-[11.5px] text-jn-text-3">
            <span>{t("已暂停额度查询")}</span>
            <span className="font-semibold text-jn-primary-ink">{t("翻面恢复 →")}</span>
          </div>
        ) : unauthorized ? (
          <div className="flex flex-col gap-1">
            <div className="flex items-center justify-between text-[11.5px]">
              <span className="text-jn-text-2">{t("连接状态")}</span>
              <span className="font-bold text-jn-danger">{t("认证已失效")}</span>
            </div>
            <div className="h-[5px] overflow-hidden rounded-full bg-jn-track">
              <div className="h-full w-3 rounded-full bg-jn-danger" />
            </div>
            <span className="text-[10.5px] text-jn-text-3">{t("点击卡片翻面可一键重新授权")}</span>
          </div>
        ) : policy.showBalance && policy.balanceAmount !== null ? (
          <div className="flex flex-col gap-1">
            <div className="flex items-center justify-between text-[11px]">
              <span className="text-jn-text-3">{t("可用 API 余额")}</span>
              <span className="tnum font-mono text-[13px] font-bold text-jn-text">
                {formatMoney(policy.balanceAmount, policy.balanceCurrency ?? "")}
              </span>
            </div>
            <div className="h-[5px] overflow-hidden rounded-full bg-jn-track">
              <div className="h-full w-3/4 rounded-full bg-jn-info" />
            </div>
            <div className="flex items-center justify-between text-[10.5px] text-jn-text-3">
              <span>{billingSummaryText(account)}</span>
              <span>{account.lastSyncText ? translateDynamic(account.lastSyncText) : account.lastSyncText}</span>
            </div>
          </div>
        ) : firstWin ? (
          <div className="flex flex-col gap-1">
            <div className="flex items-center justify-between text-[11px]">
              <span className="truncate text-jn-text-3">{quotaTitle(firstWin.key, firstWin.window_name)}</span>
              <span className={cn("tnum font-mono text-[12.5px] font-bold", firstRemaining !== null && firstRemaining <= 15 ? "text-jn-warning" : "text-jn-primary-ink")}>
                {quotaValue(firstWin)}
              </span>
            </div>
            {firstRemaining !== null && (
              <div className="h-[5px] overflow-hidden rounded-full bg-jn-track">
                <div
                  className={cn("h-full rounded-full", firstRemaining <= 15 ? "bg-jn-warning" : "bg-jn-primary")}
                  style={{ width: `${firstRemaining}%` }}
                />
              </div>
            )}
            <div className="flex items-center justify-between gap-2 text-[10.5px] text-jn-text-3">
              <span className="truncate">
                {secondWin ? `${quotaTitle(secondWin.key, secondWin.window_name)} ${quotaValue(secondWin)}` : (formatResetAt(firstWin.resets_at) ?? "")}
              </span>
              {policy.expiresAt && <span className="shrink-0">{t("续期 {expires}", { expires: subscription.expires })}</span>}
            </div>
          </div>
        ) : needsExtrasSetup && !quota.loading && !balance.loading ? (
          <div className="flex items-center justify-between gap-2 text-[11px]">
            <span className="truncate text-jn-text-2">{t("可绑只读密钥/会话查套餐额度")}</span>
            <span className="shrink-0 font-semibold text-jn-primary-ink">{t("翻面配置 →")}</span>
          </div>
        ) : (
          <p className="line-clamp-2 text-[11px] leading-relaxed text-jn-text-3">
            {quota.loading || balance.loading ? t("正在同步最新额度…") : (hidden ? redactAccountMessage(emptyReason) : translateDynamic(emptyReason))}
          </p>
        )}
      </div>
    </div>
  )

  const backFace = (
    <div
      className={cn(
        "jn-badge-back flex h-[340px] w-full flex-col justify-between gap-[7px] overflow-hidden rounded-[22px] border-[1.5px] bg-jn-surface p-[13px]",
        unauthorized
          ? "border-jn-danger"
          : current
            ? "border-jn-primary"
            : isApi
              ? "border-jn-info/70"
              : "border-jn-line",
        located && "ring-2 ring-jn-primary ring-inset",
      )}
      data-account-back
    >
      {/* 1 · 背面头 */}
      <div className="flex h-7 shrink-0 items-center gap-2">
        <span className="grid size-6 shrink-0 place-items-center rounded-[8px] bg-jn-well">
          <PlatformLogo platform={logoId} size={15} />
        </span>
        <div className="flex min-w-0 flex-1 flex-col">
          <span className="truncate text-[12.5px] leading-tight font-bold text-jn-text">
            {name !== account.baseName ? <PrivacyMosaic label={t("账号名称")} length={account.baseName.length} /> : name}
          </span>
          <span className="truncate font-mono text-[9.5px] leading-tight text-jn-text-3">
            {hidden ? t("敏感信息已隐藏") : (email ?? hostText ?? entry.name)}
          </span>
        </div>
        <button
          type="button"
          onClick={() => onFlip(false)}
          className={cn(
            "jn-interactive inline-flex h-[22px] shrink-0 items-center gap-1 rounded-full px-2 text-[9.5px] font-bold",
            isApi ? "bg-jn-info-soft text-jn-info" : "bg-jn-primary-wash text-jn-primary-ink",
          )}
        >
          <Icon name="retry" size="xs" />
          {t("封面")}
        </button>
      </div>

      {/* 2 · 中部档案盒（覆盖订阅、ZCode双桶、API余额+倍率、异常重登与暂停恢复） */}
      <div className="flex min-h-0 flex-1 flex-col justify-between gap-1.5 overflow-hidden rounded-[13px] bg-jn-well p-2.5" data-account-summary>
        {paused ? (
          <div className="flex flex-1 flex-col items-start justify-center gap-2 px-1">
            <span className="text-[11.5px] leading-relaxed text-jn-text-2">{t("已暂停查询，本机凭据与历史用量完整保留。")}</span>
            <UiButton size="sm" kind="soft" disabled={!isTauri || selecting || disabled} onClick={onResume}>
              {t("恢复额度查询")}
            </UiButton>
          </div>
        ) : unauthorized ? (
          <div className="flex flex-1 flex-col items-start justify-center gap-2 rounded-[10px] bg-jn-danger-soft/60 p-2.5">
            <span className="text-[11.5px] font-semibold text-jn-danger">{t("认证已失效或已过期")}</span>
            <span className="line-clamp-2 text-[10.5px] leading-relaxed text-jn-text-2">
              {isApi ? t("请点击下方铅笔更换有效的 API Key。") : t("重新完成官方授权即可恢复额度同步与模型池调度。")}
            </span>
            {isApi ? (
              <UiButton size="sm" kind="danger" disabled={disabled} onClick={onEdit}>{t("更换 API Key")}</UiButton>
            ) : (
              <UiButton size="sm" kind="danger" disabled={disabled} onClick={onReauth}>{t("重新授权登录")}</UiButton>
            )}
          </div>
        ) : hasBuckets ? (
          <div className="flex min-h-0 flex-1 flex-col justify-between gap-1.5 overflow-y-auto">
            <ZcodeBucketQuota windows={policy.windows} plan={policy.plan} />
            <ZcodeChannelRow account={account} compact onChanged={onRoutingChanged} />
          </div>
        ) : showBalanceSection ? (
          <div className="flex flex-1 flex-col justify-between gap-1.5">
            <div className="flex flex-col gap-0.5">
              <div className="flex items-center justify-between text-[10px]">
                <span className="text-jn-text-3">{t("账户可用余额")}</span>
                {balance.stale && <span className="text-jn-danger">{t("上次数据")}</span>}
              </div>
              {policy.balanceAmount !== null ? (
                <span className="tnum font-mono text-[19px] leading-tight font-bold text-jn-text">
                  {formatMoney(policy.balanceAmount, policy.balanceCurrency ?? "")}
                </span>
              ) : (
                <span className="line-clamp-2 text-[11px] text-jn-text-3">
                  {balance.loading ? t("正在获取余额…") : (hidden ? redactAccountMessage(emptyReason) : translateDynamic(emptyReason))}
                </span>
              )}
            </div>
            <div className="flex flex-col gap-1 rounded-[9px] border border-jn-line bg-jn-surface px-2.5 py-1.5 text-[9.5px]">
              <div className="flex items-center justify-between gap-2">
                <span className="text-jn-text-3">{t("累计已消费")}</span>
                <span className="tnum font-mono font-semibold text-jn-text">
                  {policy.used !== null ? formatMoney(policy.used, policy.balanceCurrency ?? "") : "—"}
                </span>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="text-jn-text-3">{t("计费口径与倍率")}</span>
                <span className="font-mono font-semibold text-jn-text">{billingSummaryText(account)}</span>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="text-jn-text-3">{t("密钥掩码")}</span>
                <span className="truncate font-mono font-semibold text-jn-text">
                  {hidden ? "••••" : (account.masked || "—")}
                </span>
              </div>
            </div>
          </div>
        ) : (
          <div className="flex min-h-0 flex-1 flex-col justify-between gap-1.5">
            {breakdown.totals.length > 0 || breakdown.parts.length > 0 ? (
              // 总额度（来源汇总窗口）排第一行，下面是逐包 / 逐项细分；内容多时在档案盒内滚动
              <div className="jn-scroll -mr-1.5 flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto overscroll-contain pr-1" data-quota-scroll>
                {breakdown.totals.length > 0 && breakdown.parts.length > 0 && (
                  <span className="-mb-1 text-[9.5px] font-semibold text-jn-text-3">{t("总额度")}</span>
                )}
                {breakdown.totals.map((w) => (
                  <QuotaBar key={w.key} window={w} compact showReset />
                ))}
                {breakdown.parts.length > 0 && <QuotaPartList parts={breakdown.parts} />}
                {recentActivity.length > 0 && <RecentActivityList items={recentActivity} compact />}
              </div>
            ) : (
              <div className="flex flex-1 flex-col items-start justify-center gap-2">
                <p className="line-clamp-3 text-[11px] leading-relaxed text-jn-text-3">
                  {quota.loading ? t("正在读取额度…") : (hidden ? redactAccountMessage(emptyReason) : translateDynamic(emptyReason))}
                </p>
                {needsExtrasSetup && !quota.loading && (
                  <UiButton size="sm" kind="soft" disabled={disabled} onClick={onEdit}>
                    {t("配置套餐额度凭据")}
                  </UiButton>
                )}
              </div>
            )}
            <div className="flex items-center justify-between gap-2 border-t border-jn-line pt-1.5 text-[9.5px]">
              <span className="truncate font-medium text-jn-text-2">
                {policy.expiresAt
                  ? t("续期 {expires}", { expires: subscription.expires })
                  : policy.showQuota
                    ? (isApi ? t("套餐额度已同步") : t("订阅状态正常"))
                    : needsExtrasSetup
                      ? t("支持绑定套餐额度凭据")
                      : isApi
                        ? t("推理连接可用")
                        : t("订阅状态正常")}
                {policy.plan ? ` · ${translateDynamic(policy.plan)}` : ""}
              </span>
              {(policy.windows.length > 2 || Boolean(policy.resetCredits)) && (
                <button
                  type="button"
                  onClick={() => setDetailsOpen(true)}
                  className="shrink-0 font-bold text-jn-primary-ink hover:underline"
                >
                  {t("共 {count} 项额度 →", { count: policy.windows.length })}
                </button>
              )}
            </div>
          </div>
        )}
      </div>

      {/* 3 · 紧凑参与模型池条（S-04） */}
      <RoutingCardRow
        account={account}
        index={routing}
        readOnly={selecting || disabled}
        onChanged={onRoutingChanged}
        onOpenPool={onOpenPool}
      />

      {/* 4 · 操作底栏（S-04：当前使用 / 设为使用 + 详情 / 刷新 / 编辑 / 删除） */}
      <div className="flex h-[25px] shrink-0 items-center gap-1">
        {current ? (
          <span className="inline-flex h-6 items-center gap-1 rounded-full bg-jn-primary-soft px-2 text-[10px] font-bold text-jn-primary-ink">
            <Icon name="check" size="xs" />
            {t("当前使用")}
          </span>
        ) : canPromote && !selecting && !disabled ? (
          <button
            type="button"
            disabled={!isTauri}
            onClick={onPromote}
            className="jn-interactive inline-flex h-6 items-center gap-1 rounded-full border border-jn-line bg-jn-well px-2.5 text-[10px] font-semibold text-jn-text hover:border-jn-primary hover:text-jn-primary-ink disabled:opacity-45"
          >
            <Icon name="terminal" size="xs" />
            {t("设为使用")}
          </button>
        ) : (
          <span className={cn("min-w-0 truncate text-[9.5px]", refresh?.stale ? "text-jn-danger" : "text-jn-text-3")}>
            {paused ? t("已暂停") : refresh?.stale ? t("刷新失败") : refresh?.fetchedAt ? formatSyncedAt(refresh.fetchedAt, new Date(), policy.showQuota ? "" : t("余额")) : (account.lastSyncText ? translateDynamic(account.lastSyncText) : account.lastSyncText)}
          </span>
        )}
        <span className="min-w-0 flex-1" />
        {!selecting && !disabled && (
          <div className="flex shrink-0 items-center gap-1">
            <Tip label={t("查看完整详情")}>
              <button
                type="button"
                aria-label={t("查看账号详情")}
                onClick={() => setDetailsOpen(true)}
                className="jn-interactive grid size-6 place-items-center rounded-[7px] bg-jn-well text-jn-text-2 hover:bg-jn-track hover:text-jn-text"
              >
                <Icon name="fileText" size="xs" />
              </button>
            </Tip>
            {refresh && <MiniRefreshButton label={policy.showQuota ? t("刷新当前账号") : t("刷新余额")} result={refresh} />}
            <Tip label={t("编辑连接")}>
              <button
                type="button"
                aria-label={t("编辑连接")}
                onClick={onEdit}
                className="jn-interactive grid size-6 place-items-center rounded-[7px] bg-jn-well text-jn-text-2 hover:bg-jn-track hover:text-jn-text"
              >
                <Pencil aria-hidden className="size-3" />
              </button>
            </Tip>
            <Tip label={t("删除账号")}>
              <button
                type="button"
                aria-label={t("删除账号")}
                onClick={onRemove}
                className="jn-interactive grid size-6 place-items-center rounded-[7px] bg-jn-danger-soft text-jn-danger hover:brightness-95"
              >
                <Trash2 aria-hidden className="size-3" />
              </button>
            </Tip>
          </div>
        )}
      </div>

      {/* 完整账号详情弹窗（承接 >2 个窗口、重置卡、完整 URL 等） */}
      {detailsOpen && (
        <ConfirmShell
          title={t("账号详情")}
          subtitle={`${displayName(account, hidden)} · ${entry.name}`}
          onClose={() => setDetailsOpen(false)}
          busy={false}
          footer={<JoluButton variant="neutral" onClick={() => setDetailsOpen(false)}>{t("关闭")}</JoluButton>}
        >
          <div className="jn-scroll flex max-h-[calc(100dvh-250px)] min-h-0 flex-col gap-4 overflow-y-auto overscroll-contain pr-1" data-account-details>
            {email && <SensitiveValue label={t("邮箱 / 账号")} value={email} />}
            {(!isApi || policy.expiresAt) && <SubscriptionExpiry account={account} quota={quota} />}
            {paused ? (
              <p className="text-xs text-jn-text-3">{t("已暂停查询，额度与余额不更新。")}</p>
            ) : (
              <>
                {(policy.showQuota || account.kind === "auth") && <SubscriptionMetrics account={account} quota={quota} />}
                {queries.balance && <ApiMetrics account={account} balance={balance} />}
                {policy.resetCredits && <ResetCreditsMetrics quota={quota} disabled={disabled} />}
              </>
            )}
            {account.baseUrl && <SensitiveValue label="Base URL" icon={Globe} value={account.baseUrl} />}
            {account.protocol && <Stat label={t("服务协议")} value={protocolLabel(account.protocol)} />}
            {account.model && <Stat label={t("默认模型")} value={account.model} />}
            {account.kind === "api" && account.masked && <SensitiveValue label={t("Key 标识")} icon={KeyRound} value={account.masked} />}
          </div>
        </ConfirmShell>
      )}
    </div>
  )

  return (
    <article
      role="listitem"
      data-account-card
      data-account-id={account.id}
      data-account-located={located ? "true" : undefined}
      className="h-[340px] min-w-0"
    >
      <CardFlip flipped={flipped} front={frontFace} back={backFace} className="h-full w-full" />
    </article>
  )
}

function MiniRefreshButton({ label, result }: { label: string; result: QuotaResult | BalanceResult }) {
  const [busy, setBusy] = useState(false)
  const loading = busy || result.loading
  return (
    <Tip label={label}>
      <button
        type="button"
        aria-label={label}
        disabled={loading || !isTauri}
        onClick={() => {
          setBusy(true)
          void result.refresh().finally(() => setBusy(false))
        }}
        className="jn-interactive grid size-6 place-items-center rounded-[7px] bg-jn-well text-jn-text-2 hover:bg-jn-track hover:text-jn-text disabled:opacity-45"
      >
        {loading ? <LoaderCircle aria-hidden className="size-3 animate-spin" /> : <RefreshCw aria-hidden className="size-3" />}
      </button>
    </Tip>
  )
}

function Stat({ label, value, tone }: { label: string; value: string; tone?: "danger" | "muted" }) {
  return (
    <div className="flex min-w-0 items-center justify-between gap-2">
      <span className="text-[11px] text-jn-text-3">{label}</span>
      <span title={value} className={cn("truncate text-xs font-medium", tone === "danger" ? "text-jn-danger" : tone === "muted" ? "text-jn-text-3" : "text-jn-text")}>{value}</span>
    </div>
  )
}

function SubscriptionExpiry({ account, quota, compact = false }: { account: Connection; quota: QuotaResult; compact?: boolean }) {
  const { t } = useI18n()
  const policy = accountCardPolicy(account, quota.state)
  const subscription = subscriptionDisplay(quota.state?.state === "ok" ? quota.state.account : null)
  const state = (quota.stale ? quota.failure?.state : null) ?? quota.state?.state
  const expiresText =
    policy.expiryIsSnapshot && quota.stale
      ? t("{expires} · 本机 · 上次数据", { expires: subscription.expires })
      : policy.expiryIsSnapshot
        ? t("{expires} · 本机", { expires: subscription.expires })
        : quota.stale
          ? t("{expires} · 上次数据", { expires: subscription.expires })
          : subscription.expires
  const value = account.status === "paused" ? t("已暂停查询")
    : policy.expiresAt ? expiresText
    : state === "unauthorized" ? t("登录失效")
    : state === "failed" ? t("查询失败")
    : state === "forbidden" ? t("无查询权限")
    : state === "rate_limited" ? t("请求受限")
    : state === "ok" || state === "unsupported" ? t("未提供")
    : quota.loading ? t("查询中…") : t("尚未查询")
  return (
    <>
      <Stat label={account.kind === "api" ? t("套餐到期") : t("订阅到期")} value={value} tone={state === "unauthorized" || state === "failed" || state === "forbidden" || state === "rate_limited" || quota.stale ? "danger" : "muted"} />
      {!compact && subscription.note && <p className="text-[12px] leading-relaxed text-jn-text-3">{translateDynamic(subscription.note)}</p>}
    </>
  )
}

function formatStaleDataText(at: Date | null, now = new Date()): string {
  if (!at) return t("刷新失败 · 暂无数据")
  const minutes = Math.floor((now.getTime() - at.getTime()) / 60_000)
  if (minutes < 1) return t("刷新失败 · 刚刚数据")
  if (minutes < 60) return t("刷新失败 · {minutes} 分钟前数据", { minutes })
  const pad = (n: number) => String(n).padStart(2, "0")
  const time = `${pad(at.getHours())}:${pad(at.getMinutes())}`
  return t("刷新失败 · {time} 数据", { time })
}

function SubscriptionMetrics({ account, quota, compact = false, limit = 2 }: { account: Connection; quota: QuotaResult; compact?: boolean; limit?: number }) {
  const { t } = useI18n()
  const hidden = useContext(PrivacyContext)
  const state = quota.state
  const unauthorized = state?.state === "unauthorized"
  const policy = accountCardPolicy(account, state)
  const windows = compact ? policy.windows.slice(0, limit) : policy.windows
  const hasBuckets = account.platformId === "zcode" && policy.windows.some((window) => !isPlanWindowKey(window.key))
  const restWindows = hasBuckets ? policy.windows.filter((window) => isPlanWindowKey(window.key)) : windows
  const breakdown = quotaBreakdown(policy.windows, state?.state === "ok" ? state.account?.amount_ranges : null)
  const recentActivity = state?.state === "ok" ? state.account?.recent_activity ?? [] : []
  return (
    <>
      {policy.plan && !hasBuckets && (compact ? <span className="truncate text-[11px] font-medium leading-4 text-jn-text" title={translateDynamic(policy.plan)}>{translateDynamic(policy.plan)}</span> : <Stat label={t("等级 / 套餐")} value={translateDynamic(policy.plan)} />)}
      {hasBuckets && <ZcodeBucketQuota windows={policy.windows} plan={policy.plan} />}
      {!compact && !hasBuckets && breakdown.parts.length > 0 && restWindows.length > 0 && (
        <div className="-mb-1 flex items-center gap-2 text-[12px] font-semibold text-jn-text">
          <span>{t("额度总览")}</span>
          <span className="h-px flex-1 bg-jn-line" />
        </div>
      )}
      {restWindows.length > 0 && <div className="grid grid-cols-1 gap-2">{restWindows.map((window) => <QuotaBar key={window.key} window={window} compact={compact} showReset={!compact} />)}</div>}
      {/* 详情弹窗：总览之后逐包列出剩余 / 已用 / 总量与截止时间 */}
      {!compact && !hasBuckets && breakdown.parts.length > 0 && <QuotaPartDetails parts={breakdown.parts} />}
      {!compact && !hasBuckets && recentActivity.length > 0 && <RecentActivityList items={recentActivity} />}
      {!hasBuckets && compact && policy.windows.length > windows.length && <span className="text-[11px] text-jn-text-3">{t("共 {count} 项额度，完整内容见详情", { count: policy.windows.length })}</span>}
      {state?.state !== "ok" && (
        <div className={cn("rounded-lg bg-jn-surface px-2 py-1.5 text-[12px] text-jn-text-3", compact && "line-clamp-2")}>
          {quota.loading && !state ? t("正在读取额度…") : state ? t("额度 · {reason}", { reason: unauthorized ? t("账号认证已失效，重新登录后同步") : hidden ? redactAccountMessage(state.reason) : translateDynamic(state.reason) }) : t("额度尚未查询")}
        </div>
      )}
      {!compact && quota.stale && quota.failure && (
        <p role="status" className="flex items-center gap-1.5 text-[12px] text-jn-danger">
          <AlertTriangle aria-hidden className="size-3.5" />{formatStaleDataText(quota.fetchedAt)}
        </p>
      )}
    </>
  )
}

function ResetCreditsMetrics({ quota, compact = false, disabled = false }: { quota: QuotaResult; compact?: boolean; disabled?: boolean }) {
  const { t } = useI18n()
  const [checkingCards, setCheckingCards] = useState(false)
  const credits = quota.state?.state === "ok" ? quota.state.account?.reset_credits : null
  if (!credits) return null
  const text = resetCreditsText(credits, compact)
  return (
    <div className="flex shrink-0 items-center gap-1.5 rounded-[7px] bg-jn-surface px-2 py-1 text-[11px] text-jn-text-3">
      <Ticket aria-hidden className="size-3.5 shrink-0" />
      <span className="shrink-0">{t("重置卡")}</span>
      <span className="min-w-0 flex-1 truncate" title={resetCreditsText(credits)}>{text}</span>
      <JoluButton
        size="sm"
        variant="soft"
        className={compact ? "!size-6 !p-0" : undefined}
        aria-label={t("查询重置卡")}
        disabled={disabled || !isTauri || checkingCards || quota.loading}
        onClick={() => { setCheckingCards(true); void quota.refresh().finally(() => setCheckingCards(false)) }}
      >
        {checkingCards ? <LoaderCircle aria-hidden className="animate-spin" /> : <RefreshCw aria-hidden />}
        {!compact && t("查询")}
      </JoluButton>
    </div>
  )
}

/** 窗口的 amount_text 为「已用 / 总量 单位」时补上含义；其他格式（不限量、仅余额等）原样显示 */
function amountDetail(text: string): string {
  const trimmed = text.trim()
  return /^[\d.,]+\s*\/\s*[\d.,]+/.test(trimmed) ? t("已用 / 总量 {text}", { text: trimmed }) : translateDynamic(trimmed)
}

function QuotaBar({ window, compact = false, showReset = true }: { window: QuotaWindowDto; compact?: boolean; showReset?: boolean }) {
  const { t } = useI18n()
  const used = window.used_percent
  const remaining = used == null || !Number.isFinite(used) || used < 0 || used > 100 ? null : remainingPercent(used)
  const reset = formatResetAt(window.resets_at)
  return (
    <div className="flex min-w-0 flex-col gap-[3px]">
      <div className="flex items-center justify-between text-[11px]">
        <span className={cn("min-w-0 font-semibold text-jn-text", compact ? "truncate" : "break-all")} title={translateDynamic(window.window_name)}>
          {quotaTitle(window.key, window.window_name)}
        </span>
        <span className="tnum font-mono text-[11px] font-bold text-jn-primary-ink">{quotaValue(window)}</span>
      </div>
      {remaining !== null && (
        <div className="h-[5px] overflow-hidden rounded-full bg-jn-track">
          <div className={cn("motion-quota-bar h-full rounded-full", remaining <= 15 ? "bg-jn-warning" : "bg-jn-primary")} style={{ width: `${remaining}%` }} />
        </div>
      )}
      {showReset && (reset || !compact) && (
        compact ? <span className="text-[9.5px] text-jn-text-3">{reset ?? t("重置时间未提供")}</span> : (
          // 详情里同时给出来源的绝对数（已用 / 总量），比百分比更具体
          <div className="flex items-center justify-between gap-3 text-[11px] text-jn-text-3">
            <span>{reset ?? t("重置时间未提供")}</span>
            {window.amount_text && <span className="tnum truncate font-mono" title={window.amount_text}>{amountDetail(window.amount_text)}</span>}
          </div>
        )
      )}
    </div>
  )
}

function ApiMetrics({ account, balance, compact = false }: { account: Connection; balance: BalanceResult; compact?: boolean }) {
  const { t } = useI18n()
  const hidden = useContext(PrivacyContext)
  const state = balance.state
  const policy = accountCardPolicy(account, null, state)
  return (
    <>
      {policy.showBalance ? (
        <div className={cn("flex flex-col gap-1 rounded-lg bg-jn-primary-wash px-2.5 py-2", compact && "py-1.5")}>
          <div className="flex items-center justify-between text-[11px]">
            <span className="text-jn-primary-ink">{t("可用余额")}</span>
            {balance.stale && <span className="text-jn-danger">{t("刷新失败 · 上次金额")}</span>}
          </div>
          {policy.balanceAmount !== null ? (
            <div className="flex items-baseline gap-1">
              <span className={cn("tnum font-semibold text-jn-text", compact ? "text-lg" : "text-[22px]")}>{formatMoney(policy.balanceAmount, policy.balanceCurrency ?? "")}</span>
              <span className="text-[11px] text-jn-text-3">{policy.balanceCurrency}</span>
            </div>
          ) : (
            <span className={cn("text-[12px] text-jn-text-3", compact && "line-clamp-2")}>
              {balance.loading && !state ? t("正在获取余额…") : state && state.state !== "ok" ? t("{label}：{reason}", { label: state.state === "unauthorized" ? t("凭证失效") : state.state === "forbidden" ? t("查询权限不足") : t("余额查询失败"), reason: hidden ? redactAccountMessage(state.reason) : translateDynamic(state.reason) }) : t("余额尚未查询")}
            </span>
          )}
        </div>
      ) : !compact && state?.state === "unsupported" && <p className="text-[12px] text-jn-text-3">{t("余额 · {reason}", { reason: hidden ? redactAccountMessage(state.reason) : translateDynamic(state.reason) })}</p>}
      {policy.used !== null && <Stat label={t("累计消费")} value={`${formatMoney(policy.used, policy.balanceCurrency ?? "")} ${policy.balanceCurrency ?? ""}`} />}
    </>
  )
}

function ConfirmShell({ title, subtitle, children, footer, onClose, busy }: {
  title: string
  subtitle: string
  children: ReactNode
  footer: ReactNode
  onClose: () => void
  busy: boolean
}) {
  return (
    <UiDialog
      open
      onOpenChange={(open) => { if (!open && !busy) onClose() }}
      preventClose={busy}
      width="md"
      title={title}
      description={subtitle}
      actions={footer}
    >
      {children}
    </UiDialog>
  )
}

function useConfirm(onConfirm: () => Promise<void>) {
  const lock = useRef(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const run = async () => {
    if (lock.current) return
    lock.current = true
    setBusy(true)
    setError(null)
    try { await onConfirm() } catch (reason) { setError(String(reason)) } finally { lock.current = false; setBusy(false) }
  }
  return { busy, error, run }
}

const NONE = "__none__"

/** S-06 ③ 删除账号弹窗：含当前使用替代选择 + 模型池分级影响提示 */
function RemoveDialog({
  account,
  current,
  alternatives,
  poolRemainingCount,
  islandUsers,
  onClose,
  onConfirm,
}: {
  account: Connection
  current: boolean
  alternatives: Connection[]
  poolRemainingCount: number | null
  islandUsers: string[]
  onClose: () => void
  onConfirm: (replacement: string | null) => Promise<void>
}) {
  const { t } = useI18n()
  const entry = connectionProviderEntry(account)
  const [replacement, setReplacement] = useState<string>(alternatives[0]?.id ?? "")
  const confirm = useConfirm(() => onConfirm(current && replacement ? replacement : null))
  return (
    <ConfirmShell
      title={current ? t("删除正在使用的账号？") : account.kind === "api" ? t("删除 API Key 账号？") : t("删除订阅账号？")}
      subtitle={`${entry.name} · ${account.baseName}`}
      onClose={onClose}
      busy={confirm.busy}
      footer={
        <>
          <JoluButton variant="outline" disabled={confirm.busy} onClick={onClose}>{t("取消")}</JoluButton>
          <JoluButton variant="danger" disabled={confirm.busy} onClick={() => void confirm.run()}>
            {confirm.busy && <LoaderCircle aria-hidden className="animate-spin" />}
            {current && replacement ? t("删除并切换") : t("删除账号")}
          </JoluButton>
        </>
      }
    >
      <p className="text-xs leading-relaxed text-jn-text">
        {current
          ? t("删除后，此账号将从 Jolu 移除。选择替代账号后，{name} 会使用新的连接。", { name: entry.name })
          : account.kind === "api"
            ? t("将移除本地连接配置及保存的凭据。远端 API Key 仍然有效，需要停用时请到供应商后台撤销。")
            : t("将从 Jolu 移除此连接及保存的凭据，不会注销远端账号。历史统计保留。")}
      </p>

      {current && (
        <div className="flex flex-col gap-1.5">
          <SelectField
            variant="form"
            width="full"
            label={t("替代账号")}
            value={replacement || NONE}
            onValueChange={(value) => setReplacement(value === NONE ? "" : value)}
            className="border border-jn-line bg-jn-well text-jn-text hover:bg-jn-track"
            options={[
              ...alternatives.map((a) => ({ value: a.id, label: `${a.baseName} · ${a.kind === "api" ? "API Key" : t("官方订阅", undefined, "accounts")}` })),
              { value: NONE, label: t("暂不使用 {name}", { name: entry.name }) },
            ]}
          />
          <span className="text-[12px] text-jn-text-3">{t("也可选择「暂不使用 {name}」。不会注销远端账号。", { name: entry.name })}</span>
        </div>
      )}

      {poolRemainingCount !== null && (
        poolRemainingCount > 0 ? (
          <div className="flex items-center gap-2 rounded-[11px] bg-jn-primary-wash px-3 py-2 text-[11.5px] leading-relaxed text-jn-primary-ink">
            <Icon name="shield" size="sm" className="shrink-0 text-jn-primary" />
            <span>{t("有替补不中断：删除后 {name} 模型池仍有 {count} 个账号/Key 继续服务，正在进行的对话不掉线。", { name: entry.name, count: poolRemainingCount })}</span>
          </div>
        ) : (
          <div className="flex items-center gap-2 rounded-[11px] bg-jn-warning-soft px-3 py-2 text-[11.5px] leading-relaxed text-jn-text">
            <Icon name="warning" size="sm" className="shrink-0 text-jn-warning" />
            <span>{t("这是 {name} 模型池最后 1 个可用来源：删除后对应模型将从模型池下架，已选该模型的 Agent 需重新指定。", { name: entry.name })}</span>
          </div>
        )
      )}

      {islandUsers.length > 0 && (
        <p className="rounded-lg bg-jn-well px-3 py-2 text-[12px] text-jn-text-3">
          {t("受影响：{users}正在显示此账号，删除后需重新选择连接。", { users: islandUsers.join(t("、")) })}
        </p>
      )}
      {confirm.error && <p role="alert" className="text-xs text-jn-danger">{confirm.error}</p>}
    </ConfirmShell>
  )
}

function EditDialog({ account, others, onClose, onSave, routing, onBillingOverridesChanged }: {
  account: Connection
  routing: ReactNode
  onBillingOverridesChanged: () => void
  others: Connection[]
  onClose: () => void
  onSave: (
    name: string,
    secret: string | null,
    model: string | null,
    billing: { mode: BillingMode; multiplier: number } | null,
  ) => Promise<void>
}) {
  const { t } = useI18n()
  const entry = connectionProviderEntry(account)
  const [name, setName] = useState(account.baseName)
  const [replacing, setReplacing] = useState(false)
  const [secret, setSecret] = useState("")
  const [model, setModel] = useState(account.model ?? "")
  const [modelReady, setModelReady] = useState(false)
  const [billingMode, setBillingMode] = useState<BillingMode>(account.billingMode ?? "auto")
  const [multDraft, setMultDraft] = useState(String(account.priceMultiplier ?? 1))

  const nameError = validateConnectionName(name, others, connectionProviderId(account) ?? account.platformId, account.kind)
  const newSecret = replacing ? secret.trim() : ""
  const save = editSaveState({
    platformId: account.platformId, kind: account.kind, nameChanged: name.trim() !== account.baseName,
    nameValid: !nameError, newSecret, model, modelReady,
  })
  const parsedMult = parseBillingMultiplier(multDraft)
  const effectiveMult = billingMode === "free" ? 1 : parsedMult.value
  const billingValid = billingMode === "free" || parsedMult.valid
  const billingDirty =
    billingMode !== (account.billingMode ?? "auto") ||
    (billingMode !== "free" && parsedMult.valid && Math.abs(parsedMult.value - (account.priceMultiplier ?? 1)) > 1e-6)
  const coreDirty = name.trim() !== account.baseName || Boolean(newSecret)
  const canSubmit = billingValid && (coreDirty ? save.canSave : billingDirty)

  const confirm = useConfirm(() =>
    onSave(
      name.trim(),
      newSecret || null,
      save.needsModel ? model.trim() : null,
      billingDirty ? { mode: billingMode, multiplier: effectiveMult } : null,
    ),
  )
  return (
    <ConfirmShell
      title={t("编辑已保存的连接")}
      subtitle={`${entry.name} · ${account.kind === "api" ? "API Key" : t("订阅授权")}`}
      onClose={onClose}
      busy={confirm.busy}
      footer={
        <>
          <JoluButton variant="outline" disabled={confirm.busy} onClick={onClose}>{t("取消")}</JoluButton>
          <JoluButton variant="primary" disabled={confirm.busy || !canSubmit} onClick={() => void confirm.run()}>
            {confirm.busy && <LoaderCircle aria-hidden className="animate-spin" />}
            {t("保存")}
          </JoluButton>
        </>
      }
    >
      <label className="flex flex-col gap-[7px]">
        <span className="text-xs font-medium text-jn-text">{t("连接名称 *")}</span>
        <input value={name} onChange={(event) => setName(event.target.value)} spellCheck={false} autoComplete="off" className="jn-interactive h-10 rounded-lg border border-jn-line bg-jn-well px-3 text-[13px] text-jn-text outline-none focus:border-jn-primary" />
        {nameError && name !== account.baseName && <span className="text-[12px] text-jn-danger">{nameError}</span>}
      </label>
      {account.kind === "api" && (
        <div className="flex flex-col gap-[7px]">
          <span className="text-xs font-medium text-jn-text">API Key</span>
          {replacing ? (
            <input type="password" value={secret} onChange={(event) => { setSecret(event.target.value); setModelReady(false) }} placeholder={t("粘贴新的 API Key")} spellCheck={false} autoComplete="off" className="jn-interactive h-10 rounded-lg border border-jn-line bg-jn-well px-3 font-mono text-[13px] text-jn-text outline-none focus:border-jn-primary" />
          ) : (
            <div className="jn-interactive flex h-10 items-center justify-between rounded-lg border border-jn-line bg-jn-well px-3 text-[13px] text-jn-text-3">
              <span className="font-mono">{t("已保存 · {masked}", { masked: account.masked || "••••" })}</span>
              <JoluButton size="sm" variant="soft" className="h-7" onClick={() => setReplacing(true)}>{t("更换密钥")}</JoluButton>
            </div>
          )}
        </div>
      )}
      {save.needsModel && account.baseUrl && (
        <CustomModelSection
          key={newSecret}
          baseUrl={account.baseUrl}
          secret={newSecret}
          protocol={account.protocol ?? "openai"}
          model={model}
          onModel={(next, ready) => { setModel(next); setModelReady(ready) }}
        />
      )}
      <BillingEditSection
        account={account}
        billingMode={billingMode}
        multDraft={multDraft}
        dirty={billingDirty}
        onBillingModeChange={setBillingMode}
        onMultDraftChange={setMultDraft}
        onChanged={onBillingOverridesChanged}
      />
      <QuotaExtrasSection
        account={account}
        onChanged={onBillingOverridesChanged}
        defaultExpanded={!account.hasQuotaExtras}
      />
      {routing}
      {coreDirty && save.reason && <p className="text-[12px] text-jn-text-3">{save.reason}</p>}
      {confirm.error && <p role="alert" className="text-xs text-jn-danger">{confirm.error}</p>}
    </ConfirmShell>
  )
}

function CustomModelSection({ baseUrl, secret, protocol, model, onModel }: {
  baseUrl: string
  secret: string
  protocol: "openai" | "anthropic"
  model: string
  onModel: (model: string, ready: boolean) => void
}) {
  const { t } = useI18n()
  const [models, setModels] = useState<string[]>([])
  const [fetchError, setFetchError] = useState<string | null>(null)
  const [manual, setManual] = useState(false)
  const [askVerify, setAskVerify] = useState(false)
  const [verifyResult, setVerifyResult] = useState<{ ok: boolean; text: string } | null>(null)
  const gate = useRef(requestGate()).current
  const [busy, setBusy] = useState<ModelBusy>("idle")
  const fetching = busy === "fetching"
  const verifying = busy === "verifying"
  const start = (kind: "fetching" | "verifying") => setBusy((b) => modelBusyAfter(b, { type: "start", kind }))
  const finish = (id: number) => {
    const current = gate.isCurrent(id)
    setBusy((b) => modelBusyAfter(b, { type: "end", current }))
  }

  useEffect(() => () => gate.invalidate(), [gate])

  const fetchModels = async () => {
    const id = gate.begin()
    start("fetching")
    setFetchError(null)
    setVerifyResult(null)
    try {
      const list = await api.fetchRemoteModels("custom", baseUrl, secret, protocol)
      if (!gate.isCurrent(id)) return
      setModels(list)
      setManual(false)
      onModel(list.includes(model) ? model : "", list.includes(model))
    } catch (reason) {
      if (!gate.isCurrent(id)) return
      setFetchError(String(reason))
      if (fallsBackToManualModel(String(reason))) { setManual(true); onModel(model, false) }
    } finally {
      finish(id)
    }
  }

  const verify = async () => {
    if (!canStartVerify(busy)) return
    const id = gate.begin()
    const target = model.trim()
    setAskVerify(false)
    start("verifying")
    setVerifyResult(null)
    try {
      await api.verifyCustomModel(baseUrl, secret, protocol, target)
      if (!gate.isCurrent(id)) return
      setVerifyResult({ ok: true, text: t("验证通过：服务已接受该模型的请求。") })
      onModel(target, true)
    } catch (reason) {
      if (!gate.isCurrent(id)) return
      setVerifyResult({ ok: false, text: String(reason) })
      onModel(target, false)
    } finally {
      finish(id)
    }
  }

  return (
    <div className="flex flex-col gap-2">
      {manual && fetchError && (
        <div role="alert" className="flex items-center gap-2.5 rounded-lg bg-jn-danger-soft px-2.5 py-2 text-[12px] text-jn-danger">
          <CircleAlert aria-hidden className="size-3.5 shrink-0" />
          <span className="min-w-0 flex-1 break-all">{modelFetchErrorText(fetchError)}</span>
        </div>
      )}
      <span className="text-xs font-medium text-jn-text">{manual ? t("模型 ID *") : t("默认模型 *")}</span>
      <div className="flex gap-2">
        {manual ? (
          <input
            value={model}
            disabled={verifying}
            onChange={(event) => { onModel(event.target.value, false); setVerifyResult(null) }}
            placeholder={t("输入服务支持的完整模型 ID")}
            aria-label={t("模型 ID")}
            spellCheck={false}
            autoComplete="off"
            className="jn-interactive h-10 min-w-0 flex-1 rounded-lg border border-jn-line bg-jn-well px-3 font-mono text-[13px] text-jn-text outline-none placeholder:text-jn-text-3 focus:border-jn-primary disabled:opacity-60"
          />
        ) : (
          <ModelPicker models={models} value={models.length ? model : ""} onChange={(next) => onModel(next, true)} />
        )}
        {manual && (
          <JoluButton variant="outline" className="h-10 px-3" disabled={!model.trim() || !canStartVerify(busy) || !isTauri} onClick={() => setAskVerify(true)}>
            {verifying && <LoaderCircle aria-hidden className="animate-spin" />}
            {t("验证模型")}
          </JoluButton>
        )}
        <JoluButton variant="soft" className="h-10 w-[116px] px-3" disabled={fetching || !secret || !isTauri} onClick={() => void fetchModels()}>
          {fetching ? <LoaderCircle aria-hidden className="animate-spin" /> : <RefreshCw aria-hidden />}
          {models.length ? t("重新获取") : t("获取模型")}
        </JoluButton>
      </div>
      {askVerify && (
        <div role="alertdialog" aria-label={t("验证模型")} className="flex items-center gap-3 rounded-[10px] border border-jn-line bg-jn-surface px-4 py-2.5 text-xs text-jn-text">
          <span className="min-w-0 flex-1">{t("验证会向服务发送一次最小请求，可能产生少量 API 用量。")}</span>
          <JoluButton size="sm" variant="outline" onClick={() => setAskVerify(false)}>{t("取消")}</JoluButton>
          <JoluButton size="sm" variant="soft" disabled={!canStartVerify(busy)} onClick={() => void verify()}>{t("继续验证")}</JoluButton>
        </div>
      )}
      {fetching ? (
        <span role="status" className="flex items-center gap-1.5 text-[12px] text-jn-text-3">
          <LoaderCircle aria-hidden className="size-3 animate-spin" />{t("正在获取可用模型…")}
        </span>
      ) : verifyResult ? (
        <span role={verifyResult.ok ? "status" : "alert"} className={cn("text-[12px]", verifyResult.ok ? "text-jn-primary-ink" : "text-jn-danger")}>{verifyResult.text}</span>
      ) : fetchError && !manual ? (
        <span role="alert" className="text-[12px] text-jn-danger">{modelFetchErrorText(fetchError)}</span>
      ) : (
        <span className="text-[12px] text-jn-text-3">
          {manual ? t("模型接口不支持枚举时才展示。") : t("重新获取后再选择默认模型。")}
        </span>
      )}
    </div>
  )
}

function PromoteDialog({ account, onClose, onConfirm }: { account: Connection; onClose: () => void; onConfirm: () => Promise<void> }) {
  const { t } = useI18n()
  const entry = connectionProviderEntry(account)
  const confirm = useConfirm(onConfirm)
  return (
    <ConfirmShell
      title={t("将「{name}」设为当前账号", { name: account.baseName })}
      subtitle={t("仅更改 {name} 的当前账号", { name: entry.name })}
      onClose={onClose}
      busy={confirm.busy}
      footer={
        <>
          <JoluButton variant="outline" disabled={confirm.busy} onClick={onClose}>{t("取消")}</JoluButton>
          <JoluButton variant="primary" disabled={confirm.busy} onClick={() => void confirm.run()}>
            {confirm.busy ? <LoaderCircle aria-hidden className="animate-spin" /> : <Check aria-hidden className="text-jn-on-primary" />}
            {t("设为当前")}
          </JoluButton>
        </>
      }
    >
      <div className="flex items-center gap-2 rounded-lg bg-jn-well px-3 py-2.5 text-xs text-jn-text">
        <PlatformLogo platform={connectionLogoId(account)} />
        {account.baseName} · {account.kind === "api" ? "API Key" : t("订阅授权")}
      </div>
      <p className="text-xs leading-relaxed text-jn-text">
        {account.kind === "api"
          ? t("新的连接可能按 API 用量计费。会写入本机 CLI 配置（原配置先备份）；已有会话是否支持切换取决于对应工具。")
          : t("切换后 {name} 使用此订阅账号，会写入本机 CLI 配置（原配置先备份）；已有会话是否支持切换取决于对应工具。", { name: entry.name })}
      </p>
      {confirm.error && <p role="alert" className="text-xs text-jn-danger">{confirm.error}</p>}
    </ConfirmShell>
  )
}
