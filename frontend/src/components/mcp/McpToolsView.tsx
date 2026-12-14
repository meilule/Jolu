import { useCallback, useEffect, useMemo, useState } from "react"
import { useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import { isTauri, listenEvent } from "@/lib/api"
import { queryCache } from "@/lib/queryCache"
import { EVENTS } from "@/lib/events"
import { mcpApi, type McpOverviewDto, type McpServerViewDto } from "@/lib/mcpApi"
import {
  EMPTY_MCP_FILTERS,
  MCP_TRANSPORT_FILTER_OPTIONS,
  filterMcpServers,
  hasMcpFilters,
  mcpRowStatus,
  mcpScopeSummary,
  mcpStats,
  mcpTargetSummary,
  mcpToolsSummary,
  mcpTransportLabel,
  type McpFilters,
} from "@/lib/mcpManager"
import { useToast } from "@/components/ui/Toast"
import { MenuFilter } from "@/components/usage/usageControls"
import { LoadingSurface } from "@/components/ui/LoadingSurface"
import { Icon, type IconName } from "@/icons"
import { Button, IconButton, Input, PageActions, StatusPill, Switch } from "@/ui"
import { McpDetailDrawer, type DrawerTab } from "./McpDetailDrawer"
import { McpHubModal } from "./McpHubModal"
import { McpImportDialog } from "./McpImportDialog"
import { McpProjectDialog } from "./McpProjectDialog"

function rowIcon(server: McpServerViewDto): { name: IconName; tone: string } {
  if (server.builtin) return { name: "search", tone: "bg-jn-primary-soft text-jn-primary-ink" }
  if (server.attention_count > 0) return { name: "database", tone: "bg-jn-warning-soft text-jn-warning" }
  if (!server.enabled) return { name: "openFolder", tone: "bg-jn-well text-jn-text-3" }
  if (server.transport === "http" || server.transport === "sse") return { name: "globe", tone: "bg-jn-info-soft text-jn-info" }
  return { name: "terminal", tone: "bg-jn-well text-jn-text-2" }
}

/**
 * 扩展与工具 · MCP 工具主视图（M-01 / M-04 / M-05 / M-07）：
 * 1 行筛选 + 克制的网关汇聚控制条 + 3 张汇总卡 + 1 张清爽列表。
 */
export function McpToolsView({ active, visible: pageVisible = active }: { active: boolean; visible?: boolean }) {
  const { t } = useI18n()
  const toast = useToast()
  const [data, setData] = useState<McpOverviewDto | null>(() => queryCache.get<McpOverviewDto>("mcp:overview"))
  const [loading, setLoading] = useState(() => !queryCache.get<McpOverviewDto>("mcp:overview"))
  const [refreshing, setRefreshing] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [filters, setFilters] = useState<McpFilters>(EMPTY_MCP_FILTERS)
  const [busyToggle, setBusyToggle] = useState<Set<string>>(new Set())
  const [hubBusy, setHubBusy] = useState(false)
  const [startingGw, setStartingGw] = useState(false)

  const [drawerOpen, setDrawerOpen] = useState(false)
  const [drawerTab, setDrawerTab] = useState<DrawerTab>("config")
  const [editingName, setEditingName] = useState<string | null>(null)
  const [importOpen, setImportOpen] = useState(false)
  const [hubModalOpen, setHubModalOpen] = useState(false)
  const [projectDialogOpen, setProjectDialogOpen] = useState(false)

  const load = useCallback((silent = false) => {
    if (!silent) setRefreshing(true)
    mcpApi.overview()
      .then((res) => { queryCache.set("mcp:overview", res); setData(res); setError(null) })
      .catch((err: unknown) => { setError(err instanceof Error ? err.message : String(err)) })
      .finally(() => { setLoading(false); setRefreshing(false) })
  }, [])

  useEffect(() => {
    if (!active) return
    load(true)
    if (!isTauri) return
    let stopped = false
    let unlisten = () => {}
    void listenEvent(EVENTS.LIBRARY_CHANGED, () => {
      if (!stopped) load(true)
    }).then((off) => {
      if (stopped) off()
      else unlisten = off
    })
    return () => {
      stopped = true
      unlisten()
    }
  }, [active, load])

  const servers = useMemo(() => data?.servers ?? [], [data])
  const agents = useMemo(() => data?.agents ?? [], [data])
  const projects = useMemo(() => data?.projects ?? [], [data])
  const hub = data?.hub ?? null
  const visible = useMemo(() => filterMcpServers(servers, filters), [servers, filters])
  const stats = useMemo(() => mcpStats(servers), [servers])
  const filtered = hasMcpFilters(filters)

  const editingServer = useMemo(
    () => (editingName ? servers.find((s) => s.name === editingName) ?? null : null),
    [editingName, servers],
  )

  const scopeOptions = useMemo(
    () => [
      { value: "all", label: t("全部作用域") },
      { value: "global", label: t("仅全局") },
      ...projects.map((p) => ({ value: p.path, label: t("项目 · {name}", { name: p.name }) })),
    ],
    [projects, t],
  )

  const agentOptions = useMemo(
    () => [{ value: "all", label: t("全部 Agent") }, ...agents.map((a) => ({ value: a.id, label: a.label }))],
    [agents, t],
  )

  const openEdit = (server: McpServerViewDto, tab: DrawerTab = "config") => {
    setEditingName(server.name)
    setDrawerTab(tab)
    setDrawerOpen(true)
  }

  const openCreate = () => {
    setEditingName(null)
    setDrawerTab("config")
    setDrawerOpen(true)
  }

  const handleToggleEnabled = async (server: McpServerViewDto, nextEnabled: boolean) => {
    setBusyToggle((prev) => new Set(prev).add(server.name))
    try {
      const res = await mcpApi.setEnabled(server.name, nextEnabled)
      setData((prev) =>
        prev
          ? { ...prev, servers: prev.servers.map((s) => (s.name === res.server.name ? res.server : s)) }
          : prev,
      )
      toast.success(
        nextEnabled ? t("已启用 {name}", { name: server.name }) : t("已停用 {name}", { name: server.name }),
        nextEnabled ? t("已恢复同步到已勾选的 Agent（写入前已自动备份）") : t("已从对应 Agent 移除条目，勾选目标已保留"),
      )
    } catch (err) {
      toast.danger(nextEnabled ? t("启用失败") : t("停用失败"), err instanceof Error ? err.message : String(err))
    } finally {
      setBusyToggle((prev) => {
        const next = new Set(prev)
        next.delete(server.name)
        return next
      })
    }
  }

  const handleToggleHub = async (nextEnabled: boolean) => {
    setHubBusy(true)
    try {
      const res = await mcpApi.hubSet(nextEnabled)
      toast.success(
        nextEnabled ? t("已开启网关汇聚（MCP Router）") : t("已关闭网关汇聚并恢复直连"),
        nextEnabled
          ? t("已接入 {count} 个 Agent（改写前已自动备份）", { count: res.hub.connected_agents })
          : t("已移除汇聚入口并恢复各 MCP 直连配置（改写前已自动备份）"),
      )
      load(true)
    } catch (err) {
      toast.danger(nextEnabled ? t("开启汇聚失败") : t("关闭汇聚失败"), err instanceof Error ? err.message : String(err))
    } finally {
      setHubBusy(false)
    }
  }

  const handleStartGateway = async () => {
    setStartingGw(true)
    try {
      await mcpApi.startGateway()
      toast.success(t("已启动模型路由网关"), t("网关汇聚 MCP 入口现已恢复可用"))
      load(true)
    } catch (err) {
      toast.danger(t("启动网关失败"), err instanceof Error ? err.message : String(err))
    } finally {
      setStartingGw(false)
    }
  }

  const hubEnabled = hub?.enabled ?? false
  const hubOffline = hubEnabled && !(hub?.gateway_running ?? false)

  return (
    <div className="flex w-full flex-col gap-3">
      <PageActions active={pageVisible}>
        <Button kind="ghost" size="sm" icon="download" onClick={() => setImportOpen(true)}>
          {t("从本机导入")}
        </Button>
        <Button kind="primary" size="sm" icon="add" onClick={openCreate}>
          {t("添加 MCP")}
        </Button>
      </PageActions>

      {/* 工具条 */}
      <div className="flex flex-wrap items-center gap-2">
        <MenuFilter
          trailingChevron
          label={t("作用域筛选")}
          value={filters.scope}
          options={scopeOptions}
          onChange={(v) => setFilters((f) => ({ ...f, scope: v }))}
        />
        <MenuFilter
          trailingChevron
          label={t("Agent 筛选")}
          value={filters.agent}
          options={agentOptions}
          onChange={(v) => setFilters((f) => ({ ...f, agent: v }))}
        />
        <MenuFilter
          trailingChevron
          label={t("连接方式筛选")}
          value={filters.transport}
          options={MCP_TRANSPORT_FILTER_OPTIONS.map((o) => ({ ...o, label: t(o.label) }))}
          onChange={(v) => setFilters((f) => ({ ...f, transport: v as McpFilters["transport"] }))}
        />
        <div className="relative min-w-[190px] max-w-[280px] flex-1">
          <Input
            size="md"
            icon="search"
            value={filters.search}
            onChange={(e) => setFilters((f) => ({ ...f, search: e.target.value }))}
            placeholder={t("搜索名称、用途或子工具")}
            aria-label={t("搜索 MCP 工具")}
            className="bg-jn-surface shadow-jn-surface"
          />
          {filters.search && (
            <button
              type="button"
              aria-label={t("清除搜索")}
              onClick={() => setFilters((f) => ({ ...f, search: "" }))}
              className="absolute top-1/2 right-2.5 grid size-5 -translate-y-1/2 place-items-center rounded-full text-jn-text-3 hover:bg-jn-well hover:text-jn-text"
            >
              <Icon name="close" size="xs" />
            </button>
          )}
        </div>
        <span className="flex-1" />
        <Button kind="ghost" size="sm" icon="openFolder" onClick={() => setProjectDialogOpen(true)}>
          {t("项目目录")}
        </Button>
        <IconButton
          kind="surface"
          size="md"
          icon="refresh"
          label={t("重新扫描配置状态")}
          disabled={refreshing}
          onClick={() => load(false)}
        />
      </div>

      {/* 网关汇聚（MCP Router）控制条（M-05 / M-07 离线降级态） */}
      {hub && (
        <section
          data-mcp-hub-bar
          className={cn(
            "flex flex-wrap items-center justify-between gap-3 rounded-[20px] border bg-jn-surface px-[18px] py-3 shadow-jn-surface transition-colors",
            hubOffline ? "border-jn-warning" : "border-jn-line",
          )}
        >
          <div className="flex min-w-0 items-center gap-3">
            <span
              aria-hidden
              className={cn(
                "grid size-[38px] shrink-0 place-items-center rounded-[12px]",
                hubOffline
                  ? "bg-jn-warning-soft text-jn-warning"
                  : hubEnabled
                    ? "bg-jn-primary-soft text-jn-primary-ink"
                    : "bg-jn-well text-jn-text-2",
              )}
            >
              <Icon name={hubOffline ? "warning" : "navGateway"} size="md" />
            </span>
            <div className="flex min-w-0 flex-col gap-0.5">
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-[13.5px] font-bold text-jn-text">{t("网关汇聚（MCP Router）")}</span>
                <StatusPill tone={!hubEnabled ? "muted" : hubOffline ? "warning" : "success"}>
                  {!hubEnabled
                    ? t("未开启 · 默认直连")
                    : hubOffline
                      ? t("网关未运行 · 汇聚暂不可用")
                      : t("运行中 · {count} 个共享进程", { count: hub.running_processes })}
                </StatusPill>
              </div>
              <p className="truncate text-[11.5px] text-jn-text-3">
                {hubOffline
                  ? t("模型路由网关已停止，已接入汇聚的 MCP 暂不可调用；可一键启动网关或切回直连")
                  : hubEnabled
                    ? t("{count} 个 Agent 共用 1 个本地汇聚入口，改配置与屏蔽子工具秒生效；依赖目录的条目可保持直连", { count: agents.length })
                    : t("开启后多 Agent 共用同一后台进程，改配置、启停与单工具屏蔽秒生效，无需反复重写文件")}
              </p>
            </div>
          </div>

          <div className="flex shrink-0 items-center gap-2.5">
            {hubOffline && (
              <Button kind="primary" size="sm" icon="play" loading={startingGw} onClick={() => void handleStartGateway()}>
                {t("启动网关")}
              </Button>
            )}
            <Button kind="ghost" size="sm" icon="sliders" onClick={() => setHubModalOpen(true)}>
              {t("接入状态 ({count})", { count: hubEnabled ? hub.connected_agents : agents.length })}
            </Button>
            <Switch
              checked={hubEnabled}
              disabled={hubBusy}
              aria-label={t("开启网关汇聚")}
              onChange={(next) => void handleToggleHub(next)}
            />
          </div>
        </section>
      )}

      {/* 3 张轻盈汇总卡 */}
      <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-3">
        <McpStatCard
          icon="blocks"
          tone="neutral"
          value={data ? stats.total : null}
          label={t("已收录")}
          note={data ? t("全局 {global} · 项目 {project}", { global: stats.globalCount, project: stats.projectCount }) : t("正在读取库内条目")}
        />
        <McpStatCard
          icon={hubEnabled ? "navGateway" : "success"}
          tone="primary"
          value={data ? stats.enabledCount : null}
          label={t("已启用")}
          note={
            data
              ? hubEnabled
                ? t("{hub} 个汇聚共享 · {direct} 个保持直连", { hub: stats.hubCount, direct: stats.directCount })
                : t("已分发至 {count} 个 Agent", { count: stats.syncedAgentsCount })
              : t("同步状态加载中")
          }
        />
        {stats.attentionCount > 0 ? (
          <McpStatCard
            icon="warning"
            tone="warning"
            value={data ? stats.attentionCount : null}
            label={t("待留意")}
            note={data ? stats.attentionNote : t("正在核对配置哈希")}
          />
        ) : (
          <McpStatCard
            icon="sliders"
            tone="info"
            value={data ? stats.availableToolsCount : null}
            label={t("可用子工具")}
            note={data ? (stats.blockedToolsCount > 0 ? t("已屏蔽 {count} 个高风险/冗余工具", { count: stats.blockedToolsCount }) : t("在抽屉内可逐项拉取与屏蔽")) : t("读取中")}
          />
        )}
      </div>

      {error && (
        <div role="alert" className="flex items-center justify-between gap-3 rounded-[14px] bg-jn-danger-soft px-4 py-2.5 text-xs text-jn-danger">
          <span className="min-w-0 truncate">{t("读取 MCP 配置失败：{error}", { error })}</span>
          <Button size="sm" kind="danger" onClick={() => load(false)}>{t("重试")}</Button>
        </div>
      )}

      {/* 列表卡 */}
      {!data && loading ? (
        <LoadingSurface layout="table" label={t("正在读取 MCP 工具库")} />
      ) : (
        <section className="flex flex-col gap-2 rounded-jn-card border border-jn-line bg-jn-surface px-[18px] pt-3.5 pb-4 shadow-jn-surface">
          <div className="hidden h-[30px] items-center gap-3 px-3 text-xs font-medium text-jn-text-3 md:flex">
            <span className="min-w-0 flex-1">{t("MCP 工具", undefined, "mcp.col")}</span>
            <span className="w-[96px] shrink-0">{t("生效范围")}</span>
            <span className="w-[100px] shrink-0">{hubEnabled ? t("接入方式") : t("连接方式", undefined, "mcp.transport")}</span>
            <span className="w-[138px] shrink-0">{hubEnabled ? t("子工具") : t("同步目标")}</span>
            <span className="w-[112px] shrink-0">{t("状态")}</span>
            <span className="w-[56px] shrink-0">{t("启用")}</span>
            <span className="w-[88px] shrink-0" />
          </div>

          {visible.length === 0 ? (
            <div className="flex flex-col items-start gap-2.5 rounded-[16px] bg-jn-well px-5 py-6">
              <span className="text-[13px] font-semibold text-jn-text">
                {filtered ? t("没有匹配的 MCP 工具") : t("尚未收录 MCP 工具")}
              </span>
              <span className="text-xs text-jn-text-3">
                {filtered ? t("试试清空筛选条件，或更换关键词。") : t("可从本机已有 Agent 导入，或直接添加一个新的 MCP 工具。")}
              </span>
              {filtered ? (
                <Button kind="ghost" size="sm" icon="retry" onClick={() => setFilters(EMPTY_MCP_FILTERS)}>
                  {t("清空筛选")}
                </Button>
              ) : (
                <div className="flex gap-2">
                  <Button kind="ghost" size="sm" icon="download" onClick={() => setImportOpen(true)}>{t("从本机导入")}</Button>
                  <Button kind="primary" size="sm" icon="add" onClick={openCreate}>{t("添加 MCP")}</Button>
                </div>
              )}
            </div>
          ) : (
            <div className="flex flex-col gap-1.5" data-mcp-list>
              {visible.map((server, idx) => {
                const alt = idx % 2 === 0
                const iconMeta = rowIcon(server)
                const status = mcpRowStatus(server)
                const scopeInfo = mcpScopeSummary(server)
                const targetInfo = mcpTargetSummary(server)
                const toolsInfo = mcpToolsSummary(server)
                const busy = busyToggle.has(server.name)

                return (
                  <div
                    key={server.name}
                    onClick={() => openEdit(server, "config")}
                    className={cn(
                      "group flex min-h-[60px] cursor-pointer items-center gap-3 rounded-[16px] px-3 py-2 transition-colors",
                      alt ? "bg-jn-well hover:bg-jn-well/80" : "bg-jn-surface hover:bg-jn-well/50",
                    )}
                  >
                    {/* 名称与简介 */}
                    <div className="flex min-w-0 flex-1 items-center gap-3">
                      <span
                        aria-hidden
                        className={cn(
                          "grid size-[34px] shrink-0 place-items-center rounded-[11px]",
                          alt ? "bg-jn-surface" : iconMeta.tone,
                          alt && (server.builtin ? "text-jn-primary-ink" : server.attention_count > 0 ? "text-jn-warning" : "text-jn-text-2"),
                        )}
                      >
                        <Icon name={iconMeta.name} size="sm" />
                      </span>
                      <div className="flex min-w-0 flex-col gap-0.5">
                        <span className={cn("truncate text-[13.5px] font-semibold", server.enabled ? "text-jn-text" : "text-jn-text-2")}>
                          {server.name}
                        </span>
                        <span className="truncate text-[11.5px] text-jn-text-3">
                          {server.note || (server.transport === "stdio" ? `${server.command} ${server.args.join(" ")}` : server.url)}
                        </span>
                      </div>
                    </div>

                    {/* 生效范围 */}
                    <div className="hidden w-[96px] shrink-0 items-center gap-1 md:flex">
                      {scopeInfo.isProject && <Icon name="folder" size="xs" className="shrink-0 text-jn-info" />}
                      <span className={cn("truncate text-xs", scopeInfo.isProject ? "font-semibold text-jn-info" : "font-medium text-jn-text-2")}>
                        {scopeInfo.label}
                      </span>
                    </div>

                    {/* 接入方式 / 连接方式 */}
                    <div className="hidden w-[100px] shrink-0 items-center gap-1.5 md:flex">
                      {hubEnabled ? (
                        <>
                          <span
                            aria-hidden
                            className={cn("size-1.5 shrink-0 rounded-full", server.effective_mode === "hub" ? "bg-jn-primary" : "bg-jn-text-3")}
                          />
                          <span className={cn("truncate text-xs", server.effective_mode === "hub" ? "font-semibold text-jn-primary-ink" : "font-medium text-jn-text-2")}>
                            {server.effective_mode === "hub" ? t("网关汇聚") : t("保持直连")}
                          </span>
                        </>
                      ) : (
                        <span className={cn("truncate text-[12.5px] font-medium", server.enabled ? "text-jn-text-2" : "text-jn-text-3")}>
                          {mcpTransportLabel(server)}
                        </span>
                      )}
                    </div>

                    {/* 子工具 / 同步目标 */}
                    <div className="hidden w-[138px] shrink-0 items-center gap-1.5 md:flex">
                      {hubEnabled ? (
                        <span className={cn("truncate text-xs", toolsInfo.highlighted ? "font-semibold text-jn-text" : "text-jn-text-3")}>
                          {toolsInfo.text}
                        </span>
                      ) : (
                        <>
                          {targetInfo.dots.length > 0 && (
                            <span className="flex items-center gap-1" aria-hidden>
                              {targetInfo.dots.map((dotClass, i) => (
                                <span key={i} className={cn("size-[7px] rounded-full", dotClass)} />
                              ))}
                            </span>
                          )}
                          <span className={cn("truncate text-xs font-medium", targetInfo.muted ? "text-jn-text-3" : "text-jn-text-2")}>
                            {targetInfo.text}
                          </span>
                        </>
                      )}
                    </div>

                    {/* 状态 */}
                    <div className="w-[112px] shrink-0">
                      <StatusPill tone={status.tone}>{status.label}</StatusPill>
                    </div>

                    {/* 启用开关 */}
                    <div className="w-[56px] shrink-0" onClick={(e) => e.stopPropagation()}>
                      <Switch
                        checked={server.enabled}
                        disabled={busy}
                        aria-label={t("启用 {name}", { name: server.name })}
                        onChange={(checked) => void handleToggleEnabled(server, checked)}
                      />
                    </div>

                    {/* 操作 */}
                    <div className="flex w-[88px] shrink-0 items-center justify-end gap-1.5" onClick={(e) => e.stopPropagation()}>
                      <Button
                        kind={status.actionKind === "config" ? "ghost" : "soft"}
                        size="sm"
                        className={status.actionKind === "config" && alt ? "bg-jn-surface hover:bg-jn-surface/80" : undefined}
                        onClick={() => openEdit(server, status.actionKind === "tools" ? "scope" : "config")}
                      >
                        {status.actionLabel}
                      </Button>
                    </div>
                  </div>
                )
              })}
            </div>
          )}

          {/* 列表底注 */}
          <footer className="mt-2 flex flex-wrap items-center justify-between gap-2 border-t border-jn-line px-2 pt-3 text-[11.5px] text-jn-text-3">
            <span className="flex items-center gap-1.5">
              <Icon name="shield" size="xs" className="shrink-0" />
              <span>
                {hubEnabled && hub
                  ? t("汇聚地址：{url} · 局域网远端仅允许调用远程 HTTP MCP", { url: hub.hub_url_template })
                  : t("支持全局与项目级配置 · 凭证仅使用环境变量引用 · 写入前自动备份")}
              </span>
            </span>
            <span>
              {hubEnabled ? t("关闭汇聚可随时退回直连") : t("支持 Claude Code、Codex 等 {count} 个工具", { count: agents.length })}
              {!isTauri && ` · ${t("示例数据")}`}
            </span>
          </footer>
        </section>
      )}

      <McpDetailDrawer
        open={drawerOpen}
        initialTab={drawerTab}
        server={editingServer}
        agents={agents}
        projects={projects}
        hub={hub}
        backupDir={data?.backup_dir ?? "gateway-backups/"}
        onClose={() => setDrawerOpen(false)}
        onChanged={() => load(true)}
      />

      <McpImportDialog
        open={importOpen}
        onClose={() => setImportOpen(false)}
        onImported={() => load(true)}
      />

      <McpHubModal
        open={hubModalOpen}
        hub={hub}
        onClose={() => setHubModalOpen(false)}
        onChanged={() => load(true)}
      />

      <McpProjectDialog
        open={projectDialogOpen}
        projects={projects}
        onClose={() => setProjectDialogOpen(false)}
        onSaved={() => load(true)}
      />
    </div>
  )
}

function McpStatCard({
  icon,
  tone,
  value,
  label,
  note,
}: {
  icon: IconName
  tone: "neutral" | "primary" | "warning" | "info"
  value: number | null
  label: string
  note: string
}) {
  const iconBox = tone === "primary"
    ? "bg-jn-primary-soft text-jn-primary-ink"
    : tone === "warning"
      ? "bg-jn-warning-soft text-jn-warning"
      : tone === "info"
        ? "bg-jn-info-soft text-jn-info"
        : "bg-jn-well text-jn-text-2"
  return (
    <section className="flex min-h-[82px] items-center gap-3.5 rounded-jn-card border border-jn-line bg-jn-surface px-[18px] py-3.5 shadow-jn-surface">
      <span aria-hidden className={cn("grid size-[42px] shrink-0 place-items-center rounded-[14px]", iconBox)}>
        <Icon name={icon} size="lg" />
      </span>
      <span className="flex min-w-0 flex-col gap-0.5">
        <span className="flex items-baseline gap-1.5">
          <span className={cn("tnum font-mono text-[22px] font-bold leading-none", tone === "warning" ? "text-jn-warning" : "text-jn-text")}>
            {value ?? "—"}
          </span>
          <span className="text-[12.5px] font-medium text-jn-text-2">{label}</span>
        </span>
        <span className="truncate text-[11.5px] text-jn-text-3">{note}</span>
      </span>
    </section>
  )
}
