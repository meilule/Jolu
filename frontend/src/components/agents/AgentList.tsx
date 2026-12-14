import { useMemo, useState } from "react"
import { AGENT_FILTERS, agentGridRows, isCustomAgent, isDirectWiredRow, relayListSections, relayOverviewCounts, type AgentFilter, type AgentRow } from "@/lib/agentPage"
import { canRunAgentUpdate, formatVersionTag, isAgentUpdateAvailable } from "@/lib/opsSettings"
import type { AgentVersionRow } from "@/lib/settingsApi"
import { cn } from "@/lib/utils"
import { Icon } from "@/icons"
import { Collapse, TactileButton } from "@/motion"
import { AgentBadge } from "./AgentBadge"
import type { AgentSceneProps } from "./agentScene"
import { Button, Input, StatusPill, Switch as JnSwitch, Tabs, type StatusTone } from "@/ui"
import { useI18n, translateDynamic } from "@/i18n"

/**
 * Agent 页 · 单一卡片网格视图（核心默认实现，消费 `AgentSceneProps` 契约）。
 *
 * 布局层次（自顶向下）：
 * 1. **路由概览条**：本机路由运行态/端口、已接入占比、今日路由总量与可点击配置漂移告警；
 * 2. **筛选与搜索行**：全部 / 已接入 / 可接入大分段 + 隐藏恢复入口 + 搜索；
 * 3. **分组工具卡片栅格**：按「已接入」与「可接入」分区展示，按容器宽度自适应 1/2/3/4 列；
 * 4. **暂不能接入**可折叠区 + 底部接入安全提示。
 *
 * 点击卡片或「详细 ›」统一由宿主切换至二级整页详情（带工具快切），不挤压列表网格。
 */
export function AgentDirectory({
  rows,
  versions,
  routesByAgent,
  routing,
  port,
  selected,
  modelsCount,
  tierCount,
  busy,
  filter,
  onFilter,
  search,
  onSearch,
  hidden,
  showHidden,
  onShowHidden,
  onSelect,
  onToggle,
  onRewire,
  onOpenDirect,
  updatingAgent,
  onUpdateAgent,
}: AgentSceneProps) {
  const { t, intlLocale } = useI18n()
  const [blockedOpen, setBlockedOpen] = useState(false)

  const versionMap = useMemo(() => {
    const map = new Map<string, AgentVersionRow>()
    for (const item of versions) {
      if (item.found) map.set(item.agent, item)
    }
    return map
  }, [versions])

  const updatableRows = useMemo(
    () => rows.filter((row) => isAgentUpdateAvailable(versionMap.get(row.agent))),
    [rows, versionMap],
  )

  const grid = agentGridRows(rows, filter, search, hidden, showHidden)
  const allGrid = useMemo(
    () => (filter === "all" ? grid : agentGridRows(rows, "all", search, hidden, showHidden)),
    [filter, grid, rows, search, hidden, showHidden],
  )
  const { relayCount, directCount, supportedTotal } = useMemo(() => relayOverviewCounts(rows), [rows])
  const counts: Record<AgentFilter, number> = {
    all: allGrid.rows.length + allGrid.blocked.length,
    wired: relayCount,
    available: rows.filter((row) => row.group === "available").length,
  }

  const wiredAll = useMemo(() => rows.filter((row) => row.group === "wired"), [rows])
  const driftRows = useMemo(
    () => wiredAll.filter((row) => row.tone === "danger" || Boolean(row.wiring?.drift && row.wiring.drift !== "model_changed")),
    [wiredAll],
  )
  const totalTodayRoutes = useMemo(() => {
    if (!routesByAgent) return null
    return Object.values(routesByAgent).reduce((sum, n) => sum + (Number.isFinite(n) ? n : 0), 0)
  }, [routesByAgent])

  const { relayCards, directCards, availableCards } = useMemo(
    () => relayListSections(grid.rows, filter),
    [grid.rows, filter],
  )
  const isEmpty = filter === "wired"
    ? relayCards.length === 0
    : filter === "available"
      ? availableCards.length === 0
      : grid.rows.length === 0

  const renderGrid = (items: AgentRow[]) => (
    <div className="grid grid-cols-1 gap-3.5 @[640px]:grid-cols-2 @[940px]:grid-cols-3 @[1360px]:grid-cols-4">
      {items.map((row) => (
        <ToolCard
          key={row.agent}
          row={row}
          versionInfo={versionMap.get(row.agent) ?? null}
          todayRoutes={routesByAgent ? (routesByAgent[row.agent] ?? 0) : null}
          selected={selected === row.agent}
          modelsCount={modelsCount}
          tierCount={tierCount}
          busy={busy}
          updating={updatingAgent === row.agent}
          anyUpdating={Boolean(updatingAgent)}
          onSelect={() => onSelect(row.agent)}
          onOpenDirect={onOpenDirect ? () => onOpenDirect(row.agent) : undefined}
          onToggle={() => onToggle(row)}
          onRewire={() => onRewire(row.agent)}
          onUpdate={onUpdateAgent ? () => onUpdateAgent(row.agent) : undefined}
        />
      ))}
    </div>
  )

  return (
    // 子元素必须 shrink-0：flex-col 默认允许压缩，压缩后内容溢出被裁、滚动容器反而不触发滚动
    <div className="@container flex min-h-0 min-w-0 flex-1 flex-col gap-3.5 overflow-y-auto px-0.5 pb-3 pt-0.5 [&>*]:shrink-0">
      {/* 1 · 路由状态与概览条（单行紧凑，不与下方卡片形成套娃外框） */}
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-[18px] border border-jn-line bg-jn-surface px-4 py-2.5 shadow-jn-surface">
        <div className="flex min-w-0 flex-wrap items-center gap-2.5">
          <span className="whitespace-nowrap text-[14px] font-bold text-jn-text">
            {t("将各工具接入本机模型路由，统一使用模型池、轮替与多档位")}
          </span>
          <span className={cn(
            "inline-flex h-6 items-center gap-1.5 rounded-full px-2.5 text-[11px] font-semibold",
            routing ? "bg-jn-primary-soft text-jn-primary-ink" : "bg-jn-well text-jn-text-3",
          )}>
            <span className={cn("size-1.5 rounded-full", routing ? "bg-jn-primary" : "bg-jn-text-3")} />
            {routing ? (port ? t("本机路由 :{port} · 中转中", { port }) : t("本机路由 · 中转中")) : t("中转未开启")}
          </span>
        </div>
        <span className="min-w-0 flex-1" />
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="inline-flex h-[26px] items-center gap-1 rounded-full border border-jn-line bg-jn-well px-2.5 text-[11px] text-jn-text-2">
            {t("已接入")}
            <b className="tnum font-bold text-jn-text">{relayCount}</b>
            <span className="text-jn-text-3">/ {Math.max(supportedTotal, relayCount)}</span>
          </span>
          {directCount > 0 && (
            <button
              type="button"
              onClick={() => onOpenDirect?.()}
              className="jn-interactive inline-flex h-[26px] items-center gap-1 rounded-full border border-jn-mint-2 bg-jn-primary-wash px-2.5 text-[11px] font-semibold text-jn-primary-ink hover:bg-jn-primary-soft"
            >
              <Icon name="connect" size="xs" />
              {t("另有 {count} 个在直连 →", { count: directCount })}
            </button>
          )}
          {totalTodayRoutes !== null && (
            <span className="inline-flex h-[26px] items-center gap-1 rounded-full border border-jn-line bg-jn-well px-2.5 text-[11px] text-jn-text-2">
              {t("今日路由")}
              <b className="tnum font-bold text-jn-text">{totalTodayRoutes.toLocaleString(intlLocale)}</b>
              {t("次", undefined, "calls")}
            </span>
          )}
          {driftRows.length > 0 && (
            <button
              type="button"
              onClick={() => onSelect(driftRows[0].agent)}
              className="jn-interactive inline-flex h-[26px] items-center gap-1.5 rounded-full border border-jn-danger/25 bg-jn-danger-soft px-2.5 text-[11px] font-semibold text-jn-danger"
            >
              <span className="size-1.5 rounded-full bg-jn-danger" />
              {driftRows.length === 1
                ? t("{name} 配置异常", { name: driftRows[0].name })
                : t("{count} 处配置异常", { count: driftRows.length })}
              <Icon name="next" size="xs" />
            </button>
          )}
          {updatableRows.length > 0 && (
            <button
              type="button"
              onClick={() => onSelect(updatableRows[0].agent)}
              className="jn-interactive inline-flex h-[26px] items-center gap-1.5 rounded-full border border-jn-warning/30 bg-jn-warning-soft px-2.5 text-[11px] font-semibold text-jn-warning-ink"
            >
              <Icon name="update" size="xs" />
              {updatableRows.length === 1
                ? t("{name} 有新版本", { name: updatableRows[0].name })
                : t("{count} 个工具官方有更新", { count: updatableRows.length })}
              <Icon name="next" size="xs" />
            </button>
          )}
        </div>
      </div>

      {/* 2 · 筛选分段 + 隐藏恢复 + 搜索 */}
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <Tabs
          style="segment-lg"
          value={filter}
          onChange={onFilter}
          items={AGENT_FILTERS.map((item) => ({ key: item.id, label: `${t(item.label)} ${counts[item.id]}` }))}
        />
        {(grid.hiddenCount > 0 || showHidden) && (
          <Button kind="ghost" size="sm" icon="eyeOff" aria-pressed={showHidden} onClick={() => onShowHidden(!showHidden)}>
            {showHidden ? t("收起已隐藏") : t("已隐藏 {count}", { count: grid.hiddenCount })}
          </Button>
        )}
        <span className="min-w-0 flex-1" />
        <Input
          size="md"
          icon="search"
          value={search}
          onChange={(event) => onSearch(event.target.value)}
          placeholder={t("搜索工具、路径或模型")}
          aria-label={t("搜索工具")}
          className="w-[216px] shrink-0"
        />
      </div>

      {/* 3 · 分组卡片栅格（已接入 / 当前直连中 / 可接入） */}
      {isEmpty ? (
        <div className="flex flex-col items-center gap-2 rounded-jn-card border border-dashed border-jn-line bg-jn-surface px-4 py-10 text-center">
          <span className="text-[13px] font-medium text-jn-text-2">
            {search ? t("没有匹配「{search}」的工具", { search }) : filter === "wired" ? t("还没有接入模型路由的工具") : t("这个筛选下没有工具")}
          </span>
          <div className="flex flex-wrap items-center justify-center gap-2">
            {!search && filter === "wired" && directCount > 0 && onOpenDirect && (
              <Button kind="soft" size="sm" icon="connect" onClick={() => onOpenDirect()}>
                {t("另有 {count} 个在直连 →", { count: directCount })}
              </Button>
            )}
            {(search || filter !== "all") && (
              <Button kind="ghost" size="sm" onClick={() => { onSearch(""); onFilter("all") }}>
                {t("显示全部工具")}
              </Button>
            )}
          </div>
        </div>
      ) : filter === "all" ? (
        <div className="flex flex-col gap-4">
          {relayCards.length > 0 && (
            <section className="flex flex-col gap-2.5" aria-label={t("已接入工具")}>
              <SectionHeader
                title={t("已接入")}
                count={relayCards.length}
                tone="active"
                note={t("配置实时受 Jolu 托管，断开时逐键还原")}
              />
              {renderGrid(relayCards)}
            </section>
          )}
          {directCards.length > 0 && (
            <section className="flex flex-col gap-2.5" aria-label={t("当前直连中")}>
              <SectionHeader
                title={t("当前直连中")}
                count={directCards.length}
                tone="neutral"
                note={t("不经过本机模型路由；点开关可切换到路由转发，或前往直连页管理")}
              />
              {renderGrid(directCards)}
            </section>
          )}
          {availableCards.length > 0 && (
            <section className="flex flex-col gap-2.5" aria-label={t("可接入工具")}>
              <SectionHeader
                title={t("可接入")}
                count={availableCards.length}
                tone="neutral"
                note={t("点开关直接接入本机模型路由，或点卡片预览改动")}
              />
              {renderGrid(availableCards)}
            </section>
          )}
        </div>
      ) : (
        renderGrid(filter === "wired" ? relayCards : availableCards)
      )}

      {/* 4 · 暂不能接入折叠条 */}
      {grid.blocked.length > 0 && (
        <div className="flex flex-col overflow-hidden rounded-[16px] border border-jn-line bg-jn-surface shadow-jn-surface">
          <TactileButton
            variant="control"
            type="button"
            aria-expanded={blockedOpen}
            onClick={() => setBlockedOpen((value) => !value)}
            className="jn-interactive flex h-11 shrink-0 items-center gap-2.5 bg-jn-well px-4 text-left"
          >
            <Icon name="expand" size="sm" className={cn("jn-chevron shrink-0 text-jn-text-3", !blockedOpen && "-rotate-90")} />
            <span className="text-[12.5px] font-semibold text-jn-text">{t("暂不能接入")}</span>
            <span className="tnum rounded-full border border-jn-line bg-jn-surface px-2 py-0.5 text-[11px] font-semibold text-jn-text-3">
              {grid.blocked.length}
            </span>
            <span className="flex-1" />
            <span className="text-[11px] text-jn-text-3">{blockedOpen ? t("收起") : t("查看原因")}</span>
          </TactileButton>
          <Collapse open={blockedOpen}>
            <div className="grid grid-cols-1 gap-2.5 bg-jn-surface p-3 @[640px]:grid-cols-2 @[940px]:grid-cols-3 @[1360px]:grid-cols-4">
              {grid.blocked.map((row) => (
                <div key={row.agent} className="flex items-center gap-3 rounded-[14px] border border-jn-line px-3.5 py-2.5">
                  <AgentBadge agent={row.agent} name={row.name} size={34} />
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="truncate text-[13px] font-semibold text-jn-text">{row.name}</span>
                    <span className="truncate text-[11px] text-jn-text-3" title={row.subtitle}>{row.subtitle}</span>
                  </span>
                </div>
              ))}
            </div>
          </Collapse>
        </div>
      )}

      {/* 5 · 接入安全提示 */}
      <div className="flex items-center gap-2 px-0.5 text-[11px] text-jn-text-3">
        <Icon name="shield" size="sm" className="shrink-0" />
        <span>{t("开启前预览配置改动，关闭时可逐键还原 Jolu 管理的字段。")}</span>
      </div>
    </div>
  )
}

function SectionHeader({
  title,
  count,
  tone,
  note,
}: {
  title: string
  count: number
  tone: "active" | "neutral"
  note: string
}) {
  return (
    <div className="flex flex-wrap items-center gap-2 px-0.5">
      <span className={cn(
        "size-2 shrink-0 rounded-full",
        tone === "active" ? "bg-jn-primary shadow-[0_0_0_3px_var(--jn-primary-soft)]" : "bg-jn-text-3 shadow-[0_0_0_3px_var(--jn-well)]",
      )} />
      <span className="text-[12.5px] font-bold text-jn-text">{title}</span>
      <span className={cn(
        "tnum inline-grid h-5 min-w-5 place-items-center rounded-full px-1.5 text-[11px] font-bold",
        tone === "active" ? "bg-jn-primary-soft text-jn-primary-ink" : "border border-jn-line bg-jn-well text-jn-text-2",
      )}>
        {count}
      </span>
      <span className="ml-auto hidden text-[11px] text-jn-text-3 @[680px]:inline">{note}</span>
    </div>
  )
}

/** 单张工具卡：头部（标识 + 名称 + 版本 + 路径 + 开关）→ 中部摘要舱（默认模型 + 今日路由 + 档位说明）→ 底栏（状态 + 就地修复 + 详细）。 */
function ToolCard({
  row,
  versionInfo,
  todayRoutes,
  selected,
  modelsCount,
  tierCount,
  busy,
  updating,
  anyUpdating,
  onSelect,
  onOpenDirect,
  onToggle,
  onRewire,
  onUpdate,
}: {
  row: AgentRow
  versionInfo: AgentVersionRow | null
  todayRoutes: number | null
  selected?: boolean
  modelsCount: number
  tierCount: number
  busy: boolean
  updating: boolean
  anyUpdating: boolean
  onSelect: () => void
  onOpenDirect?: () => void
  onToggle: () => void
  onRewire: () => void
  onUpdate?: () => void
}) {
  const { t } = useI18n()
  const wired = row.group === "wired"
  const isDirect = isDirectWiredRow(row)
  const isRelay = wired && !isDirect
  const claude = row.agent === "claude-code"
  const model = row.wiring?.current_resolved || row.wiring?.current_model || ""
  const configPath = row.configPath ?? row.wiring?.config_path ?? null
  const canInlineRepair = wired && row.tone === "danger" && (Boolean(row.wiring?.drift) || isCustomAgent(row.agent))
  const versionTag = formatVersionTag(versionInfo?.version)
  const latestTag = formatVersionTag(versionInfo?.latest_version)
  const hasUpdate = isAgentUpdateAvailable(versionInfo)
  const canAutoUpdate = hasUpdate && canRunAgentUpdate(versionInfo) && Boolean(onUpdate)
  const statusTone: StatusTone = !wired
    ? (row.supported ? "neutral" : "muted")
    : row.tone === "danger"
      ? "danger"
      : row.tone === "warn"
        ? "warning"
        : "success"

  return (
    <div className={cn(
      "group flex min-h-[214px] flex-col gap-3 rounded-jn-card border bg-jn-surface p-4 pb-3 shadow-jn-surface transition-[border-color,box-shadow,transform] duration-200",
      selected
        ? "border-jn-primary shadow-[0_0_0_2px_var(--jn-focus)]"
        : row.tone === "danger"
          ? "border-jn-danger/40 hover:-translate-y-0.5 hover:border-jn-danger/70"
          : row.tone === "warn" && wired
            ? "border-jn-warning/40 hover:-translate-y-0.5 hover:border-jn-warning/70"
            : "border-jn-line hover:-translate-y-0.5 hover:border-jn-mint-2",
      !wired && !row.supported && "opacity-90",
    )}>
      {/* 1 · 身份、版本、路径与接入开关 */}
      <div className="flex items-center gap-2.5">
        <AgentBadge agent={row.agent} name={row.name} size={40} />
        <TactileButton variant="row" type="button" onClick={onSelect} className="flex min-w-0 flex-1 flex-col gap-0.5 text-left">
          <span className="flex min-w-0 items-center gap-1.5">
            <span className="truncate text-[14.5px] font-bold text-jn-text">{row.name}</span>
            {versionTag && (
              <span className="shrink-0 rounded-full bg-jn-well px-1.5 py-[1px] font-mono text-[9.5px] font-semibold text-jn-text-3">
                {versionTag}
              </span>
            )}
            {hasUpdate && !canAutoUpdate && latestTag && (
              <span
                className="shrink-0 rounded-full bg-jn-warning-soft px-1.5 py-[1px] font-mono text-[9.5px] font-semibold text-jn-warning-ink"
                title={versionInfo?.update_note
                  ? t("官方最新 {version} · {note}", { version: latestTag, note: translateDynamic(versionInfo.update_note) })
                  : t("官方最新 {version}", { version: latestTag })}
              >
                {t("新 {version}", { version: latestTag })}
              </span>
            )}
          </span>
          {configPath ? (
            <span className="truncate font-mono text-[10.5px] text-jn-text-3" title={configPath}>
              {configPath}
            </span>
          ) : row.tone === "danger" ? (
            <span className="truncate text-[10.5px] text-jn-danger">{row.subtitle}</span>
          ) : null}
        </TactileButton>
        <JnSwitch
          checked={isRelay}
          disabled={busy || !row.toggle}
          label={row.toggle
            ? (isDirect
                ? t("切换 {name} 到模型路由", { name: row.name })
                : isRelay
                  ? t("断开 {name}", { name: row.name })
                  : t("接入 {name}", { name: row.name }))
            : t("{name} 暂不支持接入", { name: row.name })}
          onChange={() => onToggle()}
        />
      </div>

      {/* 2 · 模型摘要舱 */}
      <TactileButton
        variant="tile"
        type="button"
        onClick={onSelect}
        className="jn-interactive flex min-h-[78px] flex-1 flex-col justify-center gap-1 rounded-[15px] border border-transparent bg-jn-well px-3 py-2.5 text-left group-hover:border-jn-line/80"
      >
        {wired ? (
          <>
            <div className="flex w-full items-center justify-between gap-2 text-[10.5px] text-jn-text-3">
              <span className="flex items-center gap-1.5">
                {row.tone === "danger" ? t("接入状态异常") : isDirect ? t("直连来源") : t("新会话默认")}
                {isDirect && (
                  <span className="rounded-full bg-jn-primary-wash px-1.5 py-[1px] text-[9.5px] font-semibold text-jn-primary-ink">
                    {t("直连")}
                  </span>
                )}
              </span>
              {isDirect ? (
                <span className="shrink-0 rounded-full border border-jn-line bg-jn-surface px-1.5 py-[1px] text-[10px] font-semibold text-jn-text-2">
                  {row.directKind === "auth" ? t("订阅直连") : t("API 直连")}
                </span>
              ) : todayRoutes !== null && (
                <span className={cn(
                  "tnum shrink-0 rounded-full px-1.5 py-[1px] text-[10px] font-semibold",
                  todayRoutes > 0 ? "bg-jn-primary-soft text-jn-primary-ink" : "border border-jn-line bg-jn-surface text-jn-text-3",
                )}>
                  {t("今日 {count} 次", { count: todayRoutes })}
                </span>
              )}
            </div>
            <span
              className={cn(
                "max-w-full truncate font-mono text-[13.5px] font-bold",
                row.tone === "danger" ? "text-jn-danger" : "text-jn-text",
              )}
              title={row.tone === "danger" ? row.status : (model || (isDirect ? (row.directConnectionName ?? undefined) : undefined))}
            >
              {row.tone === "danger" ? row.status : (model || (isDirect ? (row.directConnectionName || t("单来源直连")) : t("工具自己上次的选择")))}
            </span>
            <span className="max-w-full truncate text-[11px] text-jn-text-3">
              {row.tone === "danger"
                ? t("请点「修复」重新对齐配置，或进详细查看差异")
                : isDirect
                  ? (row.directKind === "auth"
                      ? t("直连 · 官方订阅（不经过网关）")
                      : t("直连 · {name}（不经过网关）", { name: row.directConnectionName || t("单一供应商") }))
                  : claude
                    ? t("{tiers} 个档位 · {models} 个菜单模型", { tiers: tierCount, models: modelsCount })
                    : row.wiring?.codex_mode === "oauth"
                      ? t("保留 ChatGPT 登录")
                      : t("{count} 个菜单模型", { count: modelsCount })}
            </span>
          </>
        ) : row.supported ? (
          <>
            <span className="text-[10.5px] font-medium text-jn-text-3">{t("当前状态")}</span>
            <span className="max-w-full truncate text-[13.5px] font-bold text-jn-text" title={row.subtitle}>{row.subtitle}</span>
            <span className="max-w-full truncate text-[11px] text-jn-text-3">{t("接入后可用 {count} 个模型", { count: modelsCount })}</span>
          </>
        ) : (
          <>
            <span className="text-[10.5px] font-medium text-jn-text-3">{t("暂无专用接入")}</span>
            <span className="max-w-full truncate text-[13.5px] font-bold text-jn-text">{t("按「添加工具」通用接入")}</span>
            <span className="max-w-full truncate text-[11px] text-jn-text-3">{row.subtitle}</span>
          </>
        )}
      </TactileButton>

      {/* 3 · 底栏：状态胶囊 + 就地修复 + 去直连 + 详细 */}
      <div className="flex h-6 shrink-0 items-center gap-1.5">
        <StatusPill tone={statusTone} className="max-w-[140px] overflow-hidden">{isDirect ? t("直连中") : row.status}</StatusPill>
        <span className="min-w-0 flex-1" />
        {isDirect && onOpenDirect && (
          <button
            type="button"
            onClick={onOpenDirect}
            className="jn-interactive inline-flex h-6 shrink-0 items-center rounded-full bg-jn-primary-wash px-2 text-[11px] font-semibold text-jn-primary-ink hover:bg-jn-primary-soft"
          >
            {t("去直连切换 →")}
          </button>
        )}
        {canAutoUpdate && (
          <button
            type="button"
            disabled={busy || anyUpdating}
            onClick={onUpdate}
            title={versionInfo?.update_command
              ? t("更新到 {version}（{command}）", { version: latestTag ?? t("最新版"), command: versionInfo.update_command })
              : t("更新到 {version}", { version: latestTag ?? t("最新版") })}
            className="jn-interactive inline-flex h-6 shrink-0 items-center gap-1 rounded-full bg-jn-warning-soft px-2 text-[11px] font-semibold text-jn-warning-ink hover:brightness-95 disabled:opacity-45"
          >
            <Icon name={updating ? "loading" : "update"} size="xs" className={updating ? "animate-spin" : undefined} />
            {updating ? t("更新中") : (latestTag ? t("更新 {version}", { version: latestTag }) : t("更新"))}
          </button>
        )}
        {canInlineRepair && (
          <button
            type="button"
            disabled={busy}
            onClick={onRewire}
            className="jn-interactive inline-flex h-6 shrink-0 items-center rounded-full bg-jn-danger-soft px-2 text-[11px] font-semibold text-jn-danger hover:brightness-95 disabled:opacity-45"
          >
            {t("修复")}
          </button>
        )}
        <TactileButton
          variant="button"
          type="button"
          onClick={onSelect}
          title={row.supported ? undefined : t("Jolu 还没有它的专用接入，可按「添加工具」走通用接入")}
          className="jn-interactive inline-flex h-6 shrink-0 items-center gap-0.5 rounded-full px-1.5 text-[12px] font-semibold text-jn-primary-ink hover:bg-jn-primary-wash"
        >
          {t("详细")}
          <Icon name="next" size="xs" />
        </TactileButton>
      </div>
    </div>
  )
}

export { AgentBadge }
