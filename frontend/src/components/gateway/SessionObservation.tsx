import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { useI18n } from "@/i18n"
import { ArrowDownWideNarrow, ArrowLeft, ChartColumnStacked, ChevronDown, ChevronRight, History, LayoutGrid, Radio, RefreshCw, Search } from "lucide-react"
import { cn } from "@/lib/utils"
import {
  gatewayApi, type ContextKind, type ContextSnapshotDetailDto, type ContextSnapshotSummaryDto, type ContextToolResultDto,
} from "@/lib/gatewayApi"
import { compactTokens, sessionTitle, type SessionView } from "@/lib/gatewaySessions"
import { agentLabel } from "@/lib/gatewayPage"
import { projectOf } from "@/lib/contextSessions"
import {
  KINDS, cacheCard, callLines, composition, contextCard, countLabel, deviationNote, historyLabel, initialFollow, ioSummary,
  kindMeta, newSince, onHistory, pause, resume, routeChain, runSummary, tableRows, treemap, visibleRows,
  type FollowState, type SortMode, type TableRow,
} from "@/lib/contextObservation"
import { AgentBadge } from "@/components/agents/AgentList"

/** 默认展开时每个工具先显示几条单次返回（V10-05「查看全部 N 条」） */
const CALLS_PREVIEW = 3

/**
 * 模型路由 · 会话观察（Jolu.pen V10-03 / 04 会话观察与上下文组成、05 / 06 工具结果原位展开、07 / 08 历史请求与跟随暂停、
 * 09 / 10 矩形图与筛选联动、11 / 12 Skills 来源证据、13 / 14 采集状态）。
 *
 * 数据：`gateway_context_history`（每 5 秒，判断新请求）+ `gateway_context_snapshot`（所选请求的组成）+
 * `gateway_context_tool_items`（展开某个工具时才取）。默认跟随最新完成的请求；选历史、展开条目、主动筛选时暂停，
 * 只计新请求数、不替换正在看的内容，点「恢复跟随最新」才切换并收起展开（V10-13「阅读不中断」）。
 */
export function SessionObservation({ platform, sessionId, view, groupName, onBack }: {
  platform: string
  sessionId: string
  /** 最近会话里的这一项（标题、项目、请求数）；只有快照、不在最近会话里时为 null */
  view: SessionView | null
  groupName: (slug: string) => string | null
  onBack: () => void
}) {
  const { t, locale, intlLocale } = useI18n()
  const [history, setHistory] = useState<ContextSnapshotSummaryDto[] | null>(null)
  const [historyFailed, setHistoryFailed] = useState(false)
  const [follow, setFollow] = useState<FollowState>(initialFollow)
  const [detail, setDetail] = useState<ContextSnapshotDetailDto | null | undefined>(undefined)
  const [detailFailed, setDetailFailed] = useState(false)
  const [kind, setKind] = useState<ContextKind | null>(null)
  const [search, setSearch] = useState("")
  const [sort, setSort] = useState<SortMode>("tokens")
  const [chart, setChart] = useState<"bar" | "treemap">("bar")
  const [expanded, setExpanded] = useState<Set<string>>(new Set())
  const [picker, setPicker] = useState(false)
  const historyRef = useRef<ContextSnapshotSummaryDto[]>([])

  const loadHistory = useCallback(async () => {
    try {
      const rows = await gatewayApi.contextHistory(platform, sessionId)
      historyRef.current = rows
      setHistory(rows)
      setHistoryFailed(false)
      setFollow((state) => onHistory(state, rows))
    } catch {
      setHistoryFailed(true)
    }
  }, [platform, sessionId])

  useEffect(() => {
    void loadHistory()
    const timer = window.setInterval(() => { if (!document.hidden) void loadHistory() }, 5_000)
    return () => window.clearInterval(timer)
  }, [loadHistory])

  const selectedId = follow.selectedId
  const loadDetail = useCallback(async () => {
    if (selectedId == null) return
    try {
      const next = await gatewayApi.contextSnapshot(platform, sessionId, selectedId)
      setDetail(next)
      setDetailFailed(false)
    } catch {
      setDetailFailed(true)
    }
  }, [platform, sessionId, selectedId])

  // 所选请求变了重读；跟随中、还在分析或刚完成（用量可能晚到）时随历史轮询一起刷新
  const selectedSummary = history?.find((row) => row.id === selectedId) ?? null
  const freshness = selectedSummary ? `${selectedSummary.state}:${selectedSummary.counted}:${selectedSummary.input_tokens}` : ""
  useEffect(() => { void loadDetail() }, [loadDetail, freshness])

  useEffect(() => {
    if (!picker) return
    const close = (event: KeyboardEvent) => { if (event.key === "Escape") setPicker(false) }
    window.addEventListener("keydown", close)
    return () => window.removeEventListener("keydown", close)
  }, [picker])

  const paused = (select?: number) => setFollow((state) => pause(state, historyRef.current, select))
  const resumeFollow = () => {
    setFollow(resume(historyRef.current))
    setExpanded(new Set())
    setPicker(false)
  }
  const toggleRow = (key: string) => {
    paused()
    setExpanded((current) => {
      const next = new Set(current)
      if (next.has(key)) next.delete(key)
      else next.add(key)
      return next
    })
  }
  const chooseKind = (next: ContextKind | null) => {
    if (next !== null) paused()
    setKind(next)
  }

  const latestId = history?.[0]?.id ?? null
  const newCount = history ? newSince(follow, history) : 0
  const summary: ContextSnapshotSummaryDto | null = detail ?? selectedSummary
  const rows = useMemo(() => tableRows(detail?.parts ?? null), [detail, locale])
  const shown = visibleRows(rows, kind, search, sort)
  const parts = composition(detail?.parts ?? null)
  const total = parts.reduce((sum, part) => sum + part.tokens, 0)
  const requests = view?.session.links.reduce((sum, link) => sum + link.requests, 0) ?? null
  const agent = view?.session.agent ?? summary?.agent ?? null
  const title = view ? sessionTitle(view.session) : sessionTitle({ title: null, session_id: sessionId })
  const project = projectOf(view?.session.cwd)
  const lastReady = history?.find((row) => row.state === "ready")?.ts ?? null
  const deviation = detail?.parts ? deviationNote(detail) : null

  return (
    // @container：本组件的窄窗降级全部按这个容器的宽度判断（右侧详情面板宽，不随窗口直接变化）
    <div className="@container flex min-w-0 flex-1 flex-col gap-3 px-8 pb-8 pt-2">
      <div className="flex items-center gap-2">
        <button type="button" onClick={onBack}
          className="flex items-center gap-1.5 text-[12px] text-jn-text-3 outline-none hover:text-jn-text focus-visible:outline-2 focus-visible:outline-jn-primary">
          <ArrowLeft aria-hidden className="size-4" />{t("运行概览")}
        </button>
        <span className="flex-1" />
        <span className="text-[11px] text-jn-text-3">{t("当前会话 · {count} 次请求", { count: requests ?? history?.length ?? "—" })}</span>
      </div>

      <div className="flex items-center gap-3">
        {agent ? <AgentBadge agent={agent} name={agentLabel(agent)} size={34} /> : <span aria-hidden className="size-[34px] shrink-0 rounded-[9px] bg-jn-surface" />}
        <div className="flex min-w-0 flex-col gap-0.5">
          <h2 className="truncate text-[21px] font-semibold text-jn-text" title={title}>{title}</h2>
          <span className="truncate text-[11px] text-jn-text-3" title={view?.session.cwd ?? undefined}>
            {[agent ? agentLabel(agent) : null, project ? t("{project} 项目", { project }) : null, view?.session.cwd].filter(Boolean).join(" · ") || sessionId}
          </span>
        </div>
        <span className="flex-1" />
        <div className="relative">
          <button type="button" aria-haspopup="listbox" aria-expanded={picker} onClick={() => setPicker((open) => !open)} disabled={!history || history.length === 0}
            className="flex h-9 items-center gap-1.5 rounded-lg border border-jn-line px-3 text-[12px] font-medium text-jn-text outline-none hover:bg-jn-well focus-visible:outline-2 focus-visible:outline-jn-primary disabled:opacity-45">
            <History aria-hidden className="size-3.5 text-jn-text-3" />
            {selectedId == null
              ? t("还没有请求")
              : selectedId === latestId
                ? t("最近一次请求 · #{id}", { id: selectedId })
                : t("历史请求 · #{id}", { id: selectedId })}
            <ChevronDown aria-hidden className="size-3 text-jn-text-3" />
          </button>
          {picker && history && (
            <div role="listbox" aria-label={t("选择本次会话的一次请求")}
              className="absolute right-0 top-11 z-20 flex w-72 flex-col rounded-xl border border-jn-line bg-jn-surface p-1.5 shadow-lg">
              <span className="px-2.5 py-1.5 text-[11px] text-jn-text-3">{t("选择本次会话的一次请求")}</span>
              {history.map((row) => (
                <button key={row.id} type="button" role="option" aria-selected={row.id === selectedId}
                  onClick={() => { setPicker(false); if (row.id === latestId && follow.following) return; paused(row.id) }}
                  className={cn("flex flex-col items-start gap-0.5 rounded-lg px-2.5 py-2 text-left outline-none hover:bg-jn-well focus-visible:outline-2 focus-visible:outline-jn-primary", row.id === selectedId && "bg-jn-primary-wash")}>
                  <span className="flex w-full items-center gap-2 text-[12px]">
                    <span className="font-medium text-jn-text">#{row.id}</span>
                    <span className="flex-1" />
                    <span className="tabular-nums text-[11px] text-jn-text-3">{new Date(row.ts).toLocaleTimeString(intlLocale, { hour12: false })}</span>
                  </span>
                  <span className={cn("text-[11px]", row.route_result && row.route_result !== "ok" ? "text-jn-danger" : "text-jn-text-3")}>
                    {historyLabel(row, row.id === latestId, row.id === selectedId)}
                  </span>
                </button>
              ))}
            </div>
          )}
        </div>
        <button type="button" onClick={() => (follow.following ? paused() : resumeFollow())} aria-pressed={follow.following}
          className={cn("flex h-9 items-center gap-1.5 rounded-lg px-3 text-[12px] font-medium outline-none focus-visible:outline-2 focus-visible:outline-jn-primary",
            follow.following ? "bg-jn-primary-wash text-jn-primary-ink" : "border border-jn-line text-jn-text-3 hover:bg-jn-surface")}>
          <Radio aria-hidden className="size-3.5" />
          {follow.following ? t("跟随最新") : t("跟随已暂停")}
        </button>
      </div>

      {!follow.following && (
        <div className="flex items-center gap-3 rounded-lg bg-jn-primary-wash/60 px-4 py-2 text-[12px]">
          <span className="text-jn-text">
            {selectedId !== latestId && selectedId != null ? t("正在查看历史请求 #{id}。", { id: selectedId }) : t("正在查看条目，已暂停跟随。")}
            {" "}
            {newCount > 0 ? t("已有 {count} 次新请求，内容保持不变。", { count: newCount }) : t("有新请求时只计数，不替换正在看的内容。")}
          </span>
          <span className="flex-1" />
          <button type="button" onClick={resumeFollow} className="shrink-0 font-medium text-jn-primary-ink outline-none hover:underline focus-visible:outline-2 focus-visible:outline-jn-primary">
            {t("恢复跟随最新 →")}
          </button>
        </div>
      )}

      {history === null && !historyFailed && <Skeleton lines={6} label={t("正在读取会话快照")} />}
      {historyFailed && history === null && (
        <StateCard title={t("读取失败")} detail={t("上下文快照读取失败，稍后自动重试。")} action={{ label: t("重试读取"), run: () => void loadHistory() }} />
      )}
      {history && history.length === 0 && (
        <StateCard title={t("暂无请求")} detail={t("这个会话还没有经过 Jolu 的模型路由。等待下一次请求；不显示历史累计用量作为上下文。")} />
      )}

      {summary && <Overview summary={summary} groupName={groupName} />}

      {history && history.length > 0 && (
        <section className="flex flex-col gap-3">
          <div className="flex items-center gap-2.5">
            <span className="text-[15px] font-semibold text-jn-text">{t("上下文组成")}</span>
            <span className="text-[11px] text-jn-text-3">{summary?.counted ? t("本地估算 · 已按上游实测换算") : t("本地估算")}</span>
            <span className="flex-1" />
            <ChartToggle active={chart === "bar"} onClick={() => setChart("bar")} icon={ChartColumnStacked} label={t("分类堆叠条")} />
            <ChartToggle active={chart === "treemap"} onClick={() => setChart("treemap")} icon={LayoutGrid} label={t("矩形图")} />
          </div>
          <CompositionArea detail={detail} detailFailed={detailFailed} lastReady={lastReady} onRetry={() => void loadDetail()}
            chart={chart} parts={parts} total={total} kind={kind} onKind={chooseKind}
            ctxWindow={summary?.window_tokens ?? null} />
          {detail?.parts && (
            <>
              <p className="text-[11px] text-jn-text-3">
                {deviation
                  ? t("分类为本地估算；Skills、记忆与文件仅计入有本次来源证据的内容，其余保留为未分类。{note}", { note: deviation })
                  : t("分类为本地估算；Skills、记忆与文件仅计入有本次来源证据的内容，其余保留为未分类。")}
              </p>
              <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label={t("按类别筛选")}>
                <Chip active={kind === null} onClick={() => chooseKind(null)} label={t("全部")} />
                {KINDS.map((meta) => <Chip key={meta.kind} active={kind === meta.kind} onClick={() => chooseKind(meta.kind)} label={t(meta.chip)} />)}
              </div>
              <div className="flex flex-wrap items-center gap-x-2.5 gap-y-2">
                <label className="flex h-9 w-full min-w-0 max-w-72 flex-1 items-center gap-1.5 rounded-lg border border-jn-line px-2.5 focus-within:outline-2 focus-within:outline-jn-primary">
                  <Search aria-hidden className="size-3.5 shrink-0 text-jn-text-3" />
                  <input value={search} onChange={(event) => { if (event.target.value) paused(); setSearch(event.target.value) }}
                    placeholder={t("搜索名称、路径或摘要")} aria-label={t("搜索名称、路径或摘要")}
                    className="min-w-0 flex-1 bg-transparent text-[12px] text-jn-text outline-none placeholder:text-jn-text-3" />
                </label>
                <span className="hidden flex-1 @[640px]:block" />
                <span className="whitespace-nowrap text-[11px] text-jn-text-3">{countLabel(shown, kind)}</span>
                <button type="button" onClick={() => setSort((mode) => (mode === "tokens" ? "kind" : "tokens"))}
                  className="flex h-9 items-center gap-1.5 rounded-lg border border-jn-line px-3 text-[12px] font-medium text-jn-text outline-none hover:bg-jn-well focus-visible:outline-2 focus-visible:outline-jn-primary">
                  <ArrowDownWideNarrow aria-hidden className="size-3.5 text-jn-text-3" />
                  {sort === "tokens" ? t("按占用排序") : t("按类别排序")}
                </button>
              </div>
              <ItemTable rows={shown} counted={detail.counted} expanded={expanded} onToggle={toggleRow} snapshotId={detail.id} />
            </>
          )}
        </section>
      )}

      <footer className="text-[11px] text-jn-text-3">
        {t("展开、筛选或选择旧请求时暂停跟随；摘要先脱敏，正文未采集时不补写预览。Skills、记忆与文件必须有本次请求的来源证据，没有证据则保留为未分类。")}
      </footer>
    </div>
  )
}

function Overview({ summary, groupName }: { summary: ContextSnapshotSummaryDto; groupName: (slug: string) => string | null }) {
  const { t } = useI18n()
  const chain = routeChain(summary, groupName)
  const run = runSummary(summary)
  const ctx = contextCard(summary)
  const cache = cacheCard(summary)
  return (
    <>
      {/* 链路行窄容器折行（三个格子 w-52 固定，不折行会互相挤压截断） */}
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 rounded-xl bg-jn-surface px-4 py-3">
        <ChainCell label={t("请求模型")} value={chain.requested} mono />
        <ChevronRight aria-hidden className="size-4 shrink-0 text-jn-text-3" />
        <ChainCell label={t("路由分组")} value={chain.group ?? t("未经分组")} muted={!chain.group} />
        <ChevronRight aria-hidden className="size-4 shrink-0 text-jn-text-3" />
        <ChainCell label={t("实际模型 / 来源账号")} value={chain.actual} grow />
      </div>
      <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-[11px] text-jn-text-3">
        <span className={cn("font-medium whitespace-nowrap", run.tone === "on" ? "text-jn-primary-ink" : run.tone === "danger" ? "text-jn-danger" : "text-jn-text-3")}>● {run.status}</span>
        {run.parts.map((part) => <span key={part} className="whitespace-nowrap tabular-nums">{part}</span>)}
        <span className="hidden flex-1 @[640px]:block" />
        <span className="whitespace-nowrap tabular-nums">{ioSummary(summary)}</span>
      </div>
      {/* 双栏在窄容器降为上下堆叠（提示词缓存列 360px 固定，容器不足时被裁出面板） */}
      <div className="grid gap-4 py-1 @[640px]:grid-cols-[1fr_360px] @[640px]:gap-6">
        <UsageBlock title={t("上下文占用")} basis={ctx.basis} value={ctx.value} ratio={ctx.ratio} ratioText={ctx.ratio != null ? `${(ctx.ratio * 100).toFixed(1)}%` : null} note={ctx.note} danger={ctx.ratio != null && ctx.ratio >= 0.8} />
        <UsageBlock title={t("提示词缓存")} basis="" value={cache.value} ratio={cache.ratio} ratioText={cache.ratio != null ? t("占输入 {percent}%", { percent: (cache.ratio * 100).toFixed(1) }) : null} note={cache.note} />
      </div>
    </>
  )
}

function ChainCell({ label, value, mono, muted, grow }: { label: string; value: string; mono?: boolean; muted?: boolean; grow?: boolean }) {
  return (
    <span className={cn("flex min-w-0 flex-col gap-1", grow ? "min-w-[180px] flex-1" : "w-52 shrink-0")}>
      <span className="text-[11px] text-jn-text-3">{label}</span>
      <span className={cn("truncate text-[12px] font-medium", mono && "font-mono", muted ? "text-jn-text-3" : "text-jn-text")} title={value}>{value}</span>
    </span>
  )
}

function UsageBlock({ title, basis, value, ratio, ratioText, note, danger }: { title: string; basis: string; value: string; ratio: number | null; ratioText: string | null; note: string; danger?: boolean }) {
  const { t } = useI18n()
  return (
    <div className="flex min-w-0 flex-col gap-2">
      <span className="flex items-center gap-2">
        <span className="text-[12px] font-semibold text-jn-text">{title}</span>
        {basis && <span className={cn("text-[11px]", basis === t("上游实测") ? "text-jn-primary-ink" : "text-jn-text-3")}>{basis}</span>}
      </span>
      <span className="flex items-baseline gap-2">
        <span className={cn("text-[25px] font-semibold tabular-nums", danger ? "text-jn-danger" : "text-jn-text")}>{value}</span>
        <span className="flex-1" />
        {ratioText && <span className="text-[12px] tabular-nums text-jn-text-3">{ratioText}</span>}
      </span>
      {ratio != null && (
        <span className="h-[7px] overflow-hidden rounded-full bg-jn-track">
          <span className={cn("block h-full rounded-full motion-safe:transition-[width] motion-safe:duration-150", danger ? "bg-jn-danger" : "bg-jn-primary")} style={{ width: `${Math.min(100, ratio * 100)}%` }} />
        </span>
      )}
      <span className="text-[11px] text-jn-text-3">{note}</span>
    </div>
  )
}

function ChartToggle({ active, onClick, icon: Icon, label }: { active: boolean; onClick: () => void; icon: React.ElementType; label: string }) {
  return (
    <button type="button" onClick={onClick} aria-pressed={active}
      className={cn("flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-[12px] font-medium outline-none focus-visible:outline-2 focus-visible:outline-jn-primary",
        active ? "bg-jn-primary-wash text-jn-primary-ink" : "border border-jn-line text-jn-text hover:bg-jn-surface")}>
      <Icon aria-hidden className={cn("size-3.5", active ? "text-jn-primary-ink" : "text-jn-text-3")} />{label}
    </button>
  )
}

function Chip({ active, onClick, label }: { active: boolean; onClick: () => void; label: string }) {
  return (
    <button type="button" onClick={onClick} aria-pressed={active}
      className={cn("h-7 rounded-md px-2.5 text-[11px] outline-none focus-visible:outline-2 focus-visible:outline-jn-primary",
        active ? "bg-jn-primary-wash font-semibold text-jn-primary-ink" : "text-jn-text-3 hover:bg-jn-surface hover:text-jn-text")}>
      {label}
    </button>
  )
}

/** 矩形图容器高度（与下面 className 的 h-[200px] 必须一致；treemap 返回的是 0–1 比例） */
const TREEMAP_H_PX = 200

function CompositionArea({ detail, detailFailed, lastReady, onRetry, chart, parts, total, kind, onKind, ctxWindow }: {
  detail: ContextSnapshotDetailDto | null | undefined
  detailFailed: boolean
  lastReady: number | null
  onRetry: () => void
  chart: "bar" | "treemap"
  parts: { kind: ContextKind; tokens: number; share: number | null }[]
  total: number
  kind: ContextKind | null
  onKind: (kind: ContextKind | null) => void
  /** 上下文窗口总量；给了就在矩形图里画「剩余空间」块 */
  ctxWindow: number | null
}) {
  const { t, intlLocale } = useI18n()
  /* 所有 hooks 必须在任何 early return 之前 —— 下面有 6 个按 detail 状态提前 return 的分支，
     hooks 放在它们之后会导致不同渲染间 hook 数量变化（React 会直接报错）。 */
  /**
   * 挤压波的开关。CSS 动画只在属性变化时重播，同一段动画连点两次不会动；
   * 每次点击把 a/b 翻转一次，data-wave 变了动画就重新开始（Bencho 用的同一招）。
   */
  const [wave, setWave] = useState<"a" | "b">("a")
  /**
   * 悬停中的类别（Bencho Context meter 的 hot）。
   * 条、图例、选中提示三处共享它，所以悬停任一处其余两处同时响应：
   * 条上其余色块淡到 22%，图例对应项加底，数字显示该类的 Token 与占比。
   * 只做视觉，不改筛选（筛选是 click）。
   */
  const [hot, setHot] = useState<ContextKind | null>(null)
  /** 矩形图容器的真实宽度：treemap 返回 0–1 比例，要换算成像素才能判断放得下几行字 */
  const [treeW, setTreeW] = useState(0)
  const treeRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    // 只有矩形图分支会挂 treeRef（堆叠条时它是 null），此时不必观察
    const el = treeRef.current
    if (!el) return
    const ro = new ResizeObserver(([entry]) => setTreeW(Math.round(entry.contentRect.width)))
    ro.observe(el)
    setTreeW(Math.round(el.getBoundingClientRect().width))
    return () => ro.disconnect()
  }, [chart])

  if (detailFailed && !detail) return <StateCard title={t("读取失败")} detail={t("这次请求的上下文读取失败。")} action={{ label: t("重试读取"), run: onRetry }} />
  if (detail === undefined) return <Skeleton lines={2} label={t("正在读取上下文组成")} />
  if (detail === null) return <StateCard title={t("暂无请求")} detail={t("这次请求的快照已被清理（每个会话只保留最近 20 次）。")} />
  if (detail.state === "analyzing" && !detail.parts) return <Skeleton lines={2} label={t("正在分析请求快照：总量可用时先展示，组成显示骨架，不以 0 占位。")} />
  if (detail.state === "no_body") return <StateCard title={t("尚未采集上下文")} detail={t("已记录路由去向，这次请求没有内容快照。")} />
  if (detail.state === "unsupported") return <StateCard title={t("此来源暂不支持内容分析")} detail={t("可查看路由与上游用量，无法拆分内容组成。")} />
  if (detail.state === "failed" || !detail.parts) {
    return (
      <StateCard
        title={t("采集失败")}
        detail={
          lastReady
            ? t("请求已完成，但上下文快照没有保存成功；上次成功 {time}。", { time: new Date(lastReady).toLocaleTimeString(intlLocale, { hour: "2-digit", minute: "2-digit", hour12: false }) })
            : t("请求已完成，但上下文快照没有保存成功。")
        }
        action={{ label: t("重试读取"), run: onRetry }}
      />
    )
  }
  const selected = kind ? parts.find((part) => part.kind === kind) : null
  const press = (next: ContextKind | null) => {
    setWave((w) => (w === "a" ? "b" : "a"))
    onKind(next)
  }
  return (
    <div className="flex flex-col gap-2.5">
      {chart === "bar" ? (
        /* 一条被切开的整体：两端 OUTER 圆角、接缝 INNER 圆角（不用容器 overflow 裁剪）。
           宽度是真实的 flex-grow 过渡，所以数据变化时是「收拢 / 张开」而不是瞬间跳；
           点击筛选时整条按 wave 挤压一次（38% 压到最低、72% 轻微过冲），
           每个色块的挤压延迟依次递增，形成一道从左往右的波。 */
        <div
          className="ctx-bar flex h-8 gap-0.5"
          data-wave={wave}
          onClick={(event) => { if (event.target === event.currentTarget) press(null) }}
          onPointerLeave={() => setHot(null)}
        >
          {parts.filter((part) => part.tokens > 0).map((part, n, shown) => {
            const meta = kindMeta(part.kind)
            const label = t(meta.label)
            return (
              <button key={part.kind} type="button" aria-label={`${label} ${compactTokens(part.tokens)}`} title={t("{label} · {tokens}（{pct}%）", { label, tokens: compactTokens(part.tokens), pct: ((part.share ?? 0) * 100).toFixed(1) })}
                onClick={() => press(kind === part.kind ? null : part.kind)}
                onPointerEnter={() => setHot(part.kind)}
                onFocus={() => setHot(part.kind)}
                className={cn(
                  "ctx-seg h-full min-w-[3px] outline-none focus-visible:outline-2 focus-visible:outline-jn-primary",
                  meta.fill,
                )}
                // 悬停优先于筛选：悬停别的类时，当前类保持高亮、其余淡出
                data-dim={(hot !== null ? hot !== part.kind : kind !== null && kind !== part.kind) || undefined}
                style={{
                  flexGrow: part.tokens,
                  flexBasis: 0,
                  // 两端圆、接缝方：读起来是一根完整的条被切开，而不是几块独立色块
                  borderTopLeftRadius: n === 0 ? 8 : 2,
                  borderBottomLeftRadius: n === 0 ? 8 : 2,
                  borderTopRightRadius: n === shown.length - 1 ? 8 : 2,
                  borderBottomRightRadius: n === shown.length - 1 ? 8 : 2,
                  // 挤压波：每块比前一块晚 45ms，整条像被按了一下
                  "--ctx-wave": `${n * 45}ms`,
                } as React.CSSProperties} />
            )
          })}
        </div>
      ) : (
        /* 矩形图（squarified treemap）。三处刻意的设计：
           1) 间隙用 gap 而不是 border —— 之前 border-2 让每个块都缩进 2px，
              实际可点击区域比数据显示的小，且小块被边框吃掉一半；
              改 outer padding + 块内 inset 后，块与块之间的缝恒为 3px。
           2) 小色块只显示名称，Token 与占比靠 title / 悬停联动区读 ——
              之前 6.3% 在 1.7K 的小块里被裁成「6.3」，反而更乱。
           3) 占比 ≥12% 的块把数值放大一档，大的块不会显得空。 */
        <div
          ref={treeRef}
          className="relative h-[200px] rounded-lg bg-jn-stage p-[3px]"
          onClick={(event) => { if (event.target === event.currentTarget) press(null) }}
          onPointerLeave={() => setHot(null)}
        >
          {treemap(parts, ctxWindow, treeW || 900, TREEMAP_H_PX).map((tile) => {
            /* 剩余空间块：不参与图例/筛选/悬停，只表达「窗口还有多少余量」 */
            if (tile.free) {
              const pct = ctxWindow ? Math.round((tile.tokens / ctxWindow) * 100) : null
              const wide = (tile.w * (treeW || 600)) >= 80
              return (
                <div key="__free"
                  className="absolute flex flex-col items-center justify-center gap-0.5 overflow-hidden rounded-[6px] text-center"
                  style={{
                    left: `calc(${tile.x * 100}% + 2px)`,
                    top: `calc(${tile.y * 100}% + 2px)`,
                    width: `calc(${tile.w * 100}% - 3px)`,
                    height: `calc(${tile.h * 100}% - 3px)`,
                    background: "color-mix(in srgb, var(--jn-text) 5%, transparent)",
                  }}
                  title={t("剩余上下文空间 {tokens}", { tokens: compactTokens(tile.tokens) })}
                >
                  {wide && <span className="text-[11px] text-jn-text-3">{t("剩余", undefined, "treemap")}</span>}
                  {wide && <span className="text-[11px] tabular-nums text-jn-text-3">{compactTokens(tile.tokens)}</span>}
                  {wide && pct != null && <span className="text-[11px] tabular-nums text-jn-text-3/70">{pct}%</span>}
                </div>
              )
            }
            const meta = kindMeta(tile.kind ?? "unknown")
            const share = total > 0 ? tile.tokens / total : 0
            const pct = (share * 100).toFixed(1)
            /* 块与块之间的缝：固定 3px。小到 4px 高的块减完会变成负高度，
               浏览器按 0 处理或按内容撑开，看上去就像从画布边上溢出来。
               所以按实际高度收缝：不足 10px 的块只留 1px。 */
            const rawW = tile.w * (treeW || 600)
            const rawH = tile.h * TREEMAP_H_PX
            const gapW = rawW < 40 ? 1 : 3
            const gapH = rawH < 10 ? 1 : 3
            /* 按「像素尺寸」而不是「占比」决定信息密度 —— 占比 12% 的块可能又宽又扁，
               64px 高装不下三行（实测会被裁成半个字）。这里换算成真实像素： */
            const tw = tile.w * (treeW || 600) - gapW
            const th = tile.h * TREEMAP_H_PX - gapH
            /* 内边距按块高自适应：p-2 上下共 16px 比薄块本身还高，
               内容会撑破边界（现场：4px 高的「会话」块被挤到底边外）。 */
            const pad = th < 16 ? 1 : 8
            const innerH = th - pad * 2
            const innerW = tw - pad * 2
            /* 三行：13px 名称 + 15px 数值 + 12px 占比 ≈ 48px，留余量到 52；
               两行：12px + 12px ≈ 28px，留余量到 30。 */
            const big = innerH >= 52 && innerW >= 92
            const mid = innerH >= 30 && innerW >= 52
            return (
              <button key={tile.kind ?? "unknown"} type="button" onClick={() => press(kind === tile.kind ? null : tile.kind!)}
                onPointerEnter={() => setHot(tile.kind)} onFocus={() => setHot(tile.kind)}
                title={tile.floored
                  ? t("{label} · {tokens}（{pct}%） · 面积已放大便于点击", { label: t(meta.label), tokens: compactTokens(tile.tokens), pct })
                  : t("{label} · {tokens}（{pct}%）", { label: t(meta.label), tokens: compactTokens(tile.tokens), pct })}
                className={cn(
                  "absolute flex flex-col items-start justify-start gap-0.5 overflow-hidden text-left outline-none",
                  "focus-visible:outline-2 focus-visible:outline-jn-primary",
                  "transition-[opacity,scale] duration-150 motion-safe:active:scale-[0.985]",
                  meta.fill, meta.ink,
                  // 悬停优先于筛选，与堆叠条同一套规则
                  (hot !== null ? hot !== tile.kind : kind !== null && kind !== tile.kind) && "opacity-35",
                )}
                style={{
                  left: `calc(${tile.x * 100}% + 2px)`,
                  top: `calc(${tile.y * 100}% + 2px)`,
                  width: `calc(${tile.w * 100}% - ${gapW}px)`,
                  height: `calc(${tile.h * 100}% - ${gapH}px)`,
                  padding: pad,
                  borderRadius: 6,
                }}>
                <span className={cn("w-full truncate font-semibold", big ? "text-[13px]" : "text-[11px]")}>
                  {t(meta.label)}
                </span>
                {mid && (
                  <span className={cn("w-full truncate tabular-nums opacity-80", big ? "text-[15px] font-semibold" : "text-[11px]")}>
                    {compactTokens(tile.tokens)}
                  </span>
                )}
                {big && <span className="text-[11px] tabular-nums opacity-70">{pct}%</span>}
              </button>
            )
          })}
        </div>
      )}
      {/* 图例与条双向联动：悬停图例 → 对应的条块保持、其余淡出；
          悬停条 → 对应图例加底。这是 Bencho Context meter 的 hot 状态，
          只做视觉提示，不改变筛选（筛选仍是 click）。 */}
      <div className="flex flex-wrap items-center gap-x-1 gap-y-1" onPointerLeave={() => setHot(null)}>
        {parts.map((part) => {
          const meta = kindMeta(part.kind)
          const on = hot === part.kind
          const dim = hot !== null && !on
          return (
            <button
              key={part.kind}
              type="button"
              onPointerEnter={() => setHot(part.kind)}
              onFocus={() => setHot(part.kind)}
              onBlur={() => setHot(null)}
              aria-label={`${t(meta.label)} ${compactTokens(part.tokens)}`}
              className={cn(
                "flex items-center gap-1.5 rounded-md px-1.5 py-0.5 text-[11px] outline-none transition-colors duration-150",
                "focus-visible:outline-2 focus-visible:outline-jn-primary",
                on ? "bg-jn-stage text-jn-text" : "text-jn-text-3",
                dim && "opacity-45",
              )}
            >
              <span aria-hidden className={cn("size-[7px] shrink-0 rounded-[2px]", meta.fill)} />
              <span className="whitespace-nowrap">{t(meta.label)}</span>
              <span className="tabular-nums">{compactTokens(part.tokens)}</span>
              {/* 悬停时补上占比——平时不占位置，避免图例跳动 */}
              {on && part.share != null && (
                <span className="tabular-nums text-jn-primary-ink">{(part.share * 100).toFixed(1)}%</span>
              )}
            </button>
          )
        })}
      </div>
      {/* 悬停也能读详情：鼠标扫过条/图例时就显示，不用先点击筛选。
          悬停优先（hot），其次是已选（kind）。 */}
      {(hot !== null || selected) && (() => {
        const shown = hot !== null ? parts.find((part) => part.kind === hot) : selected
        if (!shown) return null
        const meta = kindMeta(shown.kind)
        const isHot = hot !== null
        return (
          <p className={cn("text-[11px]", isHot ? "text-jn-text-3" : "text-jn-primary-ink")}>
            {isHot ? t("悬停：") : t("已选：")}
            <b className="font-medium text-jn-text">{t(meta.label)}</b>
            {" · "}{compactTokens(shown.tokens)}
            {shown.share != null && ` (${(shown.share * 100).toFixed(1)}%)`}
            {!isHot && <span className="text-jn-text-3">{" / "}{t("点击空白或「全部」清除筛选")}</span>}
          </p>
        )
      })()}
    </div>
  )
}

/**
 * 明细表列定义：按容器宽度三档降列（表头 / 数据行 / 展开子行三处必须用同一套，否则错位）。
 * 五列固定宽合计约 425px + 间距与内边距，右侧详情面板窄于 ~560px 时 Token 列被裁出面板
 * （2026-11-17 尺寸扫描）。降级顺序按可推断性：「占输入」占比可由 Token 与总数推断先收，
 * 「类别」已在筛选 chips 里表达次收；名称 / 次数 / Token 三列始终保留。
 * 注意类名写死字面量——Tailwind 4 静态扫描，模板串拼接的类不会生成。
 */
const ITEM_GRID = [
  "grid-cols-[minmax(0,1fr)_110px_60px_100px_155px]",
  "@max-[619px]:grid-cols-[minmax(0,1fr)_110px_60px_100px]",
  "@max-[459px]:grid-cols-[minmax(0,1fr)_60px_100px]",
].join(" ")

function ItemTable({ rows, counted, expanded, onToggle, snapshotId }: {
  rows: TableRow[]
  counted: boolean
  expanded: Set<string>
  onToggle: (key: string) => void
  snapshotId: number
}) {
  const { t } = useI18n()
  return (
    <div className="flex flex-col overflow-hidden rounded-xl border border-jn-line">
      <div className={cn("grid gap-3.5 bg-jn-surface px-4 py-2 text-[11px] text-jn-text-3", ITEM_GRID)}>
        <span className="whitespace-nowrap">{t("名称 / 来源")}</span>
        <span className="whitespace-nowrap @max-[459px]:hidden">{t("类别")}</span>
        <span className="whitespace-nowrap">{t("次数")}</span>
        <span className="whitespace-nowrap">{counted ? t("Token · 换算") : t("Token · 估算")}</span>
        <span className="whitespace-nowrap @max-[619px]:hidden">{t("占输入")}</span>
      </div>
      {rows.length === 0 && <p className="border-t border-jn-line px-4 py-6 text-center text-[12px] text-jn-text-3">{t("没有符合条件的条目。")}</p>}
      {rows.map((row) => {
        const open = expanded.has(row.key)
        const meta = kindMeta(row.kind)
        return (
          <div key={row.key} className="border-t border-jn-line">
            <button type="button" disabled={!row.expand} onClick={() => onToggle(row.key)} aria-expanded={row.expand ? open : undefined}
              className={cn("grid w-full items-center gap-3.5 px-4 py-2 text-left outline-none enabled:hover:bg-jn-surface/60 focus-visible:outline-2 focus-visible:outline-jn-primary", ITEM_GRID)}>
              <span className="flex min-w-0 items-center gap-2">
                {row.expand
                  ? <ChevronRight aria-hidden className={cn("size-3 shrink-0 text-jn-text-3 motion-safe:transition-transform motion-safe:duration-150", open && "rotate-90")} />
                  : <span aria-hidden className="size-3 shrink-0" />}
                <span className="flex min-w-0 flex-col gap-0.5">
                  <span className="truncate text-[12px] font-medium text-jn-text" title={row.title}>{row.name}</span>
                  <span className="truncate text-[11px] text-jn-text-3" title={row.subtitle}>{row.subtitle}</span>
                </span>
              </span>
              <span className="text-[11px] text-jn-text-3 @max-[459px]:hidden">{t(meta.label)}</span>
              <span className="text-[11px] tabular-nums text-jn-text-3">{row.countText}</span>
              <span className="text-[11px] tabular-nums text-jn-text-3">{compactTokens(row.tokens)}</span>
              <span className="@max-[619px]:hidden"><ShareCell share={row.share} fill={meta.fill} /></span>
            </button>
            {open && row.expand === "calls" && row.tool && <CallsPanel snapshotId={snapshotId} tool={row.tool} counted={counted} />}
            {open && row.expand !== "calls" && row.children.length > 0 && (
              <div className="flex flex-col bg-jn-surface/40 py-1">
                {row.children.map((child) => (
                  <div key={child.key} className={cn("grid items-center gap-3.5 py-1.5 pl-[42px] pr-4 text-[11px]", ITEM_GRID)}>
                    <span className="flex min-w-0 flex-col">
                      <span className="truncate text-jn-text" title={child.name}>{child.name}</span>
                      {child.sub && <span className="truncate text-jn-text-3">{child.sub}</span>}
                    </span>
                    <span className="@max-[459px]:hidden" />
                    <span />
                    <span className="tabular-nums text-jn-text-3">{compactTokens(child.tokens)}</span>
                    <span className="@max-[619px]:hidden"><ShareCell share={child.share} fill={meta.fill} /></span>
                  </div>
                ))}
              </div>
            )}
          </div>
        )
      })}
    </div>
  )
}

function ShareCell({ share, fill }: { share: number | null; fill: string }) {
  return (
    <span className="flex items-center gap-2">
      <span className="w-11 shrink-0 text-[11px] tabular-nums text-jn-text-3">{share == null ? "—" : `${(share * 100).toFixed(1)}%`}</span>
      <span className="h-1 flex-1 overflow-hidden rounded-full bg-jn-track">
        <span className={cn("block h-full rounded-full", fill === "bg-jn-track" || fill === "bg-jn-stage" || fill === "bg-jn-primary-wash" || fill === "bg-jn-track" ? "bg-jn-primary" : fill)} style={{ width: `${Math.min(100, (share ?? 0) * 100)}%` }} />
      </span>
    </span>
  )
}

/** 某个工具的单次返回（V10-05）：只有脱敏摘要，正文未采集 */
function CallsPanel({ snapshotId, tool, counted }: { snapshotId: number; tool: string; counted: boolean }) {
  const { t } = useI18n()
  const [calls, setCalls] = useState<ContextToolResultDto[] | null | undefined>(undefined)
  const [all, setAll] = useState(false)
  useEffect(() => {
    let alive = true
    gatewayApi.contextToolItems(snapshotId, tool).then((rows) => { if (alive) setCalls(rows) }).catch(() => { if (alive) setCalls(null) })
    return () => { alive = false }
  }, [snapshotId, tool])
  if (calls === undefined) return <div className="px-[42px] py-3 text-[11px] text-jn-text-3">{t("正在读取单次返回…")}</div>
  if (calls === null) return <div className="px-[42px] py-3 text-[11px] text-jn-danger">{t("单次返回读取失败。")}</div>
  const { lines, total, tokens } = callLines(calls, all ? null : CALLS_PREVIEW)
  if (total === 0) return <div className="px-[42px] py-3 text-[11px] text-jn-text-3">{t("这次请求没有记下 {tool} 的单次返回（每次请求最多记 200 条）。", { tool })}</div>
  return (
    <div className="flex flex-col gap-2 bg-jn-surface/40 py-3 pl-[42px] pr-4">
      <div className="flex items-center gap-3 text-[11px] text-jn-text-3">
        <span>
          {counted
            ? t("本次输入保留 {total} 条返回 · 合计 {tokens} Token（按实测换算）", { total, tokens: compactTokens(tokens) })
            : t("本次输入保留 {total} 条返回 · 合计 {tokens} Token（估算）", { total, tokens: compactTokens(tokens) })}
        </span>
        <span className="flex-1" />
        {total > CALLS_PREVIEW && (
          <button type="button" onClick={() => setAll((value) => !value)} className="font-medium text-jn-primary-ink outline-none hover:underline focus-visible:outline-2 focus-visible:outline-jn-primary">
            {all ? t("只看最近几条") : t("查看全部 {total} 条 →", { total })}
          </button>
        )}
      </div>
      {lines.map((line) => (
        <div key={line.key} className="flex flex-col gap-1 rounded-lg bg-jn-surface px-3 py-2">
          <span className="flex min-w-0 items-center gap-2 text-[11px]">
            <span className="shrink-0 tabular-nums text-jn-text-3">#{line.index}</span>
            <span className="min-w-0 flex-1 truncate font-mono text-jn-text" title={line.target}>{line.target}</span>
            <span className="shrink-0 tabular-nums text-jn-text-3">{line.tokens}</span>
          </span>
          <span className="text-[11px] text-jn-text">{line.summary}</span>
          <span className="text-[11px] text-jn-text-3">{line.masked ? t("已脱敏摘要（本机路径、用户名或凭证已替换） / 正文未采集") : t("摘要 / 正文未采集")}</span>
        </div>
      ))}
    </div>
  )
}

function StateCard({ title, detail, action }: { title: string; detail: string; action?: { label: string; run: () => void } }) {
  return (
    <div className="flex items-center gap-4 rounded-xl border border-jn-line px-5 py-4">
      <span className="flex min-w-0 flex-1 flex-col gap-1">
        <span className="text-[12px] font-semibold text-jn-text">{title}</span>
        <span className="text-[11px] text-jn-text-3">{detail}</span>
      </span>
      {action && (
        <button type="button" onClick={action.run}
          className="flex h-9 shrink-0 items-center gap-1.5 rounded-lg border border-jn-line px-3 text-[12px] font-medium text-jn-text outline-none hover:bg-jn-well focus-visible:outline-2 focus-visible:outline-jn-primary">
          <RefreshCw aria-hidden className="size-3.5 text-jn-text-3" />{action.label}
        </button>
      )}
    </div>
  )
}

function Skeleton({ lines, label }: { lines: number; label: string }) {
  return (
    <div role="status" aria-label={label} className="flex flex-col gap-2 rounded-xl border border-jn-line p-4">
      <span className="text-[11px] text-jn-text-3">{label}</span>
      {Array.from({ length: lines }, (_, i) => <span key={i} className="h-3 rounded bg-jn-surface motion-safe:animate-pulse" style={{ width: `${90 - i * 9}%` }} />)}
    </div>
  )
}
