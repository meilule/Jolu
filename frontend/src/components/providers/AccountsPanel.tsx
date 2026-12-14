import { AccountBatchToolbar, BatchAccountDeleteDialog, type BatchAccountTarget } from "@/components/providers/AccountBatchControls"
import { JoluButton } from "@/components/ui/JoluButton"
import { useToast } from "@/components/ui/Toast"
import { useAccountSelection } from "@/hooks/useAccountSelection"
import { useSettings } from "@/hooks/useSettings"
import { useI18n } from "@/i18n"
import { UI_ICONS } from "@/icons"
import { removeAccountWithReplacement, removeAccounts } from "@/lib/accountActions"
import { filterAccounts, redactAccountMessage } from "@/lib/accountDisplay"
import { isTauri } from "@/lib/api"
import { isDirectBridgeWiring } from "@/lib/directSwitch"
import { connectionDirectCompatibleAgents } from "@/lib/directWiringApi"
import { gatewayApi, type AgentDiscoveryDto } from "@/lib/gatewayApi"
import { agentLabel, isDirectWired } from "@/lib/gatewayPage"
import { connectionProviderEntry, connectionProviderId, type ProviderId } from "@/lib/providerCatalog"
import { providersApi } from "@/lib/providersApi"
import type { Connection, ConnectionKind } from "@/types"
import { Button as UiButton } from "@/ui"
import { useEffect, useMemo, useRef, useState } from "react"
import { RoutingEditSection, useRoutingIndex } from "./RoutingBlock"

import { AccountFlipCard } from "./AccountCard"
import type { DirectBindingBadgeItem } from "./AccountCardDirectBadge"
import { EditDialog, PromoteDialog, RemoveDialog } from "./AccountDialogs"
import { DirectConnectDialog } from "./DirectConnectDialog"
import {
  Conn,
  PRIVACY_KEY,
  PoolFilter,
  PrivacyContext,
  islandUsers
} from "./AccountPrivacy"
import {
  EmptyState,
  Header,
  KindSegment,
  PoolFilterSegment,
  ProviderFilter
} from "./AccountToolbar"

const { add: Plus, search: Search } = UI_ICONS
let lastAccountsCurrent: string[] = []
let lastAccountsDiscovery: AgentDiscoveryDto[] = []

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
  const [current, setCurrent] = useState<string[]>(() => lastAccountsCurrent)
  const [flippedIds, setFlippedIds] = useState<Set<string>>(() => new Set())
  const [removing, setRemoving] = useState<Connection | null>(null)
  const [promoting, setPromoting] = useState<Connection | null>(null)
  const [editing, setEditing] = useState<Connection | null>(null)
  const [directTarget, setDirectTarget] = useState<Connection | null>(null)
  const [agentDiscovery, setAgentDiscovery] = useState<AgentDiscoveryDto[]>(() => lastAccountsDiscovery)
  const routing = useRoutingIndex()
  const wiring = routing.wiring

  const [batchTargets, setBatchTargets] = useState<BatchAccountTarget[] | null>(null)
  const [batchBusy, setBatchBusy] = useState(false)
  const batchRunning = useRef(false)
  const gridRef = useRef<HTMLDivElement>(null)
  const handledTarget = useRef<number | null>(null)
  const [locatedId, setLocatedId] = useState<string | null>(null)

  useEffect(() => {
    gridRef.current?.scrollTo({ top: 0 })
  }, [platform, query, kind, poolFilter])

  const reloadWiring = routing.reload

  useEffect(() => {
    if (!isTauri) return
    void gatewayApi.agentDiscovery().then((next) => { lastAccountsDiscovery = next; setAgentDiscovery(next) }).catch(() => {})
  }, [])

  const directBindingsByConn = useMemo(() => {
    const map = new Map<string, DirectBindingBadgeItem[]>()
    for (const entry of wiring) {
      if (!isDirectWired(entry) || !entry.direct_connection_id) continue
      const list = map.get(entry.direct_connection_id) ?? []
      list.push({
        agent: entry.agent,
        label: agentLabel(entry.agent),
        isBridge: isDirectBridgeWiring(entry),
      })
      map.set(entry.direct_connection_id, list)
    }
    return map
  }, [wiring])

  const directAgentsByConn = useMemo(() => {
    const map = new Map<string, string[]>()
    for (const [connId, items] of directBindingsByConn.entries()) {
      map.set(connId, items.map((item) => item.label))
    }
    return map
  }, [directBindingsByConn])

  useEffect(() => {
    if (!isTauri) return
    let stopped = false
    void providersApi.currentConnections().then((ids) => {
      if (!stopped) { lastAccountsCurrent = ids; setCurrent(ids) }
    }).catch(() => { if (!stopped) setCurrent([]) })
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
                  onDirectConnect={account.status !== "paused" && connectionDirectCompatibleAgents(account).length > 0 ? () => setDirectTarget(account) : undefined}
                  directAgents={directAgentsByConn.get(account.id)}
                  directBindings={directBindingsByConn.get(account.id)}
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
                const result = await removeAccounts(ids, providersApi.removeConnection)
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
            directAgents={directAgentsByConn.get(removing.id)}
            onClose={() => setRemoving(null)}
            onConfirm={async (replacement) => {
              await removeAccountWithReplacement(removing.id, replacement, { enable: providersApi.enableConnection, remove: conn.remove })
              toast.success(t("已删除 {name}", { name: removing.baseName }), replacement ? t("已切换到替代账号；历史统计保留") : t("配置与凭据已移除，历史统计保留"))
              setRemoving(null)
              routing.reload()
              void reloadWiring()
              await conn.reload()
            }}
          />
        )}

        {promoting && (
          <PromoteDialog
            account={promoting}
            onClose={() => setPromoting(null)}
            onConfirm={async () => {
              const note = await providersApi.enableConnection(promoting.id)
              toast.success(t("已将「{name}」设为当前账号", { name: promoting.baseName }), note)
              setPromoting(null)
              void reloadWiring()
              await conn.reload()
            }}
          />
        )}

        {editing && (
          <EditDialog
            account={accounts.find((a) => a.id === editing.id) ?? editing}
            directAgents={directAgentsByConn.get(editing.id)}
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
            onSave={async (payload) => {
              const target = accounts.find((a) => a.id === editing.id) ?? editing
              let synced: string[] = []
              if (payload.coreChanged) {
                if (target.kind === "api") {
                  synced = await providersApi.updateConnection({
                    id: target.id,
                    name: payload.name,
                    base_url: payload.baseUrl,
                    secret: payload.secret,
                    model: payload.model,
                    effort: target.effort,
                    context_1m: target.context1m,
                    protocol: payload.protocol,
                    supported_protocols: payload.supportedProtocols,
                    protocol_urls: payload.protocolUrls,
                    models: payload.models,
                    sync_direct: payload.syncDirect,
                  })
                } else if (payload.name !== target.baseName) {
                  await conn.rename(target.id, payload.name)
                }
              }
              if (payload.billing) {
                await providersApi.connectionUpdateBilling(target.id, payload.billing.mode, payload.billing.multiplier)
              }
              if (payload.coreChanged || payload.billing) {
                await conn.reload()
                void reloadWiring()
              }
              const syncNote = synced.length > 0 ? t("已同步直连：{agents}", { agents: synced.join(t("、")) }) : null
              const detailParts = [
                payload.secret ? (payload.model ? t("密钥与默认模型已更新") : t("密钥已更换并通过验证")) : null,
                payload.billing ? t("计费规则已同步更新，费用统计将按新规则重算") : null,
                syncNote,
              ].filter(Boolean)
              toast.success(t("已保存 {name}", { name: payload.name }), detailParts.length ? detailParts.join(" · ") : undefined)
              setEditing(null)
            }}
          />
        )}

        {directTarget && (
          <DirectConnectDialog
            account={accounts.find((a) => a.id === directTarget.id) ?? directTarget}
            wiring={wiring}
            discovery={agentDiscovery}
            onClose={() => setDirectTarget(null)}
            onDone={(message) => {
              toast.success(t("已将 {name} 直连到工具", { name: directTarget.baseName }), message)
              setDirectTarget(null)
              void reloadWiring()
              void conn.reload()
            }}
          />
        )}
      </div>
    </PrivacyContext.Provider>
  )
}
