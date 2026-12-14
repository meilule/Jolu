import { translateDynamic, useI18n } from "@/i18n"
import { Icon } from "@/icons"
import type { AgentRow } from "@/lib/agentPage"
import { bridgeDirectionLabel, directModeBadgeLabel, type DirectSwitchState } from "@/lib/directSwitch"
import { canRunAgentUpdate, formatVersionTag, isAgentUpdateAvailable } from "@/lib/opsSettings"
import type { AgentVersionRow } from "@/lib/settingsApi"
import { DURATION, EASE, m, Presence } from "@/motion"
import { Banner, Button, StatusPill, type StatusTone } from "@/ui"

export interface DirectStageHeaderProps {
  activeRow: AgentRow
  switchState: DirectSwitchState
  activeVersion: AgentVersionRow | null
  updatingAgent: string | null
  onUpdateAgent?: (agent: string) => void
  canWire: boolean
  allBusy: boolean
  isDirectWired: boolean
  isRelayWired: boolean
  isOutdated: boolean
  isBridgeUnreachable: boolean
  hasPreviewTarget: boolean
  diffOpen: boolean
  onToggleDiff: () => void
  justSynced: boolean
  geminiNotices: string[]
  onSyncDirect: () => void
  onUnwire: (agent: string) => void
  onSwitchToRelay: () => void
}

/** M5 直连切换主区的状态标题行、版本更新徽标、轻量已同步反馈与上下文横幅集合。 */
export function DirectStageHeader({
  activeRow,
  switchState,
  activeVersion,
  updatingAgent,
  onUpdateAgent,
  canWire,
  allBusy,
  isDirectWired,
  isRelayWired,
  isOutdated,
  isBridgeUnreachable,
  hasPreviewTarget,
  diffOpen,
  onToggleDiff,
  justSynced,
  geminiNotices,
  onSyncDirect,
  onUnwire,
  onSwitchToRelay,
}: DirectStageHeaderProps) {
  const { t } = useI18n()
  const isBridgeMode = switchState.mode === "direct_bridge"
  const stateTone: StatusTone = isDirectWired
    ? (isOutdated || isBridgeUnreachable ? "danger" : isBridgeMode ? "info" : "success")
    : isRelayWired
      ? "warning"
      : "neutral"
  const stateLabel = isOutdated
    ? t("关联连接已变更")
    : isBridgeUnreachable
      ? t("本地桥接监听未运行")
      : isDirectWired
        ? directModeBadgeLabel(isBridgeMode ? "bridge" : "native")
        : isRelayWired
          ? t("模型路由转发中")
          : !canWire
            ? t("未检测到本机安装")
            : t("未直连")

  const currentVerTag = activeVersion ? formatVersionTag(activeVersion.version) : null
  const latestVerTag = isAgentUpdateAvailable(activeVersion) ? formatVersionTag(activeVersion?.latest_version) : null
  const canUpdateActive = Boolean(activeVersion && canRunAgentUpdate(activeVersion) && onUpdateAgent)

  return (
    <>
      <div className="flex min-h-[28px] items-center justify-between gap-3 px-0.5 pt-1">
        <div className="flex min-w-0 flex-1 items-center gap-2 overflow-hidden">
          <span className="shrink-0 whitespace-nowrap text-[15px] font-bold text-jn-text">
            {t("{name} 供应商配置", { name: activeRow.name })}
          </span>
          <StatusPill tone={stateTone} className="shrink-0">{stateLabel}</StatusPill>
          {isDirectWired && isBridgeMode && switchState.callerProtocol && switchState.upstreamProtocol && (
            <span className="shrink-0 whitespace-nowrap rounded-full bg-jn-well px-2 py-0.5 font-mono text-[10.5px] font-semibold text-jn-text-2">
              {bridgeDirectionLabel(switchState.callerProtocol, switchState.upstreamProtocol)}
            </span>
          )}
          {activeRow.configPath && (
            <span className="min-w-0 truncate font-mono text-[11px] text-jn-text-3" title={activeRow.configPath}>
              {activeRow.configPath}
            </span>
          )}
          {latestVerTag && (
            <button
              type="button"
              disabled={updatingAgent === activeRow.agent}
              onClick={() => canUpdateActive && onUpdateAgent?.(activeRow.agent)}
              title={activeVersion?.update_note ? translateDynamic(activeVersion.update_note) : undefined}
              className="jn-interactive inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-full bg-jn-warning-soft px-2 py-0.5 font-mono text-[10px] font-semibold text-jn-warning-ink hover:opacity-85 disabled:opacity-50"
            >
              <span>{currentVerTag ? `${currentVerTag} → ${latestVerTag}` : latestVerTag}</span>
              <Icon name="external" size="xs" className="scale-90" />
            </button>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-3">
          <Presence>
            {justSynced && (
              <m.span
                key="direct-synced-flash"
                initial={{ opacity: 0, scale: 0.92 }}
                animate={{ opacity: 1, scale: 1 }}
                exit={{ opacity: 0, scale: 0.94 }}
                transition={{ duration: DURATION.pop, ease: EASE.standard }}
                className="inline-flex items-center gap-1 rounded-full bg-jn-primary-soft px-2 py-0.5 text-[11px] font-semibold text-jn-primary-ink"
              >
                <Icon name="check" size="xs" />
                <span>{t("已同步")}</span>
              </m.span>
            )}
          </Presence>

          {hasPreviewTarget && canWire && (
            <button
              type="button"
              onClick={onToggleDiff}
              className="inline-flex items-center gap-1 text-[12px] font-semibold text-jn-primary-ink hover:underline"
            >
              <Icon name="file" size="xs" />
              <span>{diffOpen ? t("收起 Diff") : t("查看 Diff")}</span>
            </button>
          )}
          {isDirectWired ? (
            <button
              type="button"
              disabled={allBusy}
              onClick={() => onUnwire(activeRow.agent)}
              className="text-[12px] font-semibold text-jn-danger hover:underline disabled:opacity-45"
            >
              {activeRow.wiring?.direct_kind === "auth" ? t("解除托管") : isBridgeMode ? t("断开单连接路由") : t("断开直连")}
            </button>
          ) : isRelayWired ? (
            <button
              type="button"
              onClick={onSwitchToRelay}
              className="text-[12px] font-semibold text-jn-text-2 hover:text-jn-text"
            >
              {t("去路由接入 ›")}
            </button>
          ) : null}
        </div>
      </div>

      {isOutdated && (
        <Banner
          tone="danger"
          action={
            <Button kind="danger" size="sm" icon="refresh" disabled={allBusy} onClick={onSyncDirect}>
              {t("同步最新配置")}
            </Button>
          }
        >
          {t("关联连接已变更，点击右侧按钮把最新密钥与端点写入 {name}", { name: activeRow.name })}
        </Banner>
      )}

      {isBridgeUnreachable && !isOutdated && (
        <Banner
          tone="danger"
          action={
            <Button kind="danger" size="sm" icon="refresh" disabled={allBusy} onClick={onSyncDirect}>
              {t("重启本地桥接")}
            </Button>
          }
        >
          {activeRow.wiring?.reason
            ? translateDynamic(activeRow.wiring.reason)
            : t("单连接本地桥接监听未运行，请重启监听或重新启用下方来源。")}
        </Banner>
      )}

      {isRelayWired && (
        <Banner tone="warning">
          {t("{name} 当前正使用模型路由转发；点下方任一来源的「启用」将自动先清理中转配置，再直连该来源。", { name: activeRow.name })}
        </Banner>
      )}

      {!canWire && (
        <Banner tone="info">
          {t("未在本机检测到 {name} 安装目录（{reason}），安装后点击右上角「重新检测」即可启用写入。", {
            name: activeRow.name,
            reason: activeRow.subtitle,
          })}
        </Banner>
      )}

      {activeRow.agent === "gemini" && !isDirectWired && geminiNotices.length > 0 && (
        <Banner tone="warning">
          {geminiNotices.map((n) => translateDynamic(n)).join(" · ")}
        </Banner>
      )}
    </>
  )
}
