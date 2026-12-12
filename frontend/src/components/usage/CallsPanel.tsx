import { i18nKey, useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import { billingModeLabel, callSourceLabel, callStatus, effortLabel, formatMoney, formatSeconds, formatSpeed, formatTokens, formatUnitPrice, modelDisplayName, outputSpeed, overallSpeed, unpricedReasonText } from "@/lib/usageStats"
import { convertFromUsd, type FxState } from "@/lib/costCurrency"
import type { StatsCallPageDto, StatsCallRowDto } from "@/lib/api"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import type { PlatformId } from "@/types"
import { Card } from "./usageControls"
import { Button, Pagination, StatusPill } from "@/ui"

/** 调用明细表头列宽（R1-53：缓存拆分为缓存读与缓存写，1280px 窗口零裁切） */
const COLUMNS: readonly [string, string][] = [
  [i18nKey("时间 ↓", "col"), "w-[66px] shrink-0"], [i18nKey("模型", "col"), "min-w-[152px] flex-1"], [i18nKey("输入", "col"), "w-[56px] shrink-0"], [i18nKey("缓存读", "col"), "w-[58px] shrink-0"], [i18nKey("缓存写", "col"), "w-[56px] shrink-0"], [i18nKey("输出", "col"), "w-[52px] shrink-0"],
  [i18nKey("总 Token", "col"), "w-[68px] shrink-0"], [i18nKey("总成本", "col"), "w-[64px] shrink-0"], [i18nKey("延迟", "col"), "w-[132px] shrink-0"], [i18nKey("思考强度", "col"), "w-[56px] shrink-0"], [i18nKey("状态", "col"), "w-[78px] shrink-0"],
]

function time(ts: number): string {
  const d = new Date(ts)
  return [d.getHours(), d.getMinutes(), d.getSeconds()].map((n) => String(n).padStart(2, "0")).join(":")
}

function monthDay(ts: number): string {
  const d = new Date(ts)
  return `${String(d.getMonth() + 1).padStart(2, "0")}/${String(d.getDate()).padStart(2, "0")}`
}

/** 调用明细表格与选中调用的详情（画板 34）。「—」表示未取得或未计价，失败请求不默认免费 */
export function CallsPanel({ data, selectedId, fx, onSelect, onPage, onOpenSession, onOpenPricing }: {
  data: StatsCallPageDto
  selectedId: number | null
  fx: FxState
  onSelect: (id: number) => void
  onPage: (page: number) => void
  onOpenSession: (target: { platform: string; sessionId: string }) => void
  onOpenPricing?: (model: string | null) => void
}) {
  const { t } = useI18n()
  const selected = data.rows.find((r) => r.id === selectedId) ?? null
  return (
    <>
      <Card className="flex flex-col gap-1 p-3">
        <div className="flex items-center justify-between px-2 py-1">
          <span className="text-[13px] font-semibold text-jn-text">{t("{count} 条调用记录", { count: data.total_count })}</span>
          <span className="text-xs text-jn-text-3">{t("总成本为估算 · {currency} · {unpriced} 条未计价", { currency: fx.currency, unpriced: data.unpriced_count })}</span>
        </div>
        {/* 列宽固定且总宽超过容器时横向滚动：内容不再被右侧裁掉 */}
        <div className="overflow-x-auto">
          <div className="flex min-w-[920px] flex-col gap-0.5">
            <div className="flex h-8 items-center gap-1.5 px-3">
              {COLUMNS.map(([label, width]) => <span key={label} className={cn("text-[11.5px] font-medium text-jn-text-3", width)}>{t(label, undefined, "col")}</span>)}
            </div>
            {data.rows.map((row, index) => <CallRow key={row.id} row={row} striped={index % 2 === 0} active={row.id === selectedId} fx={fx} onSelect={() => onSelect(row.id)} />)}
            {!data.rows.length && <div className="px-4 py-8 text-center text-xs text-jn-text-3">{t("没有符合筛选条件的调用")}</div>}
          </div>
        </div>
        {data.page_count > 1 && (
          <div className="pt-2">
            <Pagination page={data.page} pageCount={data.page_count} onChange={onPage} summary={t("共 {total} 条 · 每页 {size} 条", { total: data.total_count, size: data.page_size })} />
          </div>
        )}
      </Card>
      {selected && <CallDetail row={selected} fx={fx} onOpenSession={onOpenSession} onOpenPricing={onOpenPricing} />}
      <p className="text-[11px] text-jn-text-3" title={t("导出遵循当前筛选，不包含 API Key 或对话正文。")}>{t("— 表示未取得或未计价 · 失败请求不默认免费")}</p>
    </>
  )
}

function Num({ value, className }: { value: number | null; className?: string }) {
  return <span className={cn("tnum text-[12px]", value === null ? "text-jn-text-3" : "text-jn-text", className)}>{formatTokens(value)}</span>
}

function CallRow({ row, striped, active, fx, onSelect }: { row: StatsCallRowDto; striped: boolean; active: boolean; fx: FxState; onSelect: () => void }) {
  const { t } = useI18n()
  const status = callStatus(row)
  const firstMs = row.first_token_ms !== null && row.first_token_ms > 0 ? row.first_token_ms : null
  const speed = outputSpeed(row)
  const overall = overallSpeed(row)
  const speedTip = speed?.estimated
    ? t("来源未提供首字时间，按总耗时估算输出速率（含首字等待，实际生成更快）")
    : speed && overall !== null
      ? t("纯生成速度（已扣首字）{tps} tok/s · 含首字均速 ≈ {overall} tok/s（与 CCS 同口径）", { tps: speed.tps.toFixed(1), overall: overall.toFixed(1) })
      : undefined
  const metric = (label: string, value: string, known: boolean, tip?: string) => (
    <span className="flex h-3.5 items-center gap-1.5" title={tip}>
      <span className="text-[11px] text-jn-text-3">{label}</span>
      <span className={cn("tnum text-[11.5px] font-medium", known ? "text-jn-primary-ink" : "text-jn-text-3")}>{value}</span>
    </span>
  )
  return (
    <button
      type="button"
      aria-pressed={active}
      onClick={onSelect}
      className={cn(
        "jn-interactive flex h-[54px] w-full items-center gap-1.5 rounded-[12px] border px-3 text-left outline-none [.density-compact_&]:h-[44px]",
        active
          ? "border-jn-primary-soft bg-jn-primary-wash"
          : striped
            ? "border-transparent bg-jn-well hover:bg-jn-primary-wash/50"
            : "border-transparent bg-transparent hover:bg-jn-well",
      )}
    >
      <span className="tnum w-[66px] shrink-0 font-mono text-[11.5px] text-jn-text-2">{time(row.ts)}</span>
      <span className="flex min-w-[152px] flex-1 items-center gap-2 overflow-hidden" title={row.model ?? undefined}>
        <span className="grid size-5 shrink-0 place-items-center"><PlatformLogo platform={row.platform as PlatformId} size={16} /></span>
        <span className="truncate font-mono text-xs font-medium text-jn-text">{modelDisplayName(row.model)}</span>
      </span>
      <Num value={row.fresh_input} className="w-[56px] shrink-0" />
      <Num value={row.cache_read} className={cn("w-[58px] shrink-0", (row.cache_read ?? 0) > 0 && "font-medium text-jn-primary-ink")} />
      <Num value={row.cache_write} className={cn("w-[56px] shrink-0", (row.cache_write ?? 0) > 0 && "font-medium text-jn-warning")} />
      <Num value={row.output} className="w-[52px] shrink-0" />
      <Num value={row.total} className="w-[68px] shrink-0 font-semibold" />
      <span className={cn("tnum w-[64px] shrink-0 text-xs", row.cost === null ? "text-jn-text-3" : "font-semibold text-jn-primary-ink")}>{formatMoney(convertFromUsd(row.cost, fx), fx.currency)}</span>
      <span className="flex w-[132px] shrink-0 items-center gap-[7px]">
        <span className="h-10 w-[3px] rounded-full bg-jn-viz-2" />
        <span className="flex flex-col gap-px">
          {metric(t("首字", undefined, "latency"), formatSeconds(firstMs), firstMs !== null, firstMs === null ? t("本机/原生日志未记录首字时间；经本地代理或模型路由可测得精确首字") : undefined)}
          {metric(t("总耗时", undefined, "latency"), formatSeconds(row.duration_ms), row.duration_ms !== null)}
          {metric(t("输出 TPS", undefined, "latency"), formatSpeed(speed), speed !== null, speedTip)}
        </span>
      </span>
      <span className={cn("w-[56px] shrink-0 text-[12px]", row.effort ? "text-jn-text" : "text-jn-text-3")}>{effortLabel(row.effort)}</span>
      <span className="w-[78px] shrink-0">
        <StatusPill tone={status.tone === "ok" ? "success" : status.tone === "error" ? "danger" : "neutral"}>
          {status.label}
        </StatusPill>
      </span>
    </button>
  )
}

function CallDetail({ row, fx, onOpenSession, onOpenPricing }: {
  row: StatsCallRowDto
  fx: FxState
  onOpenSession: (target: { platform: string; sessionId: string }) => void
  onOpenPricing?: (model: string | null) => void
}) {
  const { t } = useI18n()
  const firstMs = row.first_token_ms !== null && row.first_token_ms > 0 ? row.first_token_ms : null
  const speed = outputSpeed(row)
  const overall = overallSpeed(row)
  const latencyItems: [string, string, boolean, string | undefined, string | undefined][] = [
    [t("首字", undefined, "latency"), formatSeconds(firstMs), firstMs !== null, firstMs === null ? t("本机/原生日志不记录首字；经本地代理或模型路由可测得精确首字") : undefined, undefined],
    [t("总耗时", undefined, "latency"), formatSeconds(row.duration_ms), row.duration_ms !== null, firstMs === null && row.duration_ms !== null ? t("由源端起止时间或会话消息时间差计算") : undefined, undefined],
    [
      speed?.estimated ? t("输出 TPS（估算）") : t("输出 TPS", undefined, "latency"),
      formatSpeed(speed),
      speed !== null,
      speed?.estimated
        ? t("不含首字扣除，按总耗时计算的下限速率")
        : speed && overall !== null
          ? t("纯生成速度（已扣首字）{tps} tok/s · 含首字均速 ≈ {overall} tok/s（与 CCS 同口径）", { tps: speed.tps.toFixed(1), overall: overall.toFixed(1) })
          : undefined,
      speed && !speed.estimated && overall !== null ? t("含首字均速 ≈ {overall} tok/s（同 CCS）", { overall: overall.toFixed(1) }) : undefined,
    ],
  ]
  const items: [string, number | null][] = [
    [t("普通输入"), row.fresh_input], [t("输出"), row.output], [t("缓存读取"), row.cache_read], [t("缓存写入"), row.cache_write], [t("合计"), row.total],
  ]
  return (
    <Card className="flex flex-col gap-3 p-5">
      <div className="flex items-center gap-3">
        <span className="grid size-9 shrink-0 place-items-center rounded-[12px] bg-jn-well">
          <PlatformLogo platform={row.platform as PlatformId} size={20} />
        </span>
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <h3 className="text-sm font-semibold text-jn-text">{t("调用详情 · {time}", { time: time(row.ts) })}</h3>
          <span className="truncate text-xs text-jn-text-3" title={row.call_id}>
            {t("来源：{source}", { source: callSourceLabel(row.source) })}
            {row.billing_mode ? ` · ${billingModeLabel(row.billing_mode)}` : ""}
            {row.attribution?.name ? ` · ${row.attribution.name}` : ""}
            {" · "}
            {monthDay(row.ts)} · {row.call_id} · {row.cost === null ? t("未计价") : t("估算 {amount}", { amount: formatMoney(convertFromUsd(row.cost, fx), fx.currency) })}
          </span>
        </div>
        <Button
          kind="soft"
          size="sm"
          icon="external"
          disabled={!row.session_id}
          onClick={() => row.session_id && onOpenSession({ platform: row.platform, sessionId: row.session_id })}
        >
          {t("打开会话")}
        </Button>
      </div>
      <div className="grid grid-cols-3 gap-2.5">
        {latencyItems.map(([label, value, known, tip, sub]) => (
          <div key={label} title={tip} className="flex min-w-0 flex-col gap-1 rounded-[14px] bg-jn-well px-3.5 py-2.5">
            <span className="text-[11px] text-jn-text-3">{label}</span>
            <span className={cn("tnum font-mono text-[15px] font-bold", known ? "text-jn-primary-ink" : "text-jn-text-3")}>{value}</span>
            {sub && <span className="tnum text-[11px] text-jn-text-3">{sub}</span>}
          </div>
        ))}
      </div>
      <div className="grid grid-cols-5 gap-3 rounded-[16px] bg-jn-well p-3.5">
        {items.map(([label, value]) => (
          <div key={label} className="flex min-w-0 flex-col gap-1">
            <span className="text-[11px] text-jn-text-3">{label}</span>
            <span className={cn("tnum font-mono text-base font-bold", value === null ? "text-jn-text-3" : "text-jn-text")}>{formatTokens(value)}</span>
          </div>
        ))}
      </div>
      <CostBreakdown row={row} fx={fx} onOpenPricing={onOpenPricing} />
    </Card>
  )
}

/**
 * 单次调用费用拆解（价目与用量对齐展示）。
 * 金额以 `row.cost` 为准；这里只解释"怎么算的"，前端不重算总额，
 * 避免浮点/单位差异造成"明细加起来不等于总额"。
 */
function CostBreakdown({ row, fx, onOpenPricing }: { row: StatsCallRowDto; fx: FxState; onOpenPricing?: (model: string | null) => void }) {
  const { t } = useI18n()
  const p = row.price
  if (!p || row.cost === null) {
    return (
      <div className="flex items-center justify-between gap-2 rounded-[14px] bg-jn-well px-3.5 py-2.5 text-meta text-jn-text-3">
        <span>{unpricedReasonText(row)}</span>
        {onOpenPricing && row.unpriced_reason === "no_price" && (
          <Button kind="soft" size="sm" onClick={() => onOpenPricing(row.upstream_model || row.model)}>
            {t("去补价 / 映射")}
          </Button>
        )}
      </div>
    )
  }
  const cwTotal = row.cache_write ?? 0
  const cw1h = Math.min(Math.max(row.cache_write_1h ?? 0, 0), cwTotal)
  const cw5m = Math.max(0, cwTotal - cw1h)
  // 思考 / 工具提示只在后端确实另行计价时列出：多数来源的输出已含思考，再列一行各行之和就不等于合计
  const lines: { label: string; tokens: number | null; unit: number }[] = [
    { label: t("输入"), tokens: row.fresh_input, unit: p.input },
    ...(p.tool_billed ? [{ label: t("工具提示"), tokens: row.tool ?? 0, unit: p.input }] : []),
    { label: t("输出"), tokens: row.output, unit: p.output },
    ...(p.reasoning_billed ? [{ label: t("思考"), tokens: row.reasoning ?? 0, unit: p.output }] : []),
    { label: t("缓存读"), tokens: row.cache_read, unit: p.cached_input },
    { label: cw1h > 0 ? t("缓存写 5m") : t("缓存写"), tokens: cw5m, unit: p.cache_write ?? p.input },
    ...(cw1h > 0 ? [{ label: t("缓存写 1h"), tokens: cw1h, unit: p.cache_write_1h ?? p.cache_write ?? p.input }] : []),
  ].filter((line) => (line.tokens ?? 0) > 0 && line.unit > 0)

  const routedDifferent = p.pricing_model && row.model && p.pricing_model.toLowerCase() !== row.model.toLowerCase()

  return (
    <div className="flex flex-col gap-1.5 rounded-[14px] bg-jn-well px-3.5 py-2.5">
      <div className="flex flex-wrap items-center gap-1.5">
        <span className="text-meta font-medium text-jn-text">{t("费用拆解")}</span>
        {p.long_context && <Tag tone="warn">{t("长上下文加价")}</Tag>}
        {p.off_peak && <Tag tone="on">{t("谷时半价")}</Tag>}
        {p.multiplier !== undefined && p.multiplier !== 1 && p.source_kind !== "connection_free" && (
          <Tag tone="on">{t("倍率 {m}×", { m: p.multiplier })}</Tag>
        )}
        {p.source_kind === "connection_free" && <Tag tone="on">{t("连接设为免费")}</Tag>}
        {p.alias_from && <Tag tone="on">{t("映射自 {alias}", { alias: p.alias_from })}</Tag>}
        {routedDifferent && <Tag tone="on">{t("计价模型：{model}", { model: p.pricing_model })}</Tag>}
        <span className="flex-1" />
        <span className="text-note text-jn-text-3" title={p.source}>{shortSource(p.source)}</span>
      </div>
      {lines.map((line) => (
        <div key={line.label} className="flex items-baseline gap-2 text-note">
          <span className="w-16 shrink-0 text-jn-text-3">{line.label}</span>
          <span className="tnum w-16 shrink-0 text-right text-jn-text">{formatTokens(line.tokens)}</span>
          <span className="text-jn-text-3">×</span>
          <span className="tnum w-24 shrink-0 text-right text-jn-text">{formatUnitPrice(line.unit, fx)}</span>
          <span className="text-jn-text-3">=</span>
          <span className="tnum text-jn-text">{formatMoney(convertFromUsd(((line.tokens ?? 0) * line.unit) / 1_000_000, fx), fx.currency)}</span>
        </div>
      ))}
      <div className="flex items-baseline gap-2 border-t border-jn-line pt-1.5 text-meta">
        <span className="w-16 shrink-0 text-jn-text-3">{t("合计")}</span>
        <span className="flex-1" />
        <span className="tnum font-semibold text-jn-primary-ink">{formatMoney(convertFromUsd(row.cost, fx), fx.currency)}</span>
      </div>
    </div>
  )
}

function Tag({ tone, children }: { tone: "warn" | "on"; children: React.ReactNode }) {
  return (
    <span className={cn(
      "rounded px-1.5 py-0.5 text-note",
      tone === "warn" ? "bg-jn-danger-soft text-jn-danger" : "bg-jn-primary-wash text-jn-primary-ink",
    )}>
      {children}
    </span>
  )
}

/** 价目来源只显示域名，完整 URL 放 title */
function shortSource(url: string): string {
  const match = url.match(/^https?:\/\/([^/]+)/)
  return match ? match[1] : url
}
