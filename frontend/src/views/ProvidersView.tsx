/**
 * 供应商页 —— 设计稿 `docs/ui/jolu-new.pen` B-Connect-A1（融合目录墙）与 R1-39（账号管理）。
 *
 * 页签送进主窗口页头（`PageTabs`）：
 * - 供应商连接：顶部精简操作栏 → 单一轻量筛选与搜索 → 统一融合厂商网格（双区同品牌合为一卡、已连接自动置顶）→ 底部安全说明；
 * - 账号管理：复用 `AccountsPanel` 管理各账号的额度、余额、切换与批量操作。
 */
import { useEffect, useMemo, useState, type ReactNode } from "react"
import { cn } from "@/lib/utils"
import { isTauri } from "@/lib/api"
import {
  connectionProviderId,
  matchesDirectoryQuery,
  providerDirectoryCards,
  type ProviderDirectoryCard,
  type ProviderId,
} from "@/lib/providerCatalog"
import { useConnections } from "@/hooks/useConnections"
import { useMainContextReport } from "@/hooks/useMainContextReport"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { ContentTransition, LoadingSurface } from "@/components/ui/LoadingSurface"
import { AccountConnectDialog } from "@/components/providers/AccountConnectDialog"
import { ImportDialog } from "@/components/providers/ImportDialog"
import { AccountsPanel } from "@/components/providers/AccountsPanel"
import { Icon } from "@/icons"
import {
  Banner,
  Button,
  Input,
  PageTabs,
  Tabs,
  Tag,
  Tooltip,
} from "@/ui"
import type { Connection } from "@/types"

export type ProvidersTab = "connect" | "accounts"
type DirectoryFilter = "all" | "connected" | "plan" | "checkin" | "local"

export function ProvidersView({
  initialTab = "connect",
  accountTarget,
  onAccountTargetHandled,
  onOpenPool,
}: {
  initialTab?: ProvidersTab
  accountTarget?: { connectionId: string | null; providerId?: ProviderId | null; nonce: number } | null
  onAccountTargetHandled?: () => void
  onOpenPool?: (poolSlug: string | null) => void
}) {
  const [tab, setTab] = useState<ProvidersTab>(accountTarget ? "accounts" : initialTab)
  const conn = useConnections()
  const [connecting, setConnecting] = useState<ProviderId | null>(null)
  const [importOpen, setImportOpen] = useState(false)
  const [localTarget, setLocalTarget] = useState<{ connectionId: string | null; providerId?: ProviderId | null; nonce: number } | null>(null)

  useEffect(() => {
    if (!accountTarget) return
    setTab("accounts")
    setLocalTarget(accountTarget)
    if (!accountTarget.connectionId && !accountTarget.providerId) onAccountTargetHandled?.()
  }, [accountTarget, onAccountTargetHandled])

  // 4.2b：在账号管理里定位到某个账号时，告诉本体岛「主窗口在看这个连接」
  useMainContextReport("providers", tab === "accounts" ? accountTarget?.connectionId ?? null : null)

  return (
    <div className="flex h-full min-h-0 w-full flex-1 flex-col gap-3.5 overflow-hidden px-0.5 pb-2 pt-0.5">
      <PageTabs>
        <Tabs
          value={tab}
          onChange={setTab}
          items={[
            { key: "connect", label: "供应商连接", icon: "blocks" },
            { key: "accounts", label: "账号管理", icon: "users" },
          ]}
        />
      </PageTabs>

      <ContentTransition
        identity={`${tab}-${conn.loading && !conn.connections.length}`}
        className={cn("flex min-h-0 flex-1 flex-col gap-3.5", tab === "connect" && "overflow-y-auto pr-0.5 [&>*]:shrink-0")}
      >
        {conn.loading && !conn.connections.length && !conn.error ? (
          <LoadingSurface
            className={tab === "accounts" ? "min-h-0 flex-1" : undefined}
            layout={tab === "connect" ? "providers" : "accounts"}
            label="正在读取供应商连接"
          />
        ) : tab === "connect" ? (
          <ConnectDirectory
            connections={conn.connections}
            loading={conn.loading}
            error={conn.error}
            onConnect={setConnecting}
            onImport={() => setImportOpen(true)}
            onManageAccounts={(opts) => {
              if (opts?.connectionId || opts?.providerId) {
                setLocalTarget({ connectionId: opts.connectionId ?? null, providerId: opts.providerId ?? null, nonce: Date.now() })
              }
              setTab("accounts")
            }}
            onRetry={() => void conn.reload()}
          />
        ) : (
          <AccountsPanel
            conn={conn}
            onConnect={setConnecting}
            onOpenPool={onOpenPool}
            target={localTarget}
            onTargetHandled={() => {
              setLocalTarget(null)
              onAccountTargetHandled?.()
            }}
          />
        )}
      </ContentTransition>

      {connecting && (
        <AccountConnectDialog
          platform={connecting}
          onClose={() => setConnecting(null)}
          onSaved={() => void conn.reload()}
        />
      )}

      {importOpen && <ImportDialog onClose={() => setImportOpen(false)} />}
    </div>
  )
}

interface WallCardItem {
  card: ProviderDirectoryCard
  connections: Connection[]
  hasAuth: boolean
  hasApi: boolean
  attentionCount: number
  pausedCount: number
}

function isAttentionStatus(status: Connection["status"]): boolean {
  return status === "expired" || status === "invalid" || status === "offline"
}

function ConnectDirectory({
  connections,
  loading,
  error,
  onConnect,
  onImport,
  onManageAccounts,
  onRetry,
}: {
  connections: readonly Connection[]
  loading: boolean
  error: string | null
  onConnect: (platform: ProviderId) => void
  onImport: () => void
  onManageAccounts: (opts?: { connectionId?: string; providerId?: ProviderId }) => void
  onRetry: () => void
}) {
  const [filter, setFilter] = useState<DirectoryFilter>("all")
  const [query, setQuery] = useState("")

  const byProvider = useMemo(() => {
    const map = new Map<ProviderId, Connection[]>()
    for (const c of connections) {
      const id = connectionProviderId(c)
      if (!id) continue
      const list = map.get(id)
      if (list) list.push(c)
      else map.set(id, [c])
    }
    return map
  }, [connections])

  const hasCustomConnections = (byProvider.get("custom")?.length ?? 0) > 0
  const trimmedQuery = query.trim()

  const baseCards = useMemo(
    () => providerDirectoryCards({ includeCustom: hasCustomConnections }),
    [hasCustomConnections],
  )

  const customSearchCard = useMemo(
    () => (hasCustomConnections ? null : providerDirectoryCards({ includeCustom: true }).find((c) => c.key === "custom") ?? null),
    [hasCustomConnections],
  )

  const allItems = useMemo<WallCardItem[]>(() => {
    const cards =
      trimmedQuery && customSearchCard && matchesDirectoryQuery(customSearchCard, trimmedQuery)
        ? [...baseCards, customSearchCard]
        : baseCards
    return cards.map((card) => {
      const items = card.entryIds.flatMap((id) => byProvider.get(id) ?? [])
      return {
        card,
        connections: items,
        hasAuth: items.some((c) => c.kind === "auth"),
        hasApi: items.some((c) => c.kind === "api"),
        attentionCount: items.filter((c) => isAttentionStatus(c.status)).length,
        pausedCount: items.filter((c) => c.status === "paused").length,
      }
    })
  }, [baseCards, customSearchCard, trimmedQuery, byProvider])

  const connectedBrandCount = useMemo(
    () => allItems.filter((item) => item.connections.length > 0).length,
    [allItems],
  )

  const attentionTotal = useMemo(
    () => connections.filter((c) => isAttentionStatus(c.status)).length,
    [connections],
  )

  const visibleItems = useMemo(() => {
    const matched = allItems.filter((item) => {
      if (filter === "connected" && item.connections.length === 0) return false
      if (filter === "plan" && !item.card.supportsPlan) return false
      if (filter === "checkin" && !item.card.supportsCheckin) return false
      if (filter === "local" && !item.card.isLocal) return false
      return matchesDirectoryQuery(item.card, trimmedQuery)
    })
    const connected: WallCardItem[] = []
    const unconnected: WallCardItem[] = []
    for (const item of matched) {
      if (item.connections.length > 0) connected.push(item)
      else unconnected.push(item)
    }
    return [...connected, ...unconnected]
  }, [allItems, filter, trimmedQuery])

  const importButton = isTauri ? (
    <Button kind="primary" size="md" icon="import" onClick={onImport}>
      从本机导入
    </Button>
  ) : (
    <Tooltip content="桌面运行时才能读取本机配置" side="left">
      <span className="inline-flex">
        <Button kind="primary" size="md" icon="import" disabled>
          从本机导入
        </Button>
      </span>
    </Tooltip>
  )

  const pickConnectTarget = (item: WallCardItem): ProviderId => {
    const attention = item.connections.find((c) => isAttentionStatus(c.status))
    const attentionId = attention ? connectionProviderId(attention) : null
    if (attentionId) return attentionId
    const connectedIds = [...new Set(item.connections.map((c) => connectionProviderId(c)).filter((id): id is ProviderId => id !== null))]
    if (connectedIds.length === 1) return connectedIds[0]
    return item.card.defaultProviderId
  }

  const openManage = (item: WallCardItem) => {
    const connectedIds = [...new Set(item.connections.map((c) => connectionProviderId(c)).filter((id): id is ProviderId => id !== null))]
    if (connectedIds.length === 1) {
      onManageAccounts({ providerId: connectedIds[0] })
      return
    }
    const primary = item.connections.find((c) => isAttentionStatus(c.status)) ?? item.connections[0]
    onManageAccounts(primary ? { connectionId: primary.id } : undefined)
  }

  return (
    <div className="@container flex min-w-0 flex-col gap-3.5 pb-2">
      <section className="flex flex-wrap items-center justify-between gap-3 rounded-jn-card border border-jn-line bg-jn-surface px-4 py-3.5 shadow-jn-surface">
        <div className="flex min-w-[240px] flex-1 flex-col gap-1">
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="text-[16px] font-bold tracking-tight text-jn-text">连接你的 AI 工具</h2>
            {loading && !connections.length ? (
              <span className="inline-flex items-center rounded-full bg-jn-well px-2.5 py-0.5 text-[11.5px] font-medium text-jn-text-3">
                正在读取连接
              </span>
            ) : (
              <button
                type="button"
                disabled={connections.length === 0}
                onClick={() => onManageAccounts()}
                className={cn(
                  "jn-interactive inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[11.5px] font-semibold",
                  connections.length > 0
                    ? "bg-jn-primary-wash text-jn-primary-ink hover:opacity-90"
                    : "cursor-default bg-jn-well text-jn-text-2",
                )}
              >
                <span className={cn("size-1.5 rounded-full", connections.length > 0 ? "bg-jn-primary" : "bg-jn-text-3")} />
                已连接 {connectedBrandCount} 家 · {connections.length} 个账号
              </button>
            )}
            {attentionTotal > 0 && (
              <button
                type="button"
                onClick={() => onManageAccounts()}
                className="jn-interactive inline-flex items-center gap-1.5 rounded-full bg-jn-warning-soft px-2.5 py-0.5 text-[11.5px] font-semibold text-jn-warning hover:opacity-90"
              >
                <span className="size-1.5 rounded-full bg-jn-warning" />
                {attentionTotal} 待处理
              </button>
            )}
          </div>
          <p className="text-xs text-jn-text-3">
            不再按账号、API 与本机硬拆分；同一品牌合为一卡，已连接自动置顶，点击按可用方式接入。
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button kind="soft" size="md" icon="sliders" onClick={() => onConnect("custom")}>
            自定义 / 中转
          </Button>
          {importButton}
        </div>
      </section>

      {error && (
        <Banner
          tone="danger"
          action={
            <Button kind="danger" size="sm" onClick={onRetry}>
              重新读取
            </Button>
          }
        >
          连接列表读取失败：{error}；账号数量暂不可用。
        </Banner>
      )}

      <div className="flex flex-wrap items-center gap-2.5">
        <Tabs
          style="segment"
          value={filter}
          onChange={setFilter}
          items={[
            { key: "all", label: `全部 ${baseCards.length}` },
            { key: "connected", label: `已连接 ${connectedBrandCount}` },
            { key: "plan", label: "套餐 / 订阅" },
            { key: "checkin", label: "可签到" },
            { key: "local", label: "本机服务" },
          ]}
        />
        <span className="hidden flex-1 @[760px]:block" />
        <Input
          size="md"
          icon="search"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="搜索供应商、协议或模型…"
          aria-label="搜索供应商"
          className="w-full shrink-0 @[620px]:w-[228px]"
        />
      </div>

      {visibleItems.length === 0 ? (
        <div className="flex flex-col items-center justify-center gap-3 rounded-jn-card border border-dashed border-jn-line bg-jn-surface/60 px-6 py-12 text-center">
          <p className="text-xs text-jn-text-3">
            {filter === "connected" && !trimmedQuery
              ? "还没有已连接的供应商。点任意厂商卡片、顶部「从本机导入」或「自定义 / 中转」即可接入。"
              : "没有匹配的供应商。也可以用「自定义 / 中转」接入任意 OpenAI / Anthropic 兼容地址。"}
          </p>
          <div className="flex flex-wrap items-center justify-center gap-2">
            {(filter !== "all" || trimmedQuery) && (
              <Button
                kind="soft"
                size="sm"
                onClick={() => {
                  setFilter("all")
                  setQuery("")
                }}
              >
                查看全部供应商
              </Button>
            )}
            <Button kind="ghost" size="sm" icon="sliders" onClick={() => onConnect("custom")}>
              自定义 / 中转
            </Button>
          </div>
        </div>
      ) : (
        <div className="grid grid-cols-1 gap-3 @[560px]:grid-cols-2 @[800px]:grid-cols-3 @[980px]:grid-cols-4">
          {visibleItems.map((item) => (
            <ProviderWallCard
              key={item.card.key}
              item={item}
              loading={loading || Boolean(error)}
              onConnect={() => onConnect(pickConnectTarget(item))}
              onManage={() => openManage(item)}
            />
          ))}
        </div>
      )}

      <footer className="flex flex-wrap items-center justify-between gap-2 rounded-jn-card border border-jn-line bg-jn-primary-wash/45 px-4 py-2.5 text-xs">
        <span className="flex min-w-0 items-center gap-2 text-jn-text-2">
          <Icon name="shield" size="sm" className="shrink-0 text-jn-primary" />
          <span className="min-w-0">
            API Key、控制面密钥与会话凭据均仅存本机后端，前端只显示掩码，不写入日志、统计导出和诊断报告。
          </span>
        </span>
        <button
          type="button"
          onClick={() => onManageAccounts()}
          className="jn-interactive inline-flex shrink-0 items-center gap-0.5 rounded-full px-2 py-0.5 font-semibold text-jn-primary-ink hover:bg-jn-primary-wash"
        >
          前往账号管理核对
          <Icon name="next" size="xs" />
        </button>
      </footer>
    </div>
  )
}

function ProviderWallCard({
  item,
  loading,
  onConnect,
  onManage,
}: {
  item: WallCardItem
  loading: boolean
  onConnect: () => void
  onManage: () => void
}) {
  const { card, connections, hasAuth, hasApi, attentionCount, pausedCount } = item
  const connected = connections.length > 0
  const isCustom = card.key === "custom"
  const allPaused = connected && pausedCount === connections.length
  const primary = connections.find((c) => c.status === "connected") ?? connections[0]

  const modeSummary = [hasAuth && "订阅", hasApi && "API Key"].filter(Boolean).join(" / ")
  const statusLine = connected
    ? attentionCount > 0
      ? `${attentionCount} 个连接需重新登录或更换密钥`
      : allPaused
        ? `${connections.length} 个连接已暂停查询`
        : `${modeSummary || "已连接"} · ${primary.baseName}`
    : null

  const capabilityTags: ReactNode[] = []
  if (!connected) {
    if (isCustom) {
      capabilityTags.push(<Tag key="oai">OpenAI 兼容</Tag>, <Tag key="ant">Anthropic 兼容</Tag>)
    } else {
      if (card.supportsSubscription) capabilityTags.push(<Tag key="sub">账号登录</Tag>)
      if (card.supportsApiKey) capabilityTags.push(<Tag key="api">API Key</Tag>)
      for (const cap of card.capabilityTags) {
        capabilityTags.push(
          <Tag
            key={cap}
            className={cap === "套餐额度" ? "bg-jn-primary-wash text-jn-primary-ink" : undefined}
          >
            {cap}
          </Tag>,
        )
      }
      if (card.supportsCheckin) {
        capabilityTags.push(<Tag key="checkin">可签到</Tag>)
      }
    }
  }

  return (
    <div
      className={cn(
        "flex min-w-0 flex-col gap-2.5 rounded-[18px] border bg-jn-surface p-3.5 shadow-jn-surface transition-colors",
        attentionCount > 0
          ? "border-jn-warning/75"
          : connected
            ? "border-jn-primary/65"
            : "border-jn-line hover:border-jn-text-3/40",
      )}
    >
      <div className="flex items-center gap-2.5">
        <span
          className={cn(
            "grid size-9 shrink-0 place-items-center rounded-xl",
            isCustom ? "bg-jn-primary-wash text-jn-primary" : "bg-jn-well",
          )}
        >
          {isCustom ? <Icon name="connect" size="md" /> : <PlatformLogo platform={card.logoId} size={20} />}
        </span>
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <div className="flex items-center gap-1.5">
            <span className="truncate text-[13.5px] font-bold text-jn-text">{card.name}</span>
            {card.editionLabels.length > 1 && (
              <span className="shrink-0 rounded-md bg-jn-well px-1.5 py-0.5 text-[10px] font-medium text-jn-text-3">
                双区
              </span>
            )}
          </div>
          <span className="truncate text-[11px] text-jn-text-3" title={card.summary}>
            {card.summary}
          </span>
        </div>
      </div>

      {connected ? (
        <div className="flex min-h-[24px] items-center gap-1.5">
          <span
            className={cn(
              "size-1.5 shrink-0 rounded-full",
              attentionCount > 0 ? "bg-jn-warning" : allPaused ? "bg-jn-text-3" : "bg-jn-primary",
            )}
          />
          <span
            className={cn(
              "min-w-0 flex-1 truncate text-[11.5px]",
              attentionCount > 0 ? "font-medium text-jn-warning" : "text-jn-text-2",
            )}
            title={statusLine ?? undefined}
          >
            {statusLine}
          </span>
        </div>
      ) : (
        <div className="flex min-h-[24px] flex-wrap items-center gap-1.5">{capabilityTags}</div>
      )}

      <div className="mt-auto flex items-center justify-between gap-2 border-t border-jn-line pt-2.5">
        {connected ? (
          <Tooltip content="前往账号管理查看详情与额度" side="top">
            <button
              type="button"
              onClick={onManage}
              className={cn(
                "jn-interactive inline-flex items-center gap-1.5 rounded-full px-2.5 py-1 text-[11.5px] font-semibold",
                attentionCount > 0
                  ? "bg-jn-warning-soft text-jn-warning hover:opacity-90"
                  : allPaused
                    ? "bg-jn-well text-jn-text-2 hover:bg-jn-line/50"
                    : "bg-jn-primary-wash text-jn-primary-ink hover:opacity-90",
              )}
            >
              <span
                className={cn(
                  "size-1.5 rounded-full",
                  attentionCount > 0 ? "bg-jn-warning" : allPaused ? "bg-jn-text-3" : "bg-jn-primary",
                )}
              />
              {attentionCount > 0 ? `${attentionCount} 待处理` : allPaused ? "已暂停" : `${connections.length} 个账号`}
            </button>
          </Tooltip>
        ) : (
          <span className="truncate text-[11.5px] text-jn-text-3">
            {!card.canConnect ? "待接入" : loading ? "读取中" : "未连接"}
          </span>
        )}

        <Button
          kind={attentionCount > 0 ? "soft" : connected ? "ghost" : "soft"}
          size="sm"
          icon={attentionCount > 0 ? "refresh" : "add"}
          disabled={!card.canConnect}
          onClick={onConnect}
        >
          {attentionCount > 0 ? "续期" : connected ? "添加" : "连接"}
        </Button>
      </div>
    </div>
  )
}
