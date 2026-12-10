import { i18nKey, t, translateDynamic, useI18n } from "@/i18n"
import type { QuotaPart } from "@/lib/accountCardPolicy"
import type { AccountQuotaMetadata } from "@/lib/api"
import { cn } from "@/lib/utils"

type RecentActivityItem = NonNullable<AccountQuotaMetadata["recent_activity"]>[number]

/** 后端账单给出的中文原因名；登记在这里，英文界面才能经 translateDynamic 找到译文。 */
export const RECENT_ACTIVITY_LABELS = [
  i18nKey("注册奖励"), i18nKey("网页注册奖励"), i18nKey("安装奖励"), i18nKey("客户端登录奖励"),
  i18nKey("邀请奖励"), i18nKey("受邀奖励"), i18nKey("每日签到"), i18nKey("任务奖励"),
  i18nKey("活动奖励"), i18nKey("连续签到奖励"), i18nKey("其他入账"), i18nKey("其他消耗"),
] as const

function activityTime(at: string): string {
  const date = new Date(at)
  if (!Number.isFinite(date.getTime())) return at
  const two = (n: number) => String(n).padStart(2, "0")
  return `${two(date.getMonth() + 1)}-${two(date.getDate())} ${two(date.getHours())}:${two(date.getMinutes())}`
}

function activityAmount(item: RecentActivityItem, locale: string): string {
  const sign = item.amount > 0 ? "+" : item.amount < 0 ? "−" : ""
  return `${sign}${Math.abs(item.amount).toLocaleString(locale, { maximumFractionDigits: 2 })}`
}

/** 账号卡背面 / 详情里的「最近入账」：来源账单原样的几条记录，入账绿、消耗灰，不汇总不推算。 */
export function RecentActivityList({ items, compact = false }: { items: readonly RecentActivityItem[]; compact?: boolean }) {
  const { t, intlLocale } = useI18n()
  if (items.length === 0) return null
  return (
    <section className="flex flex-col gap-1.5" data-recent-activity>
      <div className={cn("flex items-center gap-1.5 font-semibold", compact ? "text-[9.5px] text-jn-text-3" : "gap-2 text-[12px] text-jn-text")}>
        <span>{t("最近入账")}</span>
        <span className={cn("tnum", !compact && "text-[11px] font-medium text-jn-text-3")}>{t("· {count} 条", { count: items.length })}</span>
        <span className="h-px flex-1 bg-jn-line" />
      </div>
      {items.map((item, index) => (
        <div
          key={`${item.at}-${index}`}
          title={`${translateDynamic(item.label)} · ${item.at}`}
          className={cn(
            "flex min-w-0 items-baseline justify-between gap-2",
            compact ? "rounded-[9px] bg-jn-surface px-2 py-1 text-[10.5px]" : "rounded-[12px] border border-jn-line bg-jn-well px-3 py-2 text-[12px]",
          )}
        >
          <span className="flex min-w-0 items-baseline gap-2">
            <span className="min-w-0 truncate font-medium text-jn-text-2">{translateDynamic(item.label)}</span>
            <span className="tnum shrink-0 font-mono text-[10px] text-jn-text-3">{activityTime(item.at)}</span>
          </span>
          <span className={cn("tnum shrink-0 font-mono font-bold", item.amount > 0 ? "text-jn-primary-ink" : "text-jn-text-3")}>
            {activityAmount(item, intlLocale)}
            {item.unit && <span className="ml-0.5 text-[10px] font-normal text-jn-text-3">{translateDynamic(item.unit)}</span>}
          </span>
        </div>
      ))}
    </section>
  )
}

function Meter({ percent, thick = false }: { percent: number; thick?: boolean }) {
  return (
    <div className={cn("overflow-hidden rounded-full bg-jn-track", thick ? "h-[5px]" : "h-[3px]")}>
      <div
        className={cn("motion-quota-bar h-full rounded-full", percent <= 15 ? "bg-jn-warning" : thick ? "bg-jn-primary" : "bg-jn-primary/70")}
        style={{ width: `${percent}%` }}
      />
    </div>
  )
}

const tooltip = (part: QuotaPart) =>
  [translateDynamic(part.label), part.ends, part.calculated ? t("剩余由总额度减已用额度计算") : null].filter(Boolean).join("\n")

/** 账号卡背面「细分额度」：逐包 / 逐项列出剩余与总量，数值缺失显示「—」，不推算。截止时间放在悬停提示里。 */
export function QuotaPartList({ parts }: { parts: readonly QuotaPart[] }) {
  const { t } = useI18n()
  return (
    <div className="flex flex-col gap-1.5" data-quota-parts>
      <div className="flex items-center gap-1.5 text-[9.5px] font-semibold text-jn-text-3">
        <span>{t("细分额度")}</span>
        <span className="tnum">{t("· {count} 项", { count: parts.length })}</span>
        <span className="h-px flex-1 bg-jn-line" />
      </div>
      {parts.map((part) => (
        <div key={part.key} title={tooltip(part)} className="flex min-w-0 flex-col gap-[3px] rounded-[9px] bg-jn-surface px-2 py-1.5">
          <div className="flex min-w-0 items-baseline justify-between gap-2 text-[10.5px]">
            <span className="min-w-0 truncate font-medium text-jn-text-2">{translateDynamic(part.label)}</span>
            <span className="tnum shrink-0 font-mono text-[10px] text-jn-text-3">
              <b className={cn("font-bold", part.remaining || part.unlimited ? "text-jn-text" : "text-jn-text-3")}>
                {part.unlimited ? t("不限量") : (part.remaining ?? "—")}
              </b>
              {!part.unlimited && <> / {part.total ?? "—"}</>}
              {part.unit && !part.unlimited && <span className="ml-0.5">{translateDynamic(part.unit)}</span>}
              {part.calculated && <span className="ml-0.5 font-sans">{t("（计算）")}</span>}
            </span>
          </div>
          {part.remainingPercent !== null && <Meter percent={part.remainingPercent} />}
        </div>
      ))}
    </div>
  )
}

function Figure({ label, value, unit, strong = false }: { label: string; value: string | null; unit: string; strong?: boolean }) {
  const displayUnit = unit ? translateDynamic(unit) : ""
  return (
    <span className="flex min-w-0 flex-col">
      <span className="text-[10.5px] text-jn-text-3">{label}</span>
      <span className={cn("tnum truncate font-mono text-[12px]", strong ? "font-bold text-jn-text" : "font-medium text-jn-text-2", value === null && "text-jn-text-3")}>
        {value ?? "—"}{value !== null && displayUnit ? <span className="ml-0.5 text-[10.5px] font-normal text-jn-text-3">{displayUnit}</span> : null}
      </span>
    </span>
  )
}

/** 「账号详情」弹窗里的完整额度明细：每项剩余 / 已用 / 总量、剩余占比与截止时间。 */
export function QuotaPartDetails({ parts }: { parts: readonly QuotaPart[] }) {
  const { t } = useI18n()
  return (
    <section className="flex flex-col gap-2" data-quota-part-details>
      <div className="flex items-center gap-2 text-[12px] font-semibold text-jn-text">
        <span>{t("额度明细")}</span>
        <span className="tnum text-[11px] font-medium text-jn-text-3">{t("{count} 项", { count: parts.length })}</span>
        <span className="h-px flex-1 bg-jn-line" />
      </div>
      {parts.map((part) => (
        <div key={part.key} className="flex min-w-0 flex-col gap-2 rounded-[12px] border border-jn-line bg-jn-well px-3 py-2.5">
          <div className="flex min-w-0 items-center justify-between gap-3">
            <span className="min-w-0 break-all text-[12.5px] font-semibold text-jn-text">{translateDynamic(part.label)}</span>
            <span className="tnum shrink-0 font-mono text-[11px] font-bold text-jn-primary-ink">
              {part.unlimited ? t("不限量") : part.remainingPercent !== null ? t("剩余 {percent}%", { percent: Math.round(part.remainingPercent) }) : ""}
            </span>
          </div>
          {part.remainingPercent !== null && <Meter percent={part.remainingPercent} thick />}
          <div className="grid grid-cols-3 gap-2">
            <Figure label={part.calculated ? t("剩余（计算）") : t("剩余")} value={part.unlimited ? t("不限量") : part.remaining} unit={part.unlimited ? "" : part.unit} strong />
            <Figure label={t("已用")} value={part.used} unit={part.unit} />
            <Figure label={t("总量")} value={part.total} unit={part.unlimited ? "" : part.unit} />
          </div>
          <span className={cn("text-[11px]", part.ended ? "text-jn-danger" : "text-jn-text-3")}>
            {part.ends ? (part.ended ? t("{ends}（已过，等待刷新）", { ends: part.ends }) : part.ends) : t("来源未提供截止时间")}
          </span>
        </div>
      ))}
    </section>
  )
}
