import type { AccountQuotaMetadata, BalanceStateDto, QuotaStateDto, QuotaWindowDto } from "./api"
import { intlLocale, t } from "../i18n/core.ts"

export interface AccountCardPolicy {
  plan: string | null
  expiresAt: string | null
  expiryIsSnapshot: boolean
  resetCredits: AccountQuotaMetadata["reset_credits"]
  windows: readonly QuotaWindowDto[]
  showQuota: boolean
  showBalance: boolean
  balanceAmount: number | null
  balanceCurrency: string | null
  used: number | null
}

/** 只按连接方式和实际响应决定区域；标签、平台图标与套餐名不代表查询能力。 */
export function accountCardPolicy(
  account: { kind: string; baseUrl?: string | null },
  quota: QuotaStateDto | null,
  balance: BalanceStateDto | null = null,
): AccountCardPolicy {
  const data = quota?.state === "ok" ? quota : null
  const metadata = data?.account
  const plan = data?.plan?.trim() || null
  const expiresAt = metadata?.expires_at && Number.isFinite(new Date(metadata.expires_at).getTime())
    ? metadata.expires_at : null
  const windows = data?.windows ?? []
  const showBalance = account.kind === "api" && Boolean(account.baseUrl?.trim()) && balance?.state !== "unsupported"
  const wallet = showBalance && balance?.state === "ok" ? balance : null

  return {
    plan,
    expiresAt,
    expiryIsSnapshot: expiresAt !== null && metadata?.subscription_source === "local_snapshot",
    resetCredits: metadata?.reset_credits ?? null,
    windows,
    showQuota: data ? windows.length > 0 || plan !== null || expiresAt !== null
      : quota ? quota.state !== "unsupported" : account.kind === "auth",
    showBalance,
    balanceAmount: wallet && Number.isFinite(wallet.balance) ? wallet.balance : null,
    balanceCurrency: wallet?.currency ?? null,
    used: wallet?.used != null && Number.isFinite(wallet.used) ? wallet.used : null,
  }
}

type AmountRange = NonNullable<AccountQuotaMetadata["amount_ranges"]>[number]

/** 卡片背面的一条细分额度。数值只取来源明确给出的绝对数，缺失即为 null（界面显示「—」）。 */
export interface QuotaPart {
  key: string
  label: string
  /** 数值不含单位，单位单独放在 unit，界面只写一次 */
  remaining: string | null
  total: string | null
  /** 来源明确给出的已用量 */
  used: string | null
  unit: string
  /** 截止说明，如「本周期至 11/30 23:59」「有效期至 2026-12-31 23:59」；来源没给为 null */
  ends: string | null
  /** 已过截止时间（数据刚好过期、尚未刷新） */
  ended: boolean
  /** 剩余占总量的百分比；总量、剩余任一缺失或越界时为 null，不画进度条 */
  remainingPercent: number | null
  /** 剩余由「总量 − 已用」算出，界面须标注 */
  calculated: boolean
  unlimited: boolean
}

const finite = (value: number | null | undefined): value is number => typeof value === "number" && Number.isFinite(value) && value >= 0

function amount(value: number | null | undefined): string | null {
  return finite(value) ? value.toLocaleString(intlLocale(), { maximumFractionDigits: 2 }) : null
}

const two = (n: number) => String(n).padStart(2, "0")

function rangeEnds(range: AmountRange, now: Date): { ends: string | null; ended: boolean } {
  const at = range.ends_at ? new Date(range.ends_at) : null
  if (!at || !Number.isFinite(at.getTime()) || !range.ends_kind) return { ends: null, ended: false }
  const date = at.getFullYear() === now.getFullYear()
    ? `${two(at.getMonth() + 1)}/${two(at.getDate())}`
    : `${at.getFullYear()}-${two(at.getMonth() + 1)}-${two(at.getDate())}`
  const when = `${date} ${two(at.getHours())}:${two(at.getMinutes())}`
  return {
    ends: range.ends_kind === "cycle" ? t("本周期至 {when}", { when }) : t("有效期至 {when}", { when }),
    ended: at.getTime() <= now.getTime(),
  }
}

function quotaPart(range: AmountRange, now: Date): QuotaPart {
  const calculated = !range.unlimited && range.remaining == null && finite(range.total) && finite(range.used)
    && finite(range.calculated_remaining) && range.used <= range.total
    && Math.abs(range.calculated_remaining - (range.total - range.used)) <= 1e-9 * Math.max(1, range.total)
  const left = finite(range.remaining) ? range.remaining : calculated ? range.calculated_remaining ?? null : null
  const percent = !range.unlimited && finite(range.total) && range.total > 0 && finite(left) && left <= range.total
    ? (left / range.total) * 100 : null
  return {
    key: range.key,
    label: range.name,
    remaining: amount(left),
    total: range.unlimited ? t("不限量") : amount(range.total),
    used: amount(range.used ?? null),
    unit: range.unit.trim(),
    ...rangeEnds(range, now),
    remainingPercent: percent,
    calculated: calculated && !finite(range.remaining),
    unlimited: Boolean(range.unlimited),
  }
}

/**
 * 背面额度分两层：窗口是来源给的汇总（总额度），排第一行；
 * 来源另给的逐包 / 逐项范围中，与窗口不重复的那些是细分。
 * 不把细分相加冒充总额度，也不从百分比反推绝对数。
 */
export function quotaBreakdown(
  windows: readonly QuotaWindowDto[],
  ranges: AccountQuotaMetadata["amount_ranges"],
  now = new Date(),
): { totals: readonly QuotaWindowDto[]; parts: QuotaPart[] } {
  const covered = new Set(windows.map((window) => window.key))
  return {
    totals: windows,
    parts: (ranges ?? []).filter((range) => !covered.has(range.key)).map((range) => quotaPart(range, now)),
  }
}
