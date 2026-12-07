import { useId, useState, type ReactNode } from "react"
import { translateDynamic, useI18n } from "@/i18n"
import "./capsule.css"
import { cn } from "@/lib/utils"
import { SHIMMER_CYCLE_MS, SHIMMER_MIN_CYCLES, useCycleExit } from "@/lib/motion"
import { quotaRowsFor } from "@/lib/authQuotaRows"
import { remainingPercent } from "@/lib/quota"
import { windowRingColor, windowShortLabel } from "@/lib/providers/registry"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { Icon } from "@/icons"
import { StatusDot } from "@/components/ui/primitives"
import {
  IslandConnectionDrawer,
  IslandConnectionTrigger,
  type IslandConnectionControl,
} from "./IslandConnectionDrawer"
import { AnimatedTokens, TokenDelta, type DeltaPhase } from "./TokenDelta"
import { SessionList } from "./SessionList"
import type { CarriedDeltaSource } from "@/lib/carriedDelta"
import type { ProviderId } from "@/lib/providerCatalog"
import type { PlatformId, QuotaWindow, SessionActivity } from "@/types"
import { api, isTauri, type SourceBreakdownDto } from "@/lib/api"

/**
 * UsageIsland —— 宽 400、padding [12,16]、gap 10、圆角 18（附录 A.4）
 *
 * 收缩态不显示「打开主面板」按钮；双击进入展开态，
 * 展开态右上角提供连接切换入口。
 */
export const ISLAND_WIDTH = 400

export interface IslandData {
  platform: PlatformId
  /** 品牌图标标识（必填，由 connectionIdentity 单一来源解析，防止下游误传 platform） */
  logoId: ProviderId
  platformName: string
  /** 接入方式只有官方订阅（Auth，绿）与 API Key（API，蓝）两种。决定徽标颜色与文字 */
  kind: "auth" | "api"
  localMetrics?: { token: string | null; credits: string | null; message: string }
  /** 非 Claude/Codex 平台：在线剩余额度与本机消耗分别展示。 */
  /**
   * 额度数据不可用（未连接 / 查询失败 / 该来源不提供额度）。
   * Auth 仍保留额度布局与未知值，不回退到 API 指标。
   */
  quotaUnavailable?: boolean
  quotaMessage?: string
  /** Auth：额度窗口；API 模式不使用 */
  quotas?: QuotaWindow[]
  /** API：今日 Token 与今日费用 */
  apiToday?: { token: string | null; cost: string | null; costEstimated?: boolean; tokenLabel?: string }
  balanceText?: string
  /** 网关余额水位（§2.5）：充足绿 / 耗尽红；缺省按充足处理 */
  balanceLevel?: "healthy" | "empty"
  /** 网关余额的获取时刻（快照）。余额不是实时值，标注时刻避免与网关面板即时值对不上时无从判断 */
  balanceTimeText?: string
  apiMessage?: string
  connectionLabel?: string
  sessions?: SessionActivity[]
  sessionCountText?: string | null
  deltaText?: string | null
  /** 实时累计增量数值；有值时数字带补间动画，优先于 deltaText */
  deltaTokens?: number | null
  /** 实时追数键：数值由叶子组件从 LiveCountsContext 订阅，追数期间岛体不逐帧重渲染 */
  deltaCountKey?: string
  deltaPhase?: DeltaPhase
  todayTokenText?: string | null
  /**
   * 今日 Token 的覆盖说明（P1-4）。两种用处：
   * - 部分覆盖：`n / m 条有 Token`，提醒主数字是已知小计不是整日总量；
   * - 全部未知：`n 条记录没有 Token`，此时 `todayTokenText` 是 `—`。
   * 全覆盖 / 无记录时为 null。
   */
  todayTokenNote?: string | null
  sourceText?: string
  status?: { tone: "success" | "warn" | "danger"; label: string }
  /** 会话区标题。来源无可信运行状态时用「最近活跃会话」，不得称为运行中（§2.1.2） */
  sessionSectionTitle?: string
  /** 采集源中断时，把当前会话显式标为状态未知。 */
  sessionStatusUnknown?: boolean
  /** 未连接 / 连接过期时的说明，设置后不画进度条 */
  unavailable?: { title: string; hint: string; tone: "warn" | "danger" }
  /** 胶囊样式用：有可用连接 / 额度查询失败。经典样式不读这两个字段 */
  connected?: boolean
  queryFailed?: boolean
  /** 胶囊样式用：有会话正在写入 Token（来源提供可信运行状态时才为真）。经典样式不读 */
  working?: boolean
  /** 「正在写」的可信度（胶囊眼睛：确证绿 / 推测青 / 不知道灰） */
  writingLevel?: "confirmed" | "inferred" | "unknown" | "idle"
  /** 本岛连接上有自动化任务在等额度恢复（胶囊的「等额度」表情） */
  automationWaiting?: boolean
  /** 今日按已存连接分解（胶囊展开卡片；卡片收起时为 null） */
  sourceBreakdown?: SourceBreakdownDto | null
  /** 网关正在调用的另一条订阅连接的额度（胶囊的额度环临时显示它；其余部分仍是本岛连接） */
  relayQuota?: { platform: PlatformId; name: string; windows: QuotaWindow[] } | null
  /** 胶囊样式用：本轮已写入的 Token 增量；未知为 null，不写假的 0。经典样式不读 */
  liveDelta?: number | null
  /**
   * 胶囊样式用：收缩胶囊尾部增量段的常驻数值，**锁存值 ?? 今日累计**。
   * A：会话进行中锁存 `running_tokens`（只含 running 会话）的最新读数，结束后停在这个读数上，
   *    数字不跳变、不重新起跳；新一轮开始时被新值覆盖。
   * B：没有锁存（应用重启丢了内存态）时用 `today_tokens`（今日已落库的新鲜 Token 合计）兜底。
   * 两者都未知 / 为 0 时不渲染。经典样式不读
   */
  carriedDelta?: number | null
  /** 胶囊样式用：`carriedDelta` 的来源——`session` = 本轮锁存，`today` = 今日累计兜底。决定文案差异；经典样式不读 */
  carriedSource?: CarriedDeltaSource | null
  /** 胶囊样式用：`carriedDelta` 的追数键。只在进行中给；结束后传空，数字停在最后值不跑逐帧动画 */
  carriedCountKey?: string
  /** 胶囊样式用：生效连接的 id，切换连接时据此重置额度基线 */
  connectionId?: string | null
  /** 跳到用量页时带的连接筛选：只在归属确定（exact）时有值，见 `usageJumpConnection` */
  usageConnectionId?: string | null
  /**
   * 胶囊样式用：本平台正在跑的那条**已存连接**（连接归因的 exact / active_config / mapped 三档）。
   * `platform` 档或缺失时为 null —— 收缩态那一行继续显示平台名，绝不显示猜出来的连接。
   * 经典样式不读这个字段。
   */
  activeConnection?: { id: string; name: string; confidence: "exact" | "active_config" | "mapped" } | null
  /** 3A 陌生 Key 防呆：当前平台在本机生效了一把尚未录入 Jolu 的外部 Key / 登录 */
  unregisteredLocal?: { platform: string; kind: "auth" | "api"; masked: string; baseUrl: string | null; sourceAgent?: string | null } | null
  enrollingLocal?: boolean
  enrollNotice?: { tone: "ok" | "warn" | "err"; text: string } | null
  onEnrollLocal?: () => void
  onDismissUnregistered?: () => void
  /** 外部代理占位或用户已选择「暂不收录」时安静降级为仅本机统计，不展示旧账号额度 */
  localOnlyMode?: "external_proxy" | "ignored_unregistered" | null
  onRestoreIgnoredUnregistered?: () => void
  /** 1A 并发多 Agent 气泡：后台同时在写的其它平台及一键轮换回调 */
  concurrentPeers?: {
    platform: string
    platformName: string
    runningCount: number
    runningTokens: number | null
    todayTokens: number | null
    connectionName: string | null
  }[]
  onCycleConcurrent?: () => void
  /** 1A 展开态跨平台活跃会话列表（除当前主平台外仍在跑的其它平台会话） */
  crossPlatformSessions?: {
    platform: PlatformId
    platformName: string
    id: string
    title: string
    state: "running" | "done" | "failed" | "unknown"
    deltaTokens: number | null
    connectionName: string | null
    confidence: "exact" | "active_config" | "mapped" | "platform"
  }[]
  /** 4B 受控 Agent Hooks 高优提醒（后台等待授权确认 / 等待输入 / 本轮完成） */
  approvalAlert?: {
    platform: string
    platformName: string
    kind: "waiting_approval" | "waiting_input" | "turn_complete" | "running" | "idle"
    sessionId: string | null
    summary: string
  } | null
  /** 1A / 3A 切换或接力 1.5s 轻提示 */
  dynamicCue?: { kind: "agent" | "account" | "unregistered"; label: string } | null
  /** 4.2b：短时信号（额度 80% / 用尽 / 网关拒绝 / 新会话）；motion=false 时只改颜色 */
  signal?: { kind: string; label: string; at: number; motion: boolean } | null
  /** 4.2b：正在跟随主窗口看的连接（本体岛）；点「解除」回到自己的连接 */
  following?: { label: string; onUnfollow: () => void } | null
}

function Shell({
  className,
  children,
  onDoubleClick,
  minHeight,
  refreshKey,
  refreshing,
}: {
  className?: string
  children: React.ReactNode
  onDoubleClick?: () => void
  minHeight?: number
  /** 刷新序号：变化即起跑一轮整卡柔光，不依赖 `refreshing` 是否被观察到为真 */
  refreshKey?: number
  /** 刷新进行中：柔光循环掠过；结束后补齐当前这一轮再收 */
  refreshing?: boolean
}) {
  const shimmering = useCycleExit(refreshKey ?? 0, Boolean(refreshing), SHIMMER_CYCLE_MS, SHIMMER_MIN_CYCLES)

  return (
    <div
      onDoubleClick={onDoubleClick}
      // 拖动由 IslandWindow 统一处理，避免与系统默认拖拽重复启动。
      className={cn(
        "island-shell cls-shell relative flex shrink-0 select-none flex-col gap-2.5 px-4 py-3.5",
        className,
      )}
      style={{ width: `var(--island-shell-width, ${ISLAND_WIDTH}px)`, minHeight }}
    >
      {shimmering && (
        /* 不带 key：一旦重挂动画就从起点重来，正是「卡一下」的来源。
           整个生命周期只挂载一次，由 useCycleExit 在轮次边界摘除。 */
        <span aria-hidden className="island-refresh-veil">
          <span className="island-refresh-shimmer" />
        </span>
      )}
      {children}
    </div>
  )
}

function PlatformHead({ data }: { data: IslandData }) {
  const { t } = useI18n()
  return (
    <div className="flex items-center gap-1.5">
      <PlatformLogo platform={data.logoId} />
      <span className="text-[13.5px] font-semibold text-[var(--pn-capsule-text)]">{data.platformName}</span>
      <span className={cn("cap-chip", data.localMetrics ? "" : data.kind === "auth" ? "cap-g" : "cap-b")}>
        {data.localMetrics ? t("本机") : data.kind === "auth" ? "Auth" : "API"}
      </span>
    </div>
  )
}

function classicBarColor(quota: QuotaWindow, platform: PlatformId): string {
  const used = quota.usedPercent
  if (used !== null && used >= 100) return "var(--pn-capsule-red)"
  if (used !== null && used >= 80) return "var(--pn-capsule-orange)"
  return windowRingColor(quota.key, platform)
}

function ClassicQuotaBarRow({
  quota,
  platform,
  detailed = false,
}: {
  quota: QuotaWindow
  platform: PlatformId
  detailed?: boolean
}) {
  const { t } = useI18n()
  const pct = quota.usedPercent === null ? null : Math.max(0, Math.min(100, Math.round(quota.usedPercent)))
  const rem = quota.usedPercent === null ? null : remainingPercent(quota.usedPercent)
  const label = translateDynamic(windowShortLabel(quota.key) ?? quota.windowName)
  const reset = quota.resetCountdown?.replace(/^还剩\s*/, "").replace(/\s*left$/i, "") ?? null
  const color = classicBarColor(quota, platform)

  if (detailed) {
    return (
      <div className="flex flex-col gap-1" data-quota-row={quota.key}>
        <div className="flex items-center gap-1.5">
          <span className="text-[11.5px] font-semibold text-[var(--pn-capsule-text)]">{label}</span>
          {reset && (
            <span className="text-[10px] text-[var(--pn-capsule-text-3)]">
              {reset === t("等待更新") ? reset : t("{time} 后重置", { time: reset })}
            </span>
          )}
          <span className="flex-1" />
          <span className="tnum font-mono text-xs font-bold" style={{ color }} title={rem !== null ? t("剩余 {percent}%", { percent: rem }) : undefined}>
            {pct === null ? "—" : `${pct}%`}
          </span>
        </div>
        <div className="cap-bento-bar-track h-1.5">
          {pct !== null && (
            <div
              className="cap-bento-bar-fill"
              style={{ width: `${Math.max(pct, pct > 0 ? 4 : 0)}%`, background: color }}
            />
          )}
        </div>
      </div>
    )
  }

  return (
    <div className="flex w-full items-center gap-2.5" data-quota-row={quota.key}>
      <span className="w-12 shrink-0 truncate text-[11px] font-medium text-[var(--pn-capsule-text-2)]">{label}</span>
      <div className="cap-bento-bar-track h-1.5 flex-1">
        {pct !== null && (
          <div
            className="cap-bento-bar-fill"
            style={{ width: `${Math.max(pct, pct > 0 ? 4 : 0)}%`, background: color }}
          />
        )}
      </div>
      <span className="tnum w-9 shrink-0 text-right font-mono text-[11.5px] font-bold text-[var(--pn-capsule-text)]">
        {pct === null ? "—" : `${pct}%`}
      </span>
    </div>
  )
}

/** 收缩态：图二风深色进度条卡片（零 Bot 干扰，信息直读） */
export function IslandCollapsed({
  data,
  onExpand,
  refreshKey,
  refreshing,
}: {
  data: IslandData
  onExpand?: () => void
  refreshKey?: number
  refreshing?: boolean
}) {
  const { t } = useI18n()
  const showQuotas = data.kind === "auth" || (data.quotas?.length ?? 0) > 0
  const quotaRows = quotaRowsFor(data.platform, data.quotas)
  return (
    <Shell onDoubleClick={onExpand} refreshKey={refreshKey} refreshing={refreshing}>
      <div className="flex w-full items-center gap-2">
        <PlatformHead data={data} />
        {data.status && (
          <span className="inline-flex h-5 items-center gap-1 rounded-full bg-white/10 px-2 text-[10px] font-semibold text-[var(--pn-capsule-text-2)]">
            <StatusDot tone={data.status.tone} />
            {data.status.label}
          </span>
        )}
        <span className="flex-1" />
        {data.todayTokenText ? (
          <span className="tnum font-mono text-[11px] font-semibold text-[var(--pn-capsule-text-2)]">
            {t("今日 {tokens}", { tokens: data.todayTokenText })}
          </span>
        ) : data.sessionCountText ? (
          <span className="text-[11px] text-[var(--pn-capsule-text-2)]">{data.sessionCountText}</span>
        ) : null}
      </div>

      <div className="flex w-full items-center gap-3.5">
        <div className="flex min-w-0 flex-1 flex-col gap-2">
          {data.unregisteredLocal ? (
            <div className="flex flex-col gap-1">
              <div className="flex items-center gap-1.5">
                <StatusDot tone="warn" />
                <span className="text-xs font-medium text-warn">
                  {t("未收录凭证 {masked}", { masked: data.unregisteredLocal.masked })}
                </span>
              </div>
              <p className="text-[11px] text-text-tertiary">{t("双击卡片一键收录到账号管理")}</p>
            </div>
          ) : data.unavailable ? (
            <div className="flex flex-col gap-1">
              <div className="flex items-center gap-1.5">
                <StatusDot tone={data.unavailable.tone} />
                <span
                  className={cn(
                    "text-xs font-medium",
                    data.unavailable.tone === "warn" ? "text-warn" : "text-danger",
                  )}
                >
                  {data.unavailable.title}
                </span>
              </div>
              <p className="text-[11px] text-text-tertiary">{data.unavailable.hint}</p>
            </div>
          ) : data.localMetrics ? (
            <><MetricRow label={t("本机今日 Token")} value={data.localMetrics.token} /><MetricRow label={t("今日上报积分")} value={data.localMetrics.credits} /></>
          ) : showQuotas ? (
            quotaRows.slice(0, 2).map((q) => <ClassicQuotaBarRow key={q.key} quota={q} platform={data.platform} />)
          ) : (
            <>
              <MetricRow label={data.apiToday?.tokenLabel ?? t("今日 Token")} value={data.apiToday?.token} />
              <MetricRow
                label={data.apiToday?.costEstimated ? t("本机费用（估算）") : t("今日费用")}
                value={data.apiToday?.cost}
                tone={data.apiToday?.costEstimated ? "warn" : "default"}
              />
            </>
          )}
        </div>
        {(data.deltaTokens != null || (data.deltaText && data.deltaText !== "—")) && !data.unavailable && (
          <TokenDelta
            text={data.deltaText ?? null}
            tokens={data.deltaTokens}
            countKey={data.deltaCountKey}
            phase={data.deltaPhase ?? "hold"}
          />
        )}
      </div>
      {showQuotas && data.quotaMessage && (
        <p className="w-full truncate text-[10px] text-text-tertiary" title={data.quotaMessage}>{data.quotaMessage}</p>
      )}
      {!showQuotas && data.apiMessage && (
        <p className="w-full truncate text-[10px] text-text-tertiary" title={data.apiMessage}>{data.apiMessage}</p>
      )}
    </Shell>
  )
}

function MetricRow({
  label,
  value,
  hint,
  tone = "default",
}: {
  label: string
  value?: string | null
  /** 值后的小字补充，如余额快照的获取时刻；仅在有意义值时显示 */
  hint?: string | null
  tone?: "default" | "warn" | "success" | "empty"
}) {
  return (
    <div className="flex w-full items-center justify-between gap-3">
      <span className="shrink-0 text-xs text-text-secondary">{label}</span>
      {/* 连接名可以很长（CC Switch 的名称 + 掩码），不截断会把整行挤成两行、顶开岛体高度 */}
      <span className="flex min-w-0 items-baseline gap-1.5">
        <span
          title={value ?? undefined}
          className={cn(
            "tnum min-w-0 truncate font-mono text-[13px] font-semibold",
            value == null
              ? "text-text-tertiary"
              : tone === "warn"
                ? "text-warn"
                : tone === "success"
                  ? "text-success-text"
                  : tone === "empty"
                    ? "text-danger"
                    : "text-text-primary",
          )}
        >
          {value ?? "—"}
        </span>
        {hint && value != null && <span className="shrink-0 text-[10px] font-normal text-text-tertiary">{hint}</span>}
      </span>
    </div>
  )
}

/**
 * 经典展开态（I-08 中列）：采纳图 2 深色双进度条卡片 + 3 格紧凑统计，
 * 顶栏共用原生深色内嵌连接抽屉与内置窗口控制面。
 */
export function IslandExpanded({
  data,
  connectionSwitcher,
  connectionControl,
  connectionMenuOpen = false,
  onConnectionMenuOpenChange,
  panelMode = "overview",
  onPanelModeChange,
  controlPanel,
  refreshMinutes = 5,
  onCollapse,
  refreshKey,
  refreshing,
}: {
  data: IslandData
  connectionSwitcher?: ReactNode
  connectionControl?: IslandConnectionControl
  connectionMenuOpen?: boolean
  onConnectionMenuOpenChange?: (open: boolean) => void
  panelMode?: "overview" | "controls"
  onPanelModeChange?: (mode: "overview" | "controls") => void
  controlPanel?: ReactNode
  refreshMinutes?: number
  onCollapse?: () => void
  refreshKey?: number
  refreshing?: boolean
}) {
  const { t } = useI18n()
  const sessionTotal = data.sessions?.length ?? 0
  const showQuotas = data.kind === "auth" || (data.quotas?.length ?? 0) > 0
  const quotaRows = quotaRowsFor(data.platform, data.quotas)
  const footnoteItems = [
    showQuotas && data.quotaMessage,
    data.localMetrics?.message,
    !showQuotas && !data.localMetrics && data.apiMessage,
    data.todayTokenNote,
    data.sourceText,
  ].filter(Boolean) as string[]
  const footnoteCompact = footnoteItems.join(" · ")
  const footnoteFull = footnoteItems.join("\n")

  return (
    <Shell onDoubleClick={onCollapse} refreshKey={refreshKey} refreshing={refreshing}>
      {panelMode === "controls" && controlPanel ? (
        controlPanel
      ) : (
        <>
          <div className="flex w-full items-center gap-2">
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              <PlatformHead data={data} />
              {data.status && (
                <div className="flex items-center gap-1.5 text-[10.5px] text-[var(--pn-capsule-text-2)]">
                  <StatusDot tone={data.status.tone} />
                  <span className="truncate">{data.status.label}</span>
                </div>
              )}
            </div>
            <div className="cap-hd-actions">
              {connectionControl ? (
                <IslandConnectionTrigger
                  open={connectionMenuOpen}
                  followActive={connectionControl.followActive}
                  canFollowActive={Boolean(connectionControl.onSelectFollowActive)}
                  loading={connectionControl.loading}
                  onToggle={() => onConnectionMenuOpenChange?.(!connectionMenuOpen)}
                />
              ) : (
                connectionSwitcher
              )}
              {controlPanel && (
                <button
                  type="button"
                  aria-label={t("窗口控制")}
                  title={t("窗口控制（也可右键卡片直达）")}
                  onPointerDown={(e) => e.stopPropagation()}
                  onDoubleClick={(e) => e.stopPropagation()}
                  onClick={(e) => {
                    e.stopPropagation()
                    onConnectionMenuOpenChange?.(false)
                    onPanelModeChange?.("controls")
                  }}
                  className="cap-gear-btn"
                >
                  <Icon name="sliders" size="xs" />
                </button>
              )}
            </div>
          </div>

          {connectionMenuOpen && connectionControl && (
            <IslandConnectionDrawer
              {...connectionControl}
              onClose={() => onConnectionMenuOpenChange?.(false)}
            />
          )}

          {data.unregisteredLocal ? (
            <div className="cls-bars-box">
              <p className="text-[11px] leading-relaxed text-[var(--pn-capsule-text-2)]">
                {t("检测到 {agent} 当前生效凭证", { agent: data.unregisteredLocal.sourceAgent ?? t("本机") })}{" "}
                <code className="font-mono text-[var(--pn-capsule-orange)]">{data.unregisteredLocal.masked}</code>{" "}
                {t("尚未收录，已隐藏旧账号额度以防误导。")}
              </p>
              {data.enrollNotice?.tone === "err" && (
                <p className="text-[11px] leading-relaxed text-[var(--pn-capsule-red)]">{data.enrollNotice.text}</p>
              )}
              <div className="flex flex-wrap items-center gap-2">
                {data.onEnrollLocal && (
                  <button
                    type="button"
                    disabled={Boolean(data.enrollingLocal)}
                    onDoubleClick={(e) => e.stopPropagation()}
                    onClick={() => data.onEnrollLocal?.()}
                    className="cap-pill text-[var(--pn-capsule-cyan)] disabled:opacity-50"
                  >
                    {data.enrollingLocal ? t("正在收录…") : t("一键收录到账号管理")}
                  </button>
                )}
                {data.onDismissUnregistered && (
                  <button
                    type="button"
                    onDoubleClick={(e) => e.stopPropagation()}
                    onClick={() => data.onDismissUnregistered?.()}
                    className="cap-pill text-[var(--pn-capsule-text-3)]"
                  >
                    {t("暂不收录")}
                  </button>
                )}
                {isTauri && (
                  <button
                    type="button"
                    onDoubleClick={(e) => e.stopPropagation()}
                    onClick={() => void api.openMainSection("connections").catch(() => {})}
                    className="cap-pill"
                  >
                    {t("供应商页 →")}
                  </button>
                )}
              </div>
            </div>
          ) : data.localOnlyMode ? (
            <div className="cls-bars-box">
              <p className="text-[11px] leading-relaxed text-[var(--pn-capsule-text-2)]">
                {data.localOnlyMode === "external_proxy"
                  ? t("检测到当前由外部本机代理托管，已隐藏旧账号额度，仅显示本机实时统计。")
                  : t("已忽略当前未收录凭证，仅显示本机实时统计（切换新凭证后会自动恢复提醒）。")}
              </p>
              {data.localOnlyMode === "ignored_unregistered" && data.onRestoreIgnoredUnregistered && (
                <button
                  type="button"
                  onDoubleClick={(e) => e.stopPropagation()}
                  onClick={() => data.onRestoreIgnoredUnregistered?.()}
                  className="cap-pill text-[var(--pn-capsule-cyan)]"
                >
                  {t("恢复收录提醒")}
                </button>
              )}
            </div>
          ) : data.unavailable ? (
            <div className="cls-bars-box">
              <div className="flex items-center gap-1.5">
                <StatusDot tone={data.unavailable.tone} />
                <span className={cn("text-xs font-medium", data.unavailable.tone === "warn" ? "text-warn" : "text-danger")}>
                  {data.unavailable.title}
                </span>
              </div>
              <p className="text-[11px] text-[var(--pn-capsule-text-3)]">{data.unavailable.hint}</p>
            </div>
          ) : showQuotas ? (
            <div className="cls-bars-box">
              {quotaRows.slice(0, 2).map((q) => (
                <ClassicQuotaBarRow key={q.key} quota={q} platform={data.platform} detailed />
              ))}
              {data.balanceText && (
                <MetricRow label={t("网关余额")} value={data.balanceText} hint={data.balanceTimeText} tone={data.balanceLevel === "empty" ? "empty" : "success"} />
              )}
            </div>
          ) : data.localMetrics ? (
            <div className="cls-bars-box">
              <MetricRow label={t("本机今日 Token")} value={data.localMetrics.token} />
              <MetricRow label={t("今日上报积分")} value={data.localMetrics.credits} />
            </div>
          ) : (
            <div className="cls-bars-box">
              <MetricRow label={data.apiToday?.tokenLabel ?? t("今日 Token")} value={data.apiToday?.token} />
              <MetricRow
                label={data.apiToday?.costEstimated ? t("本机费用（估算）") : t("今日费用")}
                value={data.apiToday?.cost}
                tone={data.apiToday?.costEstimated ? "warn" : "default"}
              />
              {data.connectionLabel && <MetricRow label={t("连接")} value={data.connectionLabel} />}
              {data.balanceText && (
                <MetricRow label={t("网关余额")} value={data.balanceText} hint={data.balanceTimeText} tone={data.balanceLevel === "empty" ? "empty" : "success"} />
              )}
            </div>
          )}

          {/* 3 格紧凑统计块 */}
          <div className="cls-stat-grid">
            <div className="cls-stat-cell">
              <span className="text-[10px] text-[var(--pn-capsule-text-3)]">{t("今日 Token")}</span>
              <span className="tnum truncate font-mono text-xs font-bold text-[var(--pn-capsule-text)]">
                {data.todayTokenText ?? data.apiToday?.token ?? data.localMetrics?.token ?? "—"}
              </span>
            </div>
            <div className="cls-stat-cell">
              <span className="text-[10px] text-[var(--pn-capsule-text-3)]">{t("活跃会话")}</span>
              <span className="tnum truncate font-mono text-xs font-bold text-[var(--pn-capsule-text)]">
                {sessionTotal > 0 ? t("{count} 条", { count: sessionTotal }) : t("空闲")}
              </span>
            </div>
            <div className="cls-stat-cell">
              <span className="text-[10px] text-[var(--pn-capsule-text-3)]">{t("刷新周期")}</span>
              <span className="tnum truncate font-mono text-xs font-bold text-[var(--pn-capsule-text)]">
                {t("{n} 分钟", { n: refreshMinutes })}
              </span>
            </div>
          </div>

          {sessionTotal > 0 && (
            <div className="flex flex-col gap-1.5">
              <div className="flex w-full items-center justify-between">
                <span className="text-[11px] font-semibold text-[var(--pn-capsule-text-3)]">
                  {data.sessionSectionTitle ?? t("运行中的会话 · {count}", { count: sessionTotal })}
                </span>
                <AnimatedTokens tokens={data.deltaTokens} text={data.deltaText} countKey={data.deltaCountKey} />
              </div>
              <SessionList sessions={data.sessions!} showUnknownTag={data.sessionStatusUnknown} />
            </div>
          )}

          {!data.unregisteredLocal && data.enrollNotice && (
            <p className={cn("text-[10.5px] leading-relaxed", data.enrollNotice.tone === "warn" ? "text-warn" : "text-success-text")}>
              {data.enrollNotice.text}
            </p>
          )}

          <div className="cap-foot-compact">
            <span className="cap-foot-note" title={footnoteFull || undefined}>
              {footnoteCompact || t("右键或点 ⚙ 翻切窗口控制面")}
            </span>
            {isTauri && (
              <span className="cap-lnk shrink-0">
                <button
                  type="button"
                  onDoubleClick={(e) => e.stopPropagation()}
                  onClick={() => void api.openMainUsage(data.platform, data.usageConnectionId ?? null).catch(() => {})}
                >
                  {t("查看用量 →")}
                </button>
              </span>
            )}
          </div>
        </>
      )}
    </Shell>
  )
}

export function SourceFooter({ text }: { text: string }) {
  const { t } = useI18n()
  const id = useId()
  const [open, setOpen] = useState(false)
  return (
    <div className="relative w-full border-t pt-2 text-[10px] leading-relaxed text-text-tertiary"
      onMouseEnter={() => setOpen(true)} onMouseLeave={() => setOpen(false)}>
      <button type="button" className="block w-full truncate text-left" aria-label={t("查看完整统计来源说明")}
        aria-describedby={open ? id : undefined} onFocus={() => setOpen(true)} onBlur={() => setOpen(false)}
        onClick={() => setOpen(true)} onDoubleClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => { if (event.key === "Escape") { setOpen(false); event.stopPropagation() } }}>
        {text}
      </button>
      {open && <div id={id} role="tooltip" className="motion-popover absolute inset-x-0 bottom-full z-30 max-h-[calc(100dvh-48px)] overflow-auto rounded-[8px] border bg-surface p-3 text-text-secondary shadow-popover">{text}</div>}
    </div>
  )
}