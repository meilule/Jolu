import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { translateDynamic, useI18n } from "@/i18n"
import { EVENTS } from "@/lib/events"
import { cn } from "@/lib/utils"
import { listenEvent } from "@/lib/api"
import { gatewayApi, type RouteLogDto, type RouteLogPageDto } from "@/lib/gatewayApi"
import { agentLabel, attemptLabels } from "@/lib/gatewayPage"
import { modelPart, routeTypeTag } from "@/lib/gatewaySessions"
import { connectionProviderEntry } from "@/lib/providerCatalog"
import { useToast } from "@/components/ui/Toast"
import { VirtualList, type VirtualListHandle } from "@/components/ui/VirtualList"
import { AgentBadge } from "@/components/agents/AgentBadge"
import { PrivacyRecordsDialog } from "@/components/settings/PrivacyRecordsDialog"
import { Icon } from "@/icons"
import { Input, Pagination, Select, StatusPill, Tag, type StatusTone } from "@/ui"
import type { Connection } from "@/types"

const PAGE_SIZE = 100
const COLUMNS = "grid grid-cols-[76px_128px_minmax(0,1.1fr)_minmax(0,1.25fr)_64px_84px_minmax(0,0.9fr)] gap-3"

/**
 * 路由流水 —— 设计稿 R1-18（浅色）。
 *
 * 结构：筛选条（时间 / Agent / 结果 / 搜索 / 暂停刷新）+ 流水表（表头 32 + 行 50，斑马纹）。
 * 分页与查询范围仍由后端提供；筛选与搜索只作用于**当前页**（后端还没有这些过滤参数，
 * 不假装全量筛选——表头会写「当前页」）。
 *
 * - 总数、页数与范围来自后端；一次浏览固定查询上界，翻页期间新增请求不挤动旧页；
 * - 在第 1 页时，定时刷新与新请求会重新建立范围；在其他页时保持当前范围；
 * - 「耗时」是等待上游响应头的时间，不是首字耗时；结果是成功 / 拒绝 / 已取消 / 失败。
 */
export function RouteLogPanel({ desktop, connections, tick, initialResult = "all" }: { desktop: boolean; connections: Connection[]; tick: number; initialResult?: string }) {
  const { t, locale } = useI18n()
  const toast = useToast()
  const [data, setData] = useState<RouteLogPageDto | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [paused, setPaused] = useState(false)
  const [search, setSearch] = useState("")
  const [agent, setAgent] = useState("all")
  const [result, setResult] = useState(initialResult)
  useEffect(() => { setResult(initialResult) }, [initialResult])
  const [maskDialogRecordId, setMaskDialogRecordId] = useState<number | null | undefined>(undefined)
  const lock = useRef(false)
  const current = useRef<RouteLogPageDto | null>(null)
  const pausedRef = useRef(false)
  pausedRef.current = paused

  const load = useCallback(async (page: number, upperId: number | null, quiet = false) => {
    if (!desktop || lock.current) return
    lock.current = true
    setBusy(true)
    try {
      const next = await gatewayApi.routeLogPage(page, PAGE_SIZE, upperId)
      current.current = next
      setData(next)
      setError(null)
    } catch (reason) {
      if (!current.current) setError(String(reason))
      else if (!quiet) toast.danger(t("读取路由流水失败"), t("{reason}；仍显示第 {page} 页，可稍后重试。", { reason: translateDynamic(String(reason)), page: current.current.page }))
    } finally {
      lock.current = false
      setBusy(false)
    }
  }, [desktop, toast, t])

  // 进入页面与定时刷新：暂停时不刷新；只在第 1 页时重新建立查询范围
  useEffect(() => {
    if (pausedRef.current) return
    const shown = current.current
    if (!shown || shown.page === 1) void load(1, null, shown !== null)
  }, [tick, load])

  // 新请求结束后：正在看第 1 页时刷新（合并 1.5 秒内的多次结束）；暂停时不刷新
  useEffect(() => {
    if (!desktop) return
    let stopped = false
    let timer: number | null = null
    let off: (() => void) | null = null
    void listenEvent(EVENTS.GATEWAY_ROUTE, () => {
      if (pausedRef.current) return
      if (timer) window.clearTimeout(timer)
      timer = window.setTimeout(() => {
        if (!current.current || current.current.page === 1) void load(1, null, true)
      }, 1500)
    }).then((unlisten) => { if (stopped) unlisten(); else off = unlisten }).catch(() => {})
    return () => { stopped = true; off?.(); if (timer) window.clearTimeout(timer) }
  }, [desktop, load])

  const pageRows = data?.rows ?? []
  /** 当前页内的筛选：Agent / 结果 / 搜索（模型、来源、Agent 名） */
  const rows = useMemo(() => {
    const query = search.trim().toLowerCase()
    return pageRows.filter((row) => {
      if (agent !== "all" && row.agent !== agent) return false
      if (result !== "all" && row.result !== result) return false
      if (!query) return true
      const connection = row.connection_id ? connections.find((item) => item.id === row.connection_id) : undefined
      const haystack = [row.agent ? agentLabel(row.agent) : "", row.requested_model, row.upstream_model ?? "", row.source ?? "", connection?.baseName ?? ""]
      return haystack.some((value) => value.toLowerCase().includes(query))
    })
  }, [pageRows, agent, result, search, connections, locale])
  const attempts = attemptLabels(pageRows)
  const from = data && data.total > 0 ? (data.page - 1) * data.page_size + 1 : 0
  const to = data ? from + rows.length - 1 : 0
  const byId = useMemo(() => new Map(connections.map((c) => [c.id, c])), [connections])
  const bySlug = useMemo(() => new Map(connections.filter((c) => c.slug).map((c) => [c.slug as string, c])), [connections])
  const virtualRef = useRef<VirtualListHandle>(null)
  useEffect(() => {
    virtualRef.current?.scrollToIndex(0, { align: "start" })
  }, [data?.page])
  const agentOptions = useMemo(() => {
    const ids = [...new Set(pageRows.map((row) => row.agent).filter((value): value is string => Boolean(value)))]
    return [{ value: "all", label: t("全部 Agent") }, ...ids.map((id) => ({ value: id, label: agentLabel(id) }))]
  }, [pageRows, locale, t])

  return (
    <section aria-label={t("路由流水")} className="flex min-w-0 flex-col gap-3.5">
      {/* 筛选条（R1-18）：Agent / 结果 / 搜索 / 暂停刷新 */}
      <div className="flex flex-wrap items-center gap-2">
        <div className="w-[130px]">
          <Select variant="filter" width="full" label={t("时间范围")} value="today" onChange={() => undefined}
            options={[{ value: "today", label: t("今天") }]} disabled />
        </div>
        <div className="w-[150px]">
          <Select variant="filter" width="full" label={t("按 Agent 筛选")} value={agent} onChange={setAgent} options={agentOptions} />
        </div>
        <div className="w-[140px]">
          <Select variant="filter" width="full" label={t("按结果筛选")} value={result} onChange={setResult}
            options={[{ value: "all", label: t("全部结果") }, { value: "ok", label: t("成功") }, { value: "rejected", label: t("拒绝") }, { value: "failed", label: t("失败") }, { value: "cancelled", label: t("已取消") }]} />
        </div>
        <Input size="md" icon="search" value={search} onChange={(event) => setSearch(event.target.value)}
          placeholder={t("搜索模型、来源或 Agent")} aria-label={t("搜索路由流水")} className="min-w-[180px] max-w-[260px] flex-1" />
        <span className="min-w-0 flex-1" />
        <button type="button" aria-label={paused ? t("恢复刷新") : t("暂停刷新")} aria-pressed={paused} onClick={() => setPaused((value) => !value)}
          className={cn("jn-interactive flex h-9 items-center gap-1.5 rounded-full px-3.5 text-[12px] font-medium", paused ? "bg-jn-primary-soft text-jn-primary-ink" : "bg-jn-well text-jn-text-2")}>
          <Icon name={paused ? "play" : "pause"} size="sm" />
          {paused ? t("已暂停") : t("暂停刷新")}
        </button>
      </div>

      {/* 流水表（R1-18）：表头 32 + 行 50，斑马纹 */}
      <div className="flex min-w-0 flex-col gap-0.5 rounded-jn-card border border-jn-line bg-jn-surface p-3 shadow-jn-surface">
        <div className="flex items-center gap-2 px-1 pb-1 text-[11px] text-jn-text-3">
          <span>
            {!desktop
              ? t("桌面端可用")
              : data && data.total > 0
                ? t("第 {from}–{to} 条 · 共 {total} 条", { from, to, total: data.total })
                : data
                  ? t("暂无记录")
                  : error
                    ? t("读取失败")
                    : t("读取中…")}
          </span>
          {(agent !== "all" || result !== "all" || search.trim()) && <Tag>{t("筛选仅作用于当前页")}</Tag>}
        </div>
        {error && !data ? (
          <div className="flex items-center justify-center gap-3 px-4 py-8 text-[12px] text-jn-danger">
            {t("读取路由流水失败：{error}", { error: translateDynamic(error) })}
            <button type="button" disabled={busy} onClick={() => void load(1, null)} className="rounded-full bg-jn-well px-3 py-1 text-[12px] text-jn-text disabled:opacity-45">{t("重试")}</button>
          </div>
        ) : (
          <div className="overflow-x-auto">
            <div className="flex min-w-[780px] flex-col gap-0.5">
              <div className={cn(COLUMNS, "h-8 items-center px-3 text-[12px] font-medium text-jn-text-3")}>
                <span>{t("时间")}</span><span>Agent</span><span>{t("请求模型")}</span><span>{t("路由到")}</span><span title={t("等待上游响应头的耗时；流式请求不是首字耗时")}>{t("耗时")}</span><span>{t("结果")}</span><span>{t("说明")}</span>
              </div>
              {rows.length === 0 ? (
                <p className="px-3 py-8 text-center text-[12px] text-jn-text-3">
                  {!pageRows.length ? (desktop ? t("网关收到请求后，这里会显示时间、Agent、请求模型、路由到的来源、耗时和结果。") : t("浏览器预览不读取路由流水；请在桌面端查看真实数据。")) : t("当前页没有符合筛选条件的记录。")}
                </p>
              ) : (
                <VirtualList
                  ref={virtualRef}
                  items={rows}
                  getItemKey={(row, index) => row.id ?? `${row.ts}-${index}`}
                  estimateSize={50}
                  gap={2}
                  overscan={6}
                  role="list"
                  ariaLabel={t("路由流水")}
                  className="max-h-[520px] pr-0.5"
                  renderItem={(row, index) => (
                    <RouteRow
                      row={row}
                      striped={index % 2 === 0}
                      attempt={typeof row.id === "number" ? attempts.get(row.id) : undefined}
                      connection={(row.connection_id && byId.get(row.connection_id)) || (row.source ? bySlug.get(row.source) : undefined)}
                      onOpenMaskRecord={(recId) => setMaskDialogRecordId(recId)}
                    />
                  )}
                />
              )}
            </div>
          </div>
        )}
        {desktop && data && (
          <div className="pt-1">
            <Pagination page={data.page} pageCount={data.page_count}
              summary={data.page_count > 0 ? t("共 {count} 页", { count: data.page_count }) : t("暂无可翻页的记录")}
              onChange={(page) => void load(page, data.upper_id)} />
          </div>
        )}
      </div>
      {maskDialogRecordId !== undefined && (
        <PrivacyRecordsDialog
          initialRecordId={maskDialogRecordId}
          onClose={() => setMaskDialogRecordId(undefined)}
        />
      )}
    </section>
  )
}

function duration(ms: number | null): string {
  if (ms === null) return "—"
  return ms >= 1000 ? `${(ms / 1000).toFixed(1)}s` : `${ms}ms`
}

function RouteRow({ row, connection, attempt, striped, onOpenMaskRecord }: {
  row: RouteLogDto
  connection: Connection | undefined
  attempt?: string
  striped: boolean
  onOpenMaskRecord: (recordId: number | null) => void
}) {
  const { t, intlLocale } = useI18n()
  const model = row.upstream_model ?? (row.source ? modelPart(row.requested_model, row.source) : null)
  const providerTitle = connection ? connectionProviderEntry(connection).name : null
  const name = connection
    ? (providerTitle && !connection.baseName.toLowerCase().includes(providerTitle.toLowerCase())
        ? `${providerTitle} · ${connection.baseName}`
        : connection.baseName)
    : row.source
  // P2-4：把「模型名怎么解析的」与「为什么选这个成员」合成一个 tooltip
  const modelTitle = [
    row.resolved_from === "bare"
      ? t("{model}（裸名：按模型目录第一个来源或默认来源解析）", { model: row.requested_model })
      : row.requested_model,
    row.decision ? t("路由决策：{decision}", { decision: translateDynamic(row.decision) }) : null,
  ].filter(Boolean).join("\n")
  const tone: StatusTone = row.result === "ok" ? "success" : row.result === "rejected" ? "neutral" : "danger"
  const resultText = row.result === "ok" ? t("成功") : row.result === "rejected" ? t("拒绝") : row.result === "cancelled" ? t("已取消") : t("失败")
  const maskedCount = row.masked_count ?? 0
  const warnedCount = row.warned_count ?? 0
  const hasMaskBadge = maskedCount > 0 || warnedCount > 0
  const maskTitle = maskedCount > 0
    ? (warnedCount > 0
      ? t("隐私脱敏遮蔽 {masked} 处，提醒 {warned} 处；点击查看详情", { masked: maskedCount, warned: warnedCount })
      : t("隐私脱敏遮蔽 {masked} 处；点击查看详情", { masked: maskedCount }))
    : t("隐私脱敏提醒 {warned} 处；点击查看详情", { warned: warnedCount })
  return (
    <div className={cn(COLUMNS, "h-[50px] items-center rounded-[14px] px-3", striped && "bg-jn-well")}>
      <span className="tabular-nums text-[12px] font-medium text-jn-text-2">{new Date(row.ts).toLocaleTimeString(intlLocale, { hour12: false })}</span>
      <span className="flex min-w-0 items-center gap-1.5">
        {row.agent ? <AgentBadge agent={row.agent} name={agentLabel(row.agent)} size={30} /> : <span aria-hidden className="size-[30px] shrink-0 rounded-[10px] bg-jn-well" />}
        <span className="min-w-0 truncate text-[12.5px] font-semibold text-jn-text">{row.agent ? agentLabel(row.agent) : "—"}</span>
      </span>
      <span className="flex min-w-0 items-center gap-1" title={modelTitle}>
        <span className="truncate text-[12px] text-jn-text">{row.requested_model}</span>
        {row.resolved_from === "bare" && <Tag>{t("裸名")}</Tag>}
        {row.profile && <Tag>Profile</Tag>}
        {row.decision && <Tag>{t("分组")}</Tag>}
      </span>
      <span className="flex min-w-0 items-center gap-1.5">
        <span className="truncate text-[12.5px] text-jn-text" title={name ? `${name}${model ? ` · ${model}` : ""}` : undefined}>{name ? `${name}${model ? ` · ${model}` : ""}` : "—"}</span>
        {connection && <Tag>{routeTypeTag(connection.kind, connection.platformId)}</Tag>}
      </span>
      <span className="tabular-nums text-[12px] font-semibold text-jn-text">{duration(row.duration_ms)}</span>
      <span className="flex min-w-0 flex-col items-start gap-0.5">
        <StatusPill tone={tone}>{resultText}</StatusPill>
        {attempt && <span className="text-[10px] text-jn-text-3">{attempt}</span>}
      </span>
      <span className="flex min-w-0 items-center gap-1.5 text-[11.5px] text-jn-text-3">
        {hasMaskBadge && (
          <button
            type="button"
            onClick={() => onOpenMaskRecord(row.mask_record_id ?? null)}
            title={maskTitle}
            className={cn(
              "jn-interactive inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-semibold",
              maskedCount > 0
                ? "bg-jn-primary-wash text-jn-primary-ink hover:bg-jn-primary-soft"
                : "bg-jn-warning-soft text-jn-warning-ink",
            )}
          >
            <Icon name="shield" size="sm" className="size-3" />
            <span className="tabular-nums">{maskedCount > 0 ? maskedCount : warnedCount}</span>
          </button>
        )}
        <span className="truncate" title={row.result === "cancelled" ? t("客户端在流式响应中途断开，这次请求没有完成") : attempt ? t("同一次请求在分组成员间转移的第几次尝试") : undefined}>
          {row.result === "cancelled" ? t("客户端中途断开") : hasMaskBadge ? "" : "—"}
        </span>
      </span>
    </div>
  )
}
