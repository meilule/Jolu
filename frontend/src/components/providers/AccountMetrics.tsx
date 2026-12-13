import { QuotaPartDetails, RecentActivityList } from "@/components/providers/QuotaPartList"
import { ZcodeBucketQuota } from "@/components/providers/ZcodeBucketQuota"
import { JoluButton } from "@/components/ui/JoluButton"
import { Tip } from "@/components/ui/Tip"
import { type BalanceResult, type QuotaResult } from "@/hooks/useQuota"
import { t, translateDynamic, useI18n } from "@/i18n"
import { UI_ICONS } from "@/icons"
import { accountCardPolicy, quotaBreakdown } from "@/lib/accountCardPolicy"
import {
  formatMoney,
  formatResetAt,
  quotaTitle,
  quotaValue,
  redactAccountMessage,
  resetCreditsText,
  subscriptionDisplay
} from "@/lib/accountDisplay"
import { isTauri, type QuotaWindowDto } from "@/lib/api"
import { isPlanWindowKey } from "@/lib/providers/registry"
import { remainingPercent } from "@/lib/quota"
import { cn } from "@/lib/utils"
import type { Connection } from "@/types"
import { useContext, useState } from "react"

import { PrivacyContext } from "./AccountPrivacy"

const { warning: AlertTriangle, loading: LoaderCircle, refresh: RefreshCw, subscription: Ticket } = UI_ICONS
export function MiniRefreshButton({ label, result }: { label: string; result: QuotaResult | BalanceResult }) {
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

export function Stat({ label, value, tone }: { label: string; value: string; tone?: "danger" | "muted" }) {
  return (
    <div className="flex min-w-0 items-center justify-between gap-2">
      <span className="text-[11px] text-jn-text-3">{label}</span>
      <span title={value} className={cn("truncate text-xs font-medium", tone === "danger" ? "text-jn-danger" : tone === "muted" ? "text-jn-text-3" : "text-jn-text")}>{value}</span>
    </div>
  )
}

export function SubscriptionExpiry({ account, quota, compact = false }: { account: Connection; quota: QuotaResult; compact?: boolean }) {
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

export function formatStaleDataText(at: Date | null, now = new Date()): string {
  if (!at) return t("刷新失败 · 暂无数据")
  const minutes = Math.floor((now.getTime() - at.getTime()) / 60_000)
  if (minutes < 1) return t("刷新失败 · 刚刚数据")
  if (minutes < 60) return t("刷新失败 · {minutes} 分钟前数据", { minutes })
  const pad = (n: number) => String(n).padStart(2, "0")
  const time = `${pad(at.getHours())}:${pad(at.getMinutes())}`
  return t("刷新失败 · {time} 数据", { time })
}

export function SubscriptionMetrics({ account, quota, compact = false, limit = 2 }: { account: Connection; quota: QuotaResult; compact?: boolean; limit?: number }) {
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

export function ResetCreditsMetrics({ quota, compact = false, disabled = false }: { quota: QuotaResult; compact?: boolean; disabled?: boolean }) {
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
export function amountDetail(text: string): string {
  const trimmed = text.trim()
  return /^[\d.,]+\s*\/\s*[\d.,]+/.test(trimmed) ? t("已用 / 总量 {text}", { text: trimmed }) : translateDynamic(trimmed)
}

export function QuotaBar({ window, compact = false, showReset = true }: { window: QuotaWindowDto; compact?: boolean; showReset?: boolean }) {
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

export function ApiMetrics({ account, balance, compact = false }: { account: Connection; balance: BalanceResult; compact?: boolean }) {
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

