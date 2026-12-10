import type { CheckinAccountDto, CheckinOutcome, CheckinStatistics, CheckinUpdate } from "./checkinApi.ts"
import { i18nKey, intlLocale, t, translateDynamic } from "../i18n/core.ts"

export interface CheckinAccount extends CheckinAccountDto { account_key: string | null; outcome: CheckinOutcome; checked_at: number | null; statistics: CheckinStatistics | null }
export const CHECKIN_EDITIONS = [
  { id: "workbuddy-cn", platform: "workbuddy", edition: "cn", name: "WorkBuddy", region: i18nKey("国内版"), manual: true, description: i18nKey("奖励以当前活动返回为准") },
  { id: "qoder-cn", platform: "qoder", edition: "cn", name: "Qoder", region: i18nKey("国内版"), manual: true, description: i18nKey("北京时间 10:00 开启下一轮") },
  { id: "trae-cn", platform: "trae", edition: "cn", name: "Trae", region: i18nKey("国内版"), manual: true, description: i18nKey("个人账号 · 北京时间每日更新") },
  // ZCode 不是每日签到，是「礼包领取」：客户端按活动发放的额度包（如 300,000,000 tokens），
  // 有一批就领一批，领完等下一批。文案如实写「礼包」，不冒充每日签到。
  { id: "zcode-main", platform: "zcode", edition: "main", name: "ZCode", region: i18nKey("本机登录"), manual: true, description: i18nKey("礼包领取 · 有可领额度时领取") },
  { id: "workbuddy-ai", platform: "workbuddy", edition: "ai", name: "WorkBuddy AI", region: i18nKey("国际版"), manual: false, description: i18nKey("完成有效任务后自动结算，无需手动领取") },
  { id: "qoder-global", platform: "qoder", edition: "global", name: "Qoder", region: i18nKey("国际版"), manual: true, description: i18nKey("北京时间 10:00 开启下一轮") },
  { id: "trae-global", platform: "trae", edition: "global", name: "Trae", region: i18nKey("国际版"), manual: false, description: i18nKey("官方当前仅向国内版开放每日积分签到") },
  { id: "minimax-cn", platform: "minimax", edition: "cn", name: "MiniMax Code", region: i18nKey("国内版"), manual: true, description: i18nKey("每日签到领取 MiniMax 积分，第 4 / 7 天奖励更高") },
  { id: "minimax-global", platform: "minimax", edition: "global", name: "MiniMax Code", region: i18nKey("国际版"), manual: true, description: i18nKey("每日签到领取 MiniMax 积分，第 4 / 7 天奖励更高") },
  { id: "codearts-cn", platform: "codearts", edition: "cn", name: i18nKey("华为云码道"), region: i18nKey("国内版"), manual: true, description: i18nKey("限时福利 · 每日领取华为云码道积分（北京时间每日更新）") },
  { id: "codearts-global", platform: "codearts", edition: "global", name: i18nKey("华为云码道"), region: i18nKey("国际版"), manual: false, description: i18nKey("华为云码道国际站暂未开放每日积分领取") },
  { id: "croli-main", platform: "croli", edition: "main", name: "Croli", region: i18nKey("账号登录"), manual: true, description: i18nKey("每日签到领取 Croli 积分，连续签到有额外奖励") },
] as const
export type CheckinEdition = (typeof CHECKIN_EDITIONS)[number]

export function checkinAccountLabel(account: Pick<CheckinAccountDto, "account" | "name">, hidden = false): string {
  return hidden ? t("账号已隐藏") : account.account?.trim() || t("未获取账号")
}

export const STATE_LABELS = {
  unknown: i18nKey("待核实"),
  ready: i18nKey("可签到"),
  claimed: i18nKey("本轮已签到"),
  inactive: i18nKey("活动未开放"),
  unsupported: i18nKey("暂不支持"),
  unauthorized: i18nKey("登录已过期"),
  forbidden: i18nKey("无法领取"),
  rate_limited: i18nKey("请求受限"),
  failed: i18nKey("查询失败"),
} as const
export const ERROR_STATES: readonly string[] = ["unauthorized", "forbidden", "rate_limited", "failed", "unknown"]

export function initialCheckinAccount(dto: CheckinAccountDto): CheckinAccount {
  const entry = CHECKIN_EDITIONS.find(e => e.platform === dto.platform && e.edition === dto.edition)
  // 单位跟平台走：Qoder 是 Credits，ZCode 是 tokens（礼包额度），其余是积分
  const unit = dto.platform === "qoder" ? "Credits" : dto.platform === "zcode" ? "tokens" : i18nKey("积分")
  const outcome: CheckinOutcome = { state: entry && !entry.manual ? "unsupported" : "unknown", message: entry && !entry.manual ? t(entry.description) : t("尚未查询，请刷新状态"), reward: null, unit, period_key: null, reset_at: null }
  return { ...dto, account_key: null, checked_at: null, outcome, statistics: null }
}

export function uniqueCheckinAccounts(accounts: readonly CheckinAccount[]): CheckinAccount[] {
  const seen = new Set<string>()
  return accounts.filter(a => {
    const key = `${a.platform}:${a.edition}:${a.account_key ?? a.id}`
    if (seen.has(key)) return false
    seen.add(key)
    return true
  })
}

export function checkinTargets(accounts: readonly CheckinAccount[], now = Date.now()): CheckinAccount[] {
  return uniqueCheckinAccounts(accounts.filter(a => a.connection_status !== "paused" && a.account_key !== null && currentOutcome(a, now).state === "ready" && CHECKIN_EDITIONS.some(e => e.manual && e.platform === a.platform && e.edition === a.edition)))
}
export function checkinSummary(accounts: readonly CheckinAccount[]) {
  const rows = uniqueCheckinAccounts(accounts.filter(a => a.connection_status !== "paused"))
  return { ready: checkinTargets(rows).length, claimed: rows.filter(a => currentOutcome(a).state === "claimed").length, errors: rows.filter(a => a.checked_at !== null && ERROR_STATES.includes(currentOutcome(a).state)).length }
}
export function rewardLabel(outcome: Pick<CheckinOutcome, "reward" | "unit">): string {
  return outcome.reward !== null && Number.isFinite(outcome.reward) && outcome.reward >= 0
    ? `${outcome.reward.toLocaleString(intlLocale(), { maximumFractionDigits: 4 })} ${translateDynamic(outcome.unit)}`
    : "—"
}
export function currentOutcome(account: CheckinAccount, now = Date.now()): CheckinOutcome {
  const outcome = account.outcome
  // 以官方响应时的剩余秒数计算相对有效期，不用本机绝对时间判断服务端日期。
  const elapsed = account.checked_at === null ? 0 : Math.max(0, now - account.checked_at)
  const expired = outcome.reset_at !== null && outcome.server_time != null && Number.isFinite(outcome.reset_at) && Number.isFinite(outcome.server_time)
    && elapsed >= Math.max(0, outcome.reset_at - outcome.server_time) * 1000
  return expired && (outcome.state === "claimed" || outcome.state === "ready")
    ? { ...outcome, state: "unknown", reward: null, message: t("新一轮已开始，请刷新状态") } : outcome
}
export function applyCheckinUpdate(accounts: readonly CheckinAccount[], update: CheckinUpdate): CheckinAccount[] {
  if (!accounts.some(a => a.id === update.id)) return [...accounts]
  return accounts.map(a => a.id === update.id || (update.account_key !== null && a.account_key === update.account_key)
    ? { ...a, account: update.account ?? null, outcome: update.outcome, account_key: update.account_key, checked_at: update.checked_at, statistics: update.statistics ?? null } : a)
}
