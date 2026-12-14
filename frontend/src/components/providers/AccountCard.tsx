import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { QuotaPartList, RecentActivityList } from "@/components/providers/QuotaPartList"
import { ZcodeBucketQuota } from "@/components/providers/ZcodeBucketQuota"
import { JoluButton } from "@/components/ui/JoluButton"
import { Tip } from "@/components/ui/Tip"
import { useBalance, useQuota } from "@/hooks/useQuota"
import { translateDynamic, useI18n } from "@/i18n"
import { Icon, UI_ICONS } from "@/icons"
import { accountCardPolicy, quotaBreakdown } from "@/lib/accountCardPolicy"
import { accountQueries, formatMoney, formatResetAt, formatSyncedAt, quotaTitle, quotaValue, redactAccountMessage, subscriptionDisplay } from "@/lib/accountDisplay"
import { isTauri } from "@/lib/api"
import { connectionLogoId, connectionProviderEntry, protocolLabel, quotaExtrasKindForUrl } from "@/lib/providerCatalog"
import { isPlanWindowKey } from "@/lib/providers/registry"
import { remainingPercent } from "@/lib/quota"
import { cn } from "@/lib/utils"
import { CardFlip } from "@/motion"
import type { Connection } from "@/types"
import { StatusPill, Button as UiButton, Checkbox as UiCheckbox, type StatusTone } from "@/ui"
import { useContext, useMemo, useState } from "react"
import {
  AccountCardDirectBadge,
  AccountCardDirectButton,
  normalizeDirectBindings,
  type DirectBindingBadgeItem,
} from "./AccountCardDirectBadge"
import { RoutingCardRow, ZcodeChannelRow, type RoutingIndex } from "./RoutingBlock"
import { ConfirmShell } from "./AccountDialogs"
import { ApiMetrics, MiniRefreshButton, QuotaBar, ResetCreditsMetrics, Stat, SubscriptionExpiry, SubscriptionMetrics } from "./AccountMetrics"
import { CLI_PLATFORMS, PrivacyContext, PrivacyMosaic, SensitiveValue, badgeToneFor, billingSummaryText, displayName } from "./AccountPrivacy"

const { globe: Globe, key: KeyRound, edit: Pencil, delete: Trash2 } = UI_ICONS
export function AccountFlipCard({
  account,
  current,
  located,
  flipped,
  onFlip,
  selecting = false,
  selected = false,
  disabled = false,
  selectionLabel,
  onToggle,
  onRemove,
  onPromote,
  onEdit,
  onReauth,
  onOpenPool,
  onResume,
  onDirectConnect,
  directAgents,
  directBindings,
  routing,
  onRoutingChanged,
}: {
  account: Connection
  routing: RoutingIndex
  onRoutingChanged: () => void
  current: boolean
  located?: boolean
  flipped: boolean
  onFlip: (next: boolean) => void
  selecting?: boolean
  selected?: boolean
  disabled?: boolean
  selectionLabel?: string
  onToggle?: () => void
  onRemove: () => void
  onPromote: () => void
  onEdit: () => void
  onReauth: () => void
  onOpenPool?: (poolSlug: string | null) => void
  onResume: () => void
  onDirectConnect?: () => void
  directAgents?: readonly string[]
  directBindings?: readonly DirectBindingBadgeItem[]
}) {
  const { t } = useI18n()
  const hidden = useContext(PrivacyContext)
  const [detailsOpen, setDetailsOpen] = useState(false)
  const entry = connectionProviderEntry(account)
  const paused = account.status === "paused"
  const canPromote = !current && CLI_PLATFORMS.includes(account.platformId) && !account.id.startsWith("browser:")
  const queries = accountQueries(account)
  const quota = useQuota(queries.quota)
  const balance = useBalance(queries.balance)
  const policy = accountCardPolicy(account, quota.state, balance.state)
  const isApi = account.kind === "api"
  const email = account.accountEmail ?? (quota.state?.state === "ok" ? quota.state.account?.email : null)
  const hostText = useMemo(() => {
    if (!account.baseUrl) return null
    try { return new URL(account.baseUrl).host } catch { return account.baseUrl }
  }, [account.baseUrl])

  const unauthorized =
    account.status === "expired" ||
    account.status === "invalid" ||
    quota.state?.state === "unauthorized" ||
    balance.state?.state === "unauthorized"

  const refresh = !queries.quota && !queries.balance ? null : {
    ...(policy.showQuota ? quota : balance),
    loading: quota.loading || balance.loading,
    stale: quota.stale || balance.stale,
    refresh: async () => { await Promise.all([queries.quota && quota.refresh(), queries.balance && balance.refresh()]) },
  }

  const extrasKind = isApi ? quotaExtrasKindForUrl(account.baseUrl) : null
  const needsExtrasSetup = Boolean(extrasKind && !account.hasQuotaExtras)
  const showBalanceSection =
    isApi &&
    !policy.showQuota &&
    (policy.showBalance || (balance.loading && !quota.loading && quota.state?.state === "unsupported"))

  const emptyReason =
    isApi && balance.state && balance.state.state !== "ok" && balance.state.state !== "unsupported"
      ? balance.state.reason
      : quota.state && quota.state.state !== "ok"
        ? quota.state.reason
        : balance.state && balance.state.state !== "ok"
          ? balance.state.reason
          : t("供应商未返回可展示的额度或余额")

  const name = displayName(account, hidden)
  const logoId = connectionLogoId(account)
  const poolKey = account.poolSlug ?? account.slug ?? ""
  const poolPeers = poolKey ? (routing.poolsBySlug.get(poolKey)?.channels.length ?? 1) : 1

  const statusTone: StatusTone = paused
    ? "neutral"
    : unauthorized
      ? "danger"
      : current
        ? "success"
        : "info"
  const statusText = paused
    ? t("已暂停")
    : unauthorized
      ? t("认证失效")
      : current
        ? t("当前使用")
        : isApi
          ? t("已连接")
          : t("正常", undefined, "accountStatus")

  const subscription = subscriptionDisplay(quota.state?.state === "ok" ? quota.state.account : null)
  const hasBuckets = account.platformId === "zcode" && policy.windows.some((w) => !isPlanWindowKey(w.key))
  const breakdown = quotaBreakdown(policy.windows, quota.state?.state === "ok" ? quota.state.account?.amount_ranges : null)
  const recentActivity = quota.state?.state === "ok" ? quota.state.account?.recent_activity ?? [] : []
  const firstWin = policy.windows[0] ?? null
  const secondWin = policy.windows[1] ?? null
  const firstRemaining = firstWin && typeof firstWin.used_percent === "number" && Number.isFinite(firstWin.used_percent)
    ? remainingPercent(firstWin.used_percent)
    : null

  const badgeTone = badgeToneFor(logoId, account.platformId, unauthorized)
  const resolvedDirectBindings = useMemo(
    () => normalizeDirectBindings(directBindings, directAgents),
    [directBindings, directAgents],
  )

  const frontFace = (
    <div
      data-badge-tone={badgeTone}
      data-badge-current={current && !unauthorized ? "true" : undefined}
      onClick={() => {
        if (selecting) onToggle?.()
        else onFlip(true)
      }}
      className={cn(
        "jn-badge-front group relative flex h-[340px] w-full cursor-pointer select-none flex-col justify-between overflow-hidden rounded-[22px] border-[1.5px] px-[15px] pt-4 pb-[14px]",
        located && "ring-2 ring-jn-primary ring-inset",
      )}
    >
      <span aria-hidden className="pointer-events-none absolute inset-[1px] rounded-[21px] border border-white/65 dark:border-white/10" />
      <span aria-hidden className="pointer-events-none absolute top-[7px] left-1/2 h-[4.5px] w-9 -translate-x-1/2 rounded-full bg-jn-text/10" />
      <span aria-hidden className="jn-badge-orb pointer-events-none absolute -top-[58px] -right-[42px] h-[180px] w-[190px] rounded-full" />
      <span aria-hidden className="jn-badge-glare-main pointer-events-none absolute -top-[44px] left-[18px] h-[430px] w-[82px] rotate-[24deg]" />
      <span aria-hidden className="jn-badge-glare-sub pointer-events-none absolute -top-[44px] left-[118px] h-[430px] w-[20px] rotate-[24deg]" />
      <span aria-hidden className="pointer-events-none absolute top-[92px] -right-[14px] -rotate-[12deg] opacity-[0.20] blur-[12px] transition-transform duration-300 group-hover:scale-105"><PlatformLogo platform={logoId} size={146} /></span>
      <span aria-hidden className="pointer-events-none absolute top-[98px] -right-[8px] -rotate-[12deg] opacity-[0.14] blur-[0.8px] transition-transform duration-300 group-hover:scale-105"><PlatformLogo platform={logoId} size={132} /></span>

      {/* 正面顶栏：状态胶囊 + 翻面按钮 */}
      <div className="relative z-10 flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          {selecting && (
            <span onClick={(e) => e.stopPropagation()}>
              <UiCheckbox aria-label={selectionLabel ?? t("选择账号")} checked={selected} disabled={disabled} onChange={() => onToggle?.()} />
            </span>
          )}
          <StatusPill tone={statusTone}>{statusText}</StatusPill>
        </div>
        {!selecting && (
          <div className="flex items-center gap-1.5">
            {onDirectConnect && !disabled && (
              <AccountCardDirectButton bindings={resolvedDirectBindings} variant="front" onClick={onDirectConnect} />
            )}
            <button type="button" aria-label={t("翻转 {name} 查看背面详情", { name: account.baseName })} onClick={(e) => { e.stopPropagation(); onFlip(true) }} className="jn-interactive inline-flex h-6 items-center gap-1 rounded-full border border-white/80 bg-white/85 px-2.5 text-[10.5px] font-semibold text-jn-text-2 shadow-[0_1px_4px_rgba(11,31,21,0.06)] backdrop-blur-xs hover:bg-white hover:text-jn-text dark:border-white/10 dark:bg-jn-surface/85 dark:hover:bg-jn-surface">
              <Icon name="refresh" size="xs" />{t("翻面")}
            </button>
          </div>
        )}
      </div>

      {/* 正面中区：浮雕白底品牌图标 + 套餐标 + 账号名 + 轻池标 */}
      <div className="relative z-10 flex flex-col gap-2 pt-2">
        <div className="flex items-center justify-between gap-2">
          <span className="grid size-11 shrink-0 place-items-center rounded-[14px] border border-white/90 bg-white/92 shadow-[0_4px_12px_rgba(11,31,21,0.08)] dark:border-white/12 dark:bg-jn-surface/92">
            <PlatformLogo platform={logoId} size={24} />
          </span>
          <span className="inline-flex max-w-[132px] items-center truncate rounded-full border border-white/80 bg-white/85 px-2.5 py-0.5 text-[10.5px] font-semibold text-jn-text-2 shadow-[0_1px_3px_rgba(11,31,21,0.05)] backdrop-blur-xs dark:border-white/10 dark:bg-jn-surface/85">
            <span className="truncate">{policy.plan ? translateDynamic(policy.plan) : (isApi ? (account.protocol ? protocolLabel(account.protocol) : "API Key") : t("官方订阅", undefined, "accounts"))}</span>
          </span>
        </div>
        <div className="flex flex-col gap-0.5 pt-1">
          <span className="truncate text-[18.5px] leading-snug font-bold tracking-[-0.015em] text-jn-text" title={hidden ? undefined : account.baseName}>
            {name !== account.baseName ? <PrivacyMosaic label={t("账号名称")} length={account.baseName.length} /> : name}
          </span>
          <span className="truncate text-[11.5px] text-jn-text-2">
            {entry.name}
            {(email || hostText || account.masked) && " · "}
            {hidden && (email || hostText || account.masked)
              ? t("已隐藏")
              : (email ?? hostText ?? account.masked)}
          </span>
        </div>
        {(account.serve_enabled || resolvedDirectBindings.length > 0) && (
          <div className="flex flex-wrap items-center gap-1.5">
            {account.serve_enabled && (
              <span className="inline-flex max-w-full items-center gap-1 rounded-full border border-jn-primary-soft/90 bg-white/80 px-2.5 py-0.5 text-[10.5px] font-semibold text-jn-primary-ink backdrop-blur-xs dark:bg-jn-primary-wash/90">
                <Icon name="layers" size="xs" className="shrink-0 text-jn-primary" />
                <span className="truncate">{poolPeers > 1 ? (isApi ? t("已入模型池 · {count} Key 轮替", { count: poolPeers }) : t("已入模型池 · {count} 号轮替", { count: poolPeers })) : t("已加入模型池")}</span>
              </span>
            )}
            <AccountCardDirectBadge bindings={resolvedDirectBindings} />
          </div>
        )}
      </div>

      {/* 正面底部磨砂光泽底舱 */}
      <div className="jn-badge-tray relative z-10 flex flex-col gap-1.5 rounded-[15px] p-3 backdrop-blur-sm">
        {paused ? (
          <div className="flex items-center justify-between text-[11.5px] text-jn-text-3">
            <span>{t("已暂停额度查询")}</span>
            <span className="font-semibold text-jn-primary-ink">{t("翻面恢复 →")}</span>
          </div>
        ) : unauthorized ? (
          <div className="flex flex-col gap-1">
            <div className="flex items-center justify-between text-[11.5px]">
              <span className="text-jn-text-2">{t("连接状态")}</span>
              <span className="font-bold text-jn-danger">{t("认证已失效")}</span>
            </div>
            <div className="h-[5px] overflow-hidden rounded-full bg-jn-track">
              <div className="h-full w-3 rounded-full bg-jn-danger" />
            </div>
            <span className="text-[10.5px] text-jn-text-3">{t("点击卡片翻面可一键重新授权")}</span>
          </div>
        ) : policy.showBalance && policy.balanceAmount !== null ? (
          <div className="flex flex-col gap-1">
            <div className="flex items-center justify-between text-[11px]">
              <span className="text-jn-text-3">{t("可用 API 余额")}</span>
              <span className="tnum font-mono text-[13px] font-bold text-jn-text">
                {formatMoney(policy.balanceAmount, policy.balanceCurrency ?? "")}
              </span>
            </div>
            <div className="h-[5px] overflow-hidden rounded-full bg-jn-track">
              <div className="h-full w-3/4 rounded-full bg-jn-info" />
            </div>
            <div className="flex items-center justify-between text-[10.5px] text-jn-text-3">
              <span>{billingSummaryText(account)}</span>
              <span>{account.lastSyncText ? translateDynamic(account.lastSyncText) : account.lastSyncText}</span>
            </div>
          </div>
        ) : firstWin ? (
          <div className="flex flex-col gap-1">
            <div className="flex items-center justify-between text-[11px]">
              <span className="truncate text-jn-text-3">{quotaTitle(firstWin.key, firstWin.window_name)}</span>
              <span className={cn("tnum font-mono text-[12.5px] font-bold", firstRemaining !== null && firstRemaining <= 15 ? "text-jn-warning" : "text-jn-primary-ink")}>
                {quotaValue(firstWin)}
              </span>
            </div>
            {firstRemaining !== null && (
              <div className="h-[5px] overflow-hidden rounded-full bg-jn-track">
                <div
                  className={cn("h-full rounded-full", firstRemaining <= 15 ? "bg-jn-warning" : "bg-jn-primary")}
                  style={{ width: `${firstRemaining}%` }}
                />
              </div>
            )}
            <div className="flex items-center justify-between gap-2 text-[10.5px] text-jn-text-3">
              <span className="truncate">
                {secondWin ? `${quotaTitle(secondWin.key, secondWin.window_name)} ${quotaValue(secondWin)}` : (formatResetAt(firstWin.resets_at) ?? "")}
              </span>
              {policy.expiresAt && <span className="shrink-0">{t("续期 {expires}", { expires: subscription.expires })}</span>}
            </div>
          </div>
        ) : needsExtrasSetup && !quota.loading && !balance.loading ? (
          <div className="flex items-center justify-between gap-2 text-[11px]">
            <span className="truncate text-jn-text-2">{t("可绑只读密钥/会话查套餐额度")}</span>
            <span className="shrink-0 font-semibold text-jn-primary-ink">{t("翻面配置 →")}</span>
          </div>
        ) : (
          <p className="line-clamp-2 text-[11px] leading-relaxed text-jn-text-3">
            {quota.loading || balance.loading ? t("正在同步最新额度…") : (hidden ? redactAccountMessage(emptyReason) : translateDynamic(emptyReason))}
          </p>
        )}
      </div>
    </div>
  )

  const backFace = (
    <div
      className={cn(
        "jn-badge-back flex h-[340px] w-full flex-col justify-between gap-[7px] overflow-hidden rounded-[22px] border-[1.5px] bg-jn-surface p-[13px]",
        unauthorized
          ? "border-jn-danger"
          : current
            ? "border-jn-primary"
            : isApi
              ? "border-jn-info/70"
              : "border-jn-line",
        located && "ring-2 ring-jn-primary ring-inset",
      )}
      data-account-back
    >
      {/* 1 · 背面头 */}
      <div className="flex h-7 shrink-0 items-center gap-2">
        <span className="grid size-6 shrink-0 place-items-center rounded-[8px] bg-jn-well">
          <PlatformLogo platform={logoId} size={15} />
        </span>
        <div className="flex min-w-0 flex-1 flex-col">
          <span className="truncate text-[12.5px] leading-tight font-bold text-jn-text">
            {name !== account.baseName ? <PrivacyMosaic label={t("账号名称")} length={account.baseName.length} /> : name}
          </span>
          <span className="truncate font-mono text-[9.5px] leading-tight text-jn-text-3">
            {hidden ? t("敏感信息已隐藏") : (email ?? hostText ?? entry.name)}
          </span>
        </div>
        <button
          type="button"
          onClick={() => onFlip(false)}
          className={cn(
            "jn-interactive inline-flex h-[22px] shrink-0 items-center gap-1 rounded-full px-2 text-[9.5px] font-bold",
            isApi ? "bg-jn-info-soft text-jn-info" : "bg-jn-primary-wash text-jn-primary-ink",
          )}
        >
          <Icon name="retry" size="xs" />
          {t("封面")}
        </button>
      </div>

      {/* 2 · 中部档案盒（覆盖订阅、ZCode双桶、API余额+倍率、异常重登与暂停恢复） */}
      <div className="flex min-h-0 flex-1 flex-col justify-between gap-1.5 overflow-hidden rounded-[13px] bg-jn-well p-2.5" data-account-summary>
        {paused ? (
          <div className="flex flex-1 flex-col items-start justify-center gap-2 px-1">
            <span className="text-[11.5px] leading-relaxed text-jn-text-2">{t("已暂停查询，本机凭据与历史用量完整保留。")}</span>
            <UiButton size="sm" kind="soft" disabled={!isTauri || selecting || disabled} onClick={onResume}>
              {t("恢复额度查询")}
            </UiButton>
          </div>
        ) : unauthorized ? (
          <div className="flex flex-1 flex-col items-start justify-center gap-2 rounded-[10px] bg-jn-danger-soft/60 p-2.5">
            <span className="text-[11.5px] font-semibold text-jn-danger">{t("认证已失效或已过期")}</span>
            <span className="line-clamp-2 text-[10.5px] leading-relaxed text-jn-text-2">
              {isApi ? t("请点击下方铅笔更换有效的 API Key。") : t("重新完成官方授权即可恢复额度同步与模型池调度。")}
            </span>
            {isApi ? (
              <UiButton size="sm" kind="danger" disabled={disabled} onClick={onEdit}>{t("更换 API Key")}</UiButton>
            ) : (
              <UiButton size="sm" kind="danger" disabled={disabled} onClick={onReauth}>{t("重新授权登录")}</UiButton>
            )}
          </div>
        ) : hasBuckets ? (
          <div className="flex min-h-0 flex-1 flex-col justify-between gap-1.5 overflow-y-auto">
            <ZcodeBucketQuota windows={policy.windows} plan={policy.plan} />
            <ZcodeChannelRow account={account} compact onChanged={onRoutingChanged} />
          </div>
        ) : showBalanceSection ? (
          <div className="flex flex-1 flex-col justify-between gap-1.5">
            <div className="flex flex-col gap-0.5">
              <div className="flex items-center justify-between text-[10px]">
                <span className="text-jn-text-3">{t("账户可用余额")}</span>
                {balance.stale && <span className="text-jn-danger">{t("上次数据")}</span>}
              </div>
              {policy.balanceAmount !== null ? (
                <span className="tnum font-mono text-[19px] leading-tight font-bold text-jn-text">
                  {formatMoney(policy.balanceAmount, policy.balanceCurrency ?? "")}
                </span>
              ) : (
                <span className="line-clamp-2 text-[11px] text-jn-text-3">
                  {balance.loading ? t("正在获取余额…") : (hidden ? redactAccountMessage(emptyReason) : translateDynamic(emptyReason))}
                </span>
              )}
            </div>
            <div className="flex flex-col gap-1 rounded-[9px] border border-jn-line bg-jn-surface px-2.5 py-1.5 text-[9.5px]">
              <div className="flex items-center justify-between gap-2">
                <span className="text-jn-text-3">{t("累计已消费")}</span>
                <span className="tnum font-mono font-semibold text-jn-text">
                  {policy.used !== null ? formatMoney(policy.used, policy.balanceCurrency ?? "") : "—"}
                </span>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="text-jn-text-3">{t("计费口径与倍率")}</span>
                <span className="font-mono font-semibold text-jn-text">{billingSummaryText(account)}</span>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="text-jn-text-3">{t("密钥掩码")}</span>
                <span className="truncate font-mono font-semibold text-jn-text">
                  {hidden ? "••••" : (account.masked || "—")}
                </span>
              </div>
            </div>
          </div>
        ) : (
          <div className="flex min-h-0 flex-1 flex-col justify-between gap-1.5">
            {breakdown.totals.length > 0 || breakdown.parts.length > 0 ? (
              // 总额度（来源汇总窗口）排第一行，下面是逐包 / 逐项细分；内容多时在档案盒内滚动
              <div className="jn-scroll -mr-1.5 flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto overscroll-contain pr-1" data-quota-scroll>
                {breakdown.totals.length > 0 && breakdown.parts.length > 0 && (
                  <span className="-mb-1 text-[9.5px] font-semibold text-jn-text-3">{t("总额度")}</span>
                )}
                {breakdown.totals.map((w) => (
                  <QuotaBar key={w.key} window={w} compact showReset />
                ))}
                {breakdown.parts.length > 0 && <QuotaPartList parts={breakdown.parts} />}
                {recentActivity.length > 0 && <RecentActivityList items={recentActivity} compact />}
              </div>
            ) : (
              <div className="flex flex-1 flex-col items-start justify-center gap-2">
                <p className="line-clamp-3 text-[11px] leading-relaxed text-jn-text-3">
                  {quota.loading ? t("正在读取额度…") : (hidden ? redactAccountMessage(emptyReason) : translateDynamic(emptyReason))}
                </p>
                {needsExtrasSetup && !quota.loading && (
                  <UiButton size="sm" kind="soft" disabled={disabled} onClick={onEdit}>
                    {t("配置套餐额度凭据")}
                  </UiButton>
                )}
              </div>
            )}
            <div className="flex items-center justify-between gap-2 border-t border-jn-line pt-1.5 text-[9.5px]">
              <span className="truncate font-medium text-jn-text-2">
                {policy.expiresAt
                  ? t("续期 {expires}", { expires: subscription.expires })
                  : policy.showQuota
                    ? (isApi ? t("套餐额度已同步") : t("订阅状态正常"))
                    : needsExtrasSetup
                      ? t("支持绑定套餐额度凭据")
                      : isApi
                        ? t("推理连接可用")
                        : t("订阅状态正常")}
                {policy.plan ? ` · ${translateDynamic(policy.plan)}` : ""}
              </span>
              {(policy.windows.length > 2 || Boolean(policy.resetCredits)) && (
                <button
                  type="button"
                  onClick={() => setDetailsOpen(true)}
                  className="shrink-0 font-bold text-jn-primary-ink hover:underline"
                >
                  {t("共 {count} 项额度 →", { count: policy.windows.length })}
                </button>
              )}
            </div>
          </div>
        )}
      </div>

      {/* 3 · 紧凑参与模型池条（S-04） */}
      <RoutingCardRow
        account={account}
        index={routing}
        readOnly={selecting || disabled}
        onChanged={onRoutingChanged}
        onOpenPool={onOpenPool}
      />

      {/* 4 · 操作底栏（当前/直连 + 详情/刷新/编辑/删除） */}
      <div className="flex h-[25px] shrink-0 items-center gap-1">
        {current && (
          <span className="inline-flex h-6 items-center gap-1 rounded-full bg-jn-primary-soft px-2 text-[10px] font-bold text-jn-primary-ink" title={t("当前使用")}>
            <Icon name="check" size="xs" />
            {onDirectConnect ? t("当前") : t("当前使用")}
          </span>
        )}
        {onDirectConnect && !selecting && !disabled ? (
          <AccountCardDirectButton bindings={resolvedDirectBindings} variant="back" onClick={onDirectConnect} />
        ) : !current && canPromote && !selecting && !disabled ? (
          <button type="button" disabled={!isTauri} onClick={onPromote} className="jn-interactive inline-flex h-6 items-center gap-1 rounded-full border border-jn-line bg-jn-well px-2.5 text-[10px] font-semibold text-jn-text hover:border-jn-primary hover:text-jn-primary-ink disabled:opacity-45">
            <Icon name="terminal" size="xs" />
            {t("设为使用")}
          </button>
        ) : !current ? (
          <span className={cn("min-w-0 truncate text-[9.5px]", refresh?.stale ? "text-jn-danger" : "text-jn-text-3")}>
            {paused ? t("已暂停") : refresh?.stale ? t("刷新失败") : refresh?.fetchedAt ? formatSyncedAt(refresh.fetchedAt, new Date(), policy.showQuota ? "" : t("余额")) : (account.lastSyncText ? translateDynamic(account.lastSyncText) : account.lastSyncText)}
          </span>
        ) : null}
        <span className="min-w-0 flex-1" />
        {!selecting && !disabled && (
          <div className="flex shrink-0 items-center gap-1">
            <Tip label={t("查看完整详情")}><button type="button" aria-label={t("查看账号详情")} onClick={() => setDetailsOpen(true)} className="jn-interactive grid size-6 place-items-center rounded-[7px] bg-jn-well text-jn-text-2 hover:bg-jn-track hover:text-jn-text"><Icon name="fileText" size="xs" /></button></Tip>
            {refresh && <MiniRefreshButton label={policy.showQuota ? t("刷新当前账号") : t("刷新余额")} result={refresh} />}
            <Tip label={t("编辑连接")}><button type="button" aria-label={t("编辑连接")} onClick={onEdit} className="jn-interactive grid size-6 place-items-center rounded-[7px] bg-jn-well text-jn-text-2 hover:bg-jn-track hover:text-jn-text"><Pencil aria-hidden className="size-3" /></button></Tip>
            <Tip label={t("删除账号")}><button type="button" aria-label={t("删除账号")} onClick={onRemove} className="jn-interactive grid size-6 place-items-center rounded-[7px] bg-jn-danger-soft text-jn-danger hover:brightness-95"><Trash2 aria-hidden className="size-3" /></button></Tip>
          </div>
        )}
      </div>

      {/* 完整账号详情弹窗（承接 >2 个窗口、重置卡、完整 URL 等） */}
      {detailsOpen && (
        <ConfirmShell
          title={t("账号详情")}
          subtitle={`${displayName(account, hidden)} · ${entry.name}`}
          onClose={() => setDetailsOpen(false)}
          busy={false}
          footer={<JoluButton variant="neutral" onClick={() => setDetailsOpen(false)}>{t("关闭")}</JoluButton>}
        >
          <div className="jn-scroll flex max-h-[calc(100dvh-250px)] min-h-0 flex-col gap-4 overflow-y-auto overscroll-contain pr-1" data-account-details>
            {email && <SensitiveValue label={t("邮箱 / 账号")} value={email} />}
            {(!isApi || policy.expiresAt) && <SubscriptionExpiry account={account} quota={quota} />}
            {paused ? (
              <p className="text-xs text-jn-text-3">{t("已暂停查询，额度与余额不更新。")}</p>
            ) : (
              <>
                {(policy.showQuota || account.kind === "auth") && <SubscriptionMetrics account={account} quota={quota} />}
                {queries.balance && <ApiMetrics account={account} balance={balance} />}
                {policy.resetCredits && <ResetCreditsMetrics quota={quota} disabled={disabled} />}
              </>
            )}
            {account.baseUrl && <SensitiveValue label="Base URL" icon={Globe} value={account.baseUrl} />}
            {account.protocol && (
              <Stat
                label={t("服务协议")}
                value={account.supportedProtocols?.length ? account.supportedProtocols.map((p) => protocolLabel(p)).join(" / ") : protocolLabel(account.protocol)}
              />
            )}
            {account.model && <Stat label={t("默认模型")} value={account.model} />}
            {account.kind === "api" && account.masked && <SensitiveValue label={t("Key 标识")} icon={KeyRound} value={account.masked} />}
          </div>
        </ConfirmShell>
      )}
    </div>
  )

  return (
    <article role="listitem" data-account-card data-account-id={account.id} data-account-located={located ? "true" : undefined} className="h-[340px] min-w-0">
      <CardFlip flipped={flipped} front={frontFace} back={backFace} className="h-full w-full" />
    </article>
  )
}

