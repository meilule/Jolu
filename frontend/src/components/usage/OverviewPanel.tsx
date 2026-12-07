/**
 * 用量统计 · 概览 —— 设计稿 `docs/ui/jolu-new.pen` R1-04（浅色 / 深色）。
 *
 * 四张指标卡全部经 `MetricCard` + `DataValue` + `SourceNote` 表达，
 * 区分确定读数、零值、估算（≈）、未知；趋势图为四色堆叠柱图，模型分布用 `BarRow`。
 */
import { useState } from "react"
import { i18nKey, useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import { bucketLabel, changeText, formatMoney, formatPercent, formatTokens, modelDisplayName, providerTokenCell, share, unpricedModels, unpricedNote } from "@/lib/usageStats"
import { convertFromUsd, type FxState } from "@/lib/costCurrency"
import { projectName } from "@/lib/sessionThreads"
import type { StatsModelRowDto, StatsOverviewDto, StatsTrendBucketDto } from "@/lib/api"
import { providerName } from "@/lib/providerCatalog"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import type { PlatformId } from "@/types"
import { Card, CardTitle } from "./usageControls"
import { TrendChart, TrendLegend, type TrendMode } from "./TrendChart"
import { MetricGrid } from "../ui/MetricGrid"
import { Icon } from "@/icons"
import { BarRow, Button, DataValue, MetricCard, SourceNote, Tabs, vizSeriesAt } from "@/ui"

const MODES: { value: TrendMode; label: string }[] = [
  { value: "tokens", label: i18nKey("Token") },
  { value: "requests", label: i18nKey("请求") },
  { value: "cost", label: i18nKey("费用") },
  { value: "cache_hit_rate", label: i18nKey("命中率") },
]

export function OverviewPanel({ data, isToday, fx, onDrillBucket, onDrillModel, onOpenSession, onOpenPricing }: {
  fx: FxState
  data: StatsOverviewDto
  isToday: boolean
  onDrillBucket: (point: StatsTrendBucketDto) => void
  onDrillModel: (model: StatsModelRowDto) => void
  onOpenSession: (target?: { platform: string; sessionId: string }) => void
  onOpenPricing?: () => void
}) {
  const { t } = useI18n()
  const [mode, setMode] = useState<TrendMode>("tokens")
  const trendTitle = (currentMode: TrendMode): string => {
    if (currentMode === "cache_hit_rate") return isToday ? t("今日缓存命中率") : t("缓存命中率")
    if (currentMode === "cost") return isToday ? t("今日费用") : t("费用趋势")
    if (currentMode === "requests") return isToday ? t("今日调用") : t("调用趋势")
    return isToday ? t("今日用量") : t("用量趋势")
  }
  const missingModels = unpricedModels(data.cost)
  const costTitle = missingModels.length
    ? t("未收录价目的模型（{count}）：\n{models}", { count: missingModels.length, models: missingModels.join("\n") })
    : undefined

  const total = data.tokens.total ?? data.token_coverage.known_total
  const partial = data.tokens.total === null && total !== null
  const cacheRate = data.cache_hit_rate ?? data.token_coverage.cache_hit_rate
  const partialCache = cacheRate !== null && data.token_coverage.cache_requests < data.requests
  const change = partial ? null : changeText(data.tokens.total, data.previous_total)
  const cancelled = data.cancelled ?? 0
  const unknown = data.unknown ?? 0
  const success = data.requests ? (data.requests - data.failed - cancelled - unknown) / data.requests : null
  const topModels = data.models.filter((m) => (m.known_tokens ?? m.tokens) !== 0).slice(0, 5)
  const unattributed = data.requests - data.attributed
  const costAmount = data.cost.priced_requests ? convertFromUsd(data.cost.amount, fx) : null
  const scopeLabel = isToday ? t("今天") : t("所选范围")
  const cardScope = (target: TrendMode) =>
    mode === target ? (
      <span className="inline-flex items-center gap-1 font-medium text-jn-primary-ink">
        <span aria-hidden className="size-1.5 rounded-full bg-jn-primary" />
        {t("当前图表")}
      </span>
    ) : (
      scopeLabel
    )
  const requestCompare = [
    t("成功率 {rate}", { rate: formatPercent(success) }),
    t("{count} 次失败", { count: data.failed }),
    ...(cancelled ? [t("{count} 次已取消", { count: cancelled })] : []),
    ...(unknown ? [t("{count} 次状态未知", { count: unknown })] : []),
  ].join(" · ")

  return (
    <>
      <MetricGrid>
        <MetricCard
          active={mode === "tokens"}
          onClick={() => setMode("tokens")}
          title={
            <span className="inline-flex items-center gap-1.5">
              <Icon name="layers" size="sm" className="text-jn-text-3" />
              {partial ? t("已知 Token") : t("总 Token")}
            </span>
          }
          scope={cardScope("tokens")}
          value={
            total === null ? (
              <DataValue state="unknown" note={t("未提供")} />
            ) : (
              <DataValue
                state={total === 0 ? "zero" : "value"}
                value={total}
                format={(v) => formatTokens(v)}
                className="[&>span:first-child]:text-[28px] [&>span:first-child]:font-bold [&>span:first-child]:leading-none"
              />
            )
          }
          compare={
            partial
              ? t("{known} / {total} 次有 Token · {missing} 次未提供", {
                  known: data.token_coverage.known_requests,
                  total: data.requests,
                  missing: data.requests - data.token_coverage.known_requests,
                })
              : change
                ? t("{compare} {change}", { compare: isToday ? t("较昨天同时段") : t("较上一周期"), change })
                : t("本机汇总统计")
          }
          source={<SourceNote source="native" coverage={partial ? t("已知部分小计") : undefined} />}
        />

        <MetricCard
          active={mode === "requests"}
          onClick={() => setMode("requests")}
          title={
            <span className="inline-flex items-center gap-1.5">
              <Icon name="activity" size="sm" className="text-jn-text-3" />
              {t("调用次数")}
            </span>
          }
          scope={cardScope("requests")}
          value={
            <DataValue
              state={data.requests === 0 ? "zero" : "value"}
              value={data.requests}
              unit={t("次")}
              className="[&>span:first-child]:text-[28px] [&>span:first-child]:font-bold [&>span:first-child]:leading-none"
            />
          }
          compare={requestCompare}
          source={<SourceNote source="mixed" coverage={t("本机记录与网关流水")} />}
        />

        <MetricCard
          active={mode === "cost"}
          onClick={() => setMode("cost")}
          title={
            <span className="inline-flex items-center gap-1.5" title={costTitle}>
              <Icon name="coins" size="sm" className="text-jn-text-3" />
              {t("估算费用 · {currency}", { currency: fx.currency })}
            </span>
          }
          scope={cardScope("cost")}
          value={
            costAmount === null ? (
              <DataValue state="unknown" note={t("未计价")} />
            ) : (
              <DataValue
                state="estimated"
                value={costAmount}
                format={(v) => formatMoney(v, fx.currency)}
                note={t("估算")}
                className="[&>span:nth-child(2)]:text-[28px] [&>span:nth-child(2)]:font-bold [&>span:nth-child(2)]:leading-none"
              />
            )
          }
          compare={
            <span className="inline-flex flex-wrap items-center gap-1.5" title={costTitle}>
              <span>{unpricedNote(data.cost)}</span>
              {onOpenPricing && missingModels.length > 0 && (
                <button
                  type="button"
                  onClick={(event) => {
                    event.stopPropagation()
                    onOpenPricing()
                  }}
                  className="font-medium text-jn-primary-ink hover:underline"
                >
                  {t("去补价")}
                </button>
              )}
            </span>
          }
          source={
            <SourceNote
              source="native"
              coverage={
                (data.cost.api_amount ?? 0) > 0 && (data.cost.subscription_amount ?? 0) > 0
                  ? t("API {api} · 订阅等价 {sub}", {
                      api: formatMoney(convertFromUsd(data.cost.api_amount ?? 0, fx), fx.currency),
                      sub: formatMoney(convertFromUsd(data.cost.subscription_amount ?? 0, fx), fx.currency),
                    })
                  : t("按生效价目推算 · 不含月费")
              }
            />
          }
        />

        <MetricCard
          active={mode === "cache_hit_rate"}
          onClick={() => setMode("cache_hit_rate")}
          title={
            <span className="inline-flex items-center gap-1.5">
              <Icon name="spark" size="sm" className="text-jn-text-3" />
              {t("输入缓存命中率")}
            </span>
          }
          scope={cardScope("cache_hit_rate")}
          value={
            cacheRate === null ? (
              <DataValue state="unknown" note={t("无输入数据")} />
            ) : (
              <DataValue
                state={cacheRate === 0 ? "zero" : "value"}
                value={cacheRate}
                format={(v) => formatPercent(v)}
                className="[&>span:first-child]:text-[28px] [&>span:first-child]:font-bold [&>span:first-child]:leading-none"
              />
            )
          }
          compare={
            partialCache
              ? t("{known} / {total} 次可计算 · 基于已知输入", { known: data.token_coverage.cache_requests, total: data.requests })
              : t("缓存读取 / 全部输入 Token")
          }
          source={<SourceNote source="native" />}
        />
      </MetricGrid>

      <div className="grid min-h-[282px] grid-cols-1 gap-3.5 lg:grid-cols-[minmax(0,644fr)_minmax(0,348fr)]">
        <Card className="flex flex-col gap-3 p-5">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-baseline gap-2">
              <h3 className="text-sm font-semibold text-jn-text">{trendTitle(mode)}</h3>
              <span className="text-[11px] text-jn-text-3">{bucketLabel(data.trend.bucket)}</span>
            </div>
            <Tabs
              style="segment"
              value={mode}
              onChange={setMode}
              items={MODES.map((m) => ({ key: m.value, label: t(m.label) }))}
            />
          </div>
          <TrendLegend mode={mode} />
          <TrendChart points={data.trend.points} bucket={data.trend.bucket} mode={mode} fx={fx} onDrill={onDrillBucket} />
        </Card>

        <Card className="flex flex-col gap-3 p-5">
          <CardTitle title={t("模型分布")} note={partial ? t("按已知 Token") : t("按 Token")} />
          <div className="flex flex-col gap-2">
            {topModels.length ? topModels.map((m, index) => {
              const known = m.known_tokens ?? m.tokens
              const ratio = share(known, total)
              const cell = providerTokenCell({
                requests: m.requests,
                tokens: m.tokens,
                known_tokens: known ?? 0,
                known_requests: m.known_requests ?? m.requests,
              })
              return (
                <BarRow
                  key={`${m.platform}-${m.model}`}
                  label={modelDisplayName(m.model)}
                  value={cell.value}
                  percentText={formatPercent(ratio)}
                  ratio={ratio}
                  series={vizSeriesAt(index)}
                  title={m.model ?? undefined}
                  note={cell.note}
                  onClick={() => onDrillModel(m)}
                />
              )
            }) : <span className="py-4 text-xs text-jn-text-3">{t("范围内没有带模型名的记录")}</span>}
          </div>
        </Card>
      </div>

      <div className="grid grid-cols-1 gap-3.5 lg:grid-cols-2">
        <Card className="flex min-h-[268px] flex-col gap-2 p-5">
          <CardTitle title={t("供应商用量")} note={t("Token · 调用次数")} />
          <div className="flex flex-col gap-1">
            {data.providers.map((p) => {
              const cell = providerTokenCell(p)
              return (
                <div key={p.platform} className="flex min-h-9 items-center gap-2.5 rounded-[12px] px-2 text-xs hover:bg-jn-well">
                  <span className="grid size-5 shrink-0 place-items-center"><PlatformLogo platform={p.platform as PlatformId} size={15} /></span>
                  <span className="min-w-0 flex-1 truncate font-medium text-jn-text">{providerName(p.platform)}</span>
                  {cell.note ? (
                    <span className="flex shrink-0 flex-col items-end">
                      <span className="tnum font-semibold leading-3 text-jn-text">{cell.value}</span>
                      <span className="tnum text-note leading-3 text-jn-text-3">{cell.note}</span>
                    </span>
                  ) : (
                    <span className="tnum font-semibold text-jn-text">{cell.value}</span>
                  )}
                  <span className="tnum w-16 text-right text-xs text-jn-text-3">{t("{count} 次", { count: p.requests })}</span>
                </div>
              )
            })}
          </div>
          <span className="flex-1" />
          <SourceNote
            source="mixed"
            coverage={t("{attributed} / {total} 次可归属账号 · {unattributed} 次未归属", { attributed: data.attributed, total: data.requests, unattributed })}
          />
        </Card>

        <Card className="flex min-h-[268px] flex-col gap-2 p-5">
          <div className="flex items-center justify-between">
            <h3 className="text-sm font-semibold text-jn-text">{t("高消耗会话")}</h3>
            <Button kind="soft" size="sm" icon="arrowRight" onClick={() => onOpenSession()}>
              {t("查看会话")}
            </Button>
          </div>
          <div className="flex flex-col gap-1">
            {data.sessions.length ? data.sessions.map((s, index) => (
              <button
                key={`${s.platform}-${s.session_id}`}
                type="button"
                onClick={() => onOpenSession({ platform: s.platform, sessionId: s.session_id })}
                className="jn-interactive flex min-h-11 items-center gap-2.5 rounded-[14px] px-2 py-1.5 text-left outline-none hover:bg-jn-well"
              >
                <span className={cn("tnum grid size-7 shrink-0 place-items-center rounded-[10px] bg-jn-well font-mono text-[11px] font-bold", index === 0 ? "text-jn-primary-ink" : "text-jn-text-3")}>
                  {String(index + 1).padStart(2, "0")}
                </span>
                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="truncate text-xs font-semibold text-jn-text">{s.title ?? t("会话 {id}", { id: s.session_id.slice(0, 8) })}</span>
                  <span className="truncate text-[11px] text-jn-text-3">{s.cwd ? `${projectName(s.cwd)} · ${providerName(s.platform)}` : providerName(s.platform)}</span>
                </span>
                <span className="tnum text-xs font-semibold text-jn-text" title={s.unknown_requests ? t("{count} 次未提供 Token，只计已知部分", { count: s.unknown_requests }) : undefined}>
                  {s.unknown_requests ? t("已知 {tokens}", { tokens: formatTokens(s.tokens) }) : formatTokens(s.tokens)}
                </span>
                <Icon name="next" size="sm" className="text-jn-text-3" />
              </button>
            )) : <span className="py-2 text-xs text-jn-text-3">{t("范围内没有可归入会话的记录")}</span>}
          </div>
        </Card>
      </div>
      <p className="text-xs text-jn-text-3" title={t("缓存四项按互斥口径统计；费用仅汇总已计价记录。")}>{t("本机统计，不等于服务方账单")}</p>
    </>
  )
}
