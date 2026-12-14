import { useI18n } from "@/i18n"
import { Icon } from "@/icons"
import { isTauri } from "@/lib/api"
import { cn } from "@/lib/utils"

export interface DirectBindingBadgeItem {
  agent: string
  label: string
  isBridge: boolean
}

export function normalizeDirectBindings(
  directBindings?: readonly DirectBindingBadgeItem[],
  directAgents?: readonly string[],
): DirectBindingBadgeItem[] {
  if (directBindings && directBindings.length > 0) return [...directBindings]
  if (!directAgents || directAgents.length === 0) return []
  return directAgents.map((label) => ({ agent: label, label, isBridge: false }))
}

export function directBindingSummary(
  bindings: readonly DirectBindingBadgeItem[],
  t: (key: string, params?: Record<string, string | number>) => string,
): string {
  const nativeLabels = bindings.filter((b) => !b.isBridge).map((b) => b.label)
  const bridgeLabels = bindings.filter((b) => b.isBridge).map((b) => b.label)
  const parts: string[] = []
  if (nativeLabels.length > 0) {
    parts.push(t("直连: {agents}", { agents: nativeLabels.join(t("、")) }))
  }
  if (bridgeLabels.length > 0) {
    parts.push(t("单连接: {agents}（协议桥接）", { agents: bridgeLabels.join(t("、")) }))
  }
  return parts.join(" · ")
}

export function directActionButtonText(
  bindings: readonly DirectBindingBadgeItem[],
  t: (key: string, params?: Record<string, string | number>) => string,
): string {
  if (bindings.length === 0) return t("直连")
  const hasNative = bindings.some((b) => !b.isBridge)
  const hasBridge = bindings.some((b) => b.isBridge)
  if (hasBridge && !hasNative) return t("单连接 {count}", { count: bindings.length })
  return t("已直连 {count}", { count: bindings.length })
}

export function AccountCardDirectButton({
  bindings,
  variant = "front",
  onClick,
}: {
  bindings: readonly DirectBindingBadgeItem[]
  variant?: "front" | "back"
  onClick: () => void
}) {
  const { t } = useI18n()
  const hasBindings = bindings.length > 0
  const hasBridgeOnly = hasBindings && bindings.every((b) => b.isBridge)
  const label = directActionButtonText(bindings, t)
  const summary = hasBindings ? directBindingSummary(bindings, t) : t("直连到 Agent")
  const toneClass = hasBindings
    ? hasBridgeOnly
      ? "border-jn-info/40 bg-jn-info-soft text-jn-info"
      : "border-jn-primary/40 bg-jn-primary-soft text-jn-primary-ink"
    : variant === "front"
      ? "border-white/80 bg-white/88 text-jn-primary-ink hover:bg-white dark:border-white/12 dark:bg-jn-surface/88 dark:hover:bg-jn-surface"
      : "border-jn-line bg-jn-well text-jn-text hover:border-jn-primary hover:text-jn-primary-ink"
  return (
    <button
      type="button"
      disabled={!isTauri}
      aria-label={summary}
      title={summary}
      onClick={(e) => {
        if (variant === "front") e.stopPropagation()
        onClick()
      }}
      className={cn(
        "jn-interactive inline-flex h-6 items-center gap-1 rounded-full border px-2 font-semibold disabled:opacity-45",
        variant === "front" ? "text-[10.5px] shadow-[0_1px_4px_rgba(11,31,21,0.06)] backdrop-blur-xs" : "text-[10px]",
        toneClass,
      )}
    >
      <Icon name="connect" size="xs" />
      {label}
    </button>
  )
}

export function AccountCardDirectBadge({
  bindings,
}: {
  bindings: readonly DirectBindingBadgeItem[]
}) {
  const { t } = useI18n()
  if (bindings.length === 0) return null

  const nativeLabels = bindings.filter((b) => !b.isBridge).map((b) => b.label)
  const bridgeLabels = bindings.filter((b) => b.isBridge).map((b) => b.label)

  return (
    <>
      {nativeLabels.length > 0 && (
        <span
          className="inline-flex max-w-full items-center gap-1 rounded-full border border-jn-primary/35 bg-jn-primary-soft/90 px-2.5 py-0.5 text-[10.5px] font-semibold text-jn-primary-ink backdrop-blur-xs"
          title={t("直连模式 · 离线可用")}
        >
          <Icon name="connect" size="xs" className="shrink-0 text-jn-primary" />
          <span className="truncate">{t("直连: {agents}", { agents: nativeLabels.join(t("、")) })}</span>
        </span>
      )}
      {bridgeLabels.length > 0 && (
        <span
          className="inline-flex max-w-full items-center gap-1 rounded-full border border-jn-info/35 bg-jn-info-soft/90 px-2.5 py-0.5 text-[10.5px] font-semibold text-jn-info backdrop-blur-xs"
          title={t("单连接路由 · 协议转换（需保持 Jolu 运行）")}
        >
          <Icon name="connect" size="xs" className="shrink-0 text-jn-info" />
          <span className="truncate">{t("单连接: {agents}（协议桥接）", { agents: bridgeLabels.join(t("、")) })}</span>
        </span>
      )}
    </>
  )
}
