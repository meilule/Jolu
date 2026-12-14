import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { SelectField } from "@/components/ui/SelectField"
import { translateDynamic, useI18n } from "@/i18n"
import { Icon } from "@/icons"
import {
  bridgeDirectionLabel,
  directModelOptions,
  isBridgeCandidate,
  isCatalogDirectAgent,
  isPreEnableModelMissing,
  protocolShortName,
  shouldShowPreEnableModelControl,
} from "@/lib/directSwitch"
import type { DirectCandidateDto } from "@/lib/directWiringApi"
import type { TierDraft } from "@/lib/tierModels"
import { cn } from "@/lib/utils"
import { DURATION, m, Presence, SPRING, TactileButton, useEffectiveReducedMotion } from "@/motion"
import { Button, Input } from "@/ui"
import { ClaudeDirectTiersSection } from "./ClaudeDirectTiersSection"

export interface DirectCandidateCardProps {
  agent: string
  candidate: DirectCandidateDto
  active: boolean
  canWire: boolean
  allBusy: boolean
  modelDraft: string
  onModelDraft: (model: string) => void
  editingModel: boolean
  onEditingModel: (editing: boolean) => void
  pendingModel?: string
  onPendingModel: (model: string) => void
  directSubagent: string
  onDirectSubagent: (model: string) => void
  directTiers: TierDraft
  onDirectTiers: (draft: TierDraft) => void
  longContext?: string
  onLongContext?: (value: string) => void
  effortLevel?: string
  onEffortLevel?: (value: string) => void
  onActivate: (candidate: DirectCandidateDto, explicitModel?: string | null) => void
  onEditProvider?: () => void
  draggable?: boolean
  dragging?: boolean
  dragOver?: boolean
  onDragStart?: () => void
  onDragOver?: () => void
  onDragEnd?: () => void
}

/**
 * M5-01 ~ M5-05 供应商直连卡片：
 * - 激活态：原生离线绿框 / 单连接桥接蓝框 + 紧贴底部的内联调优或桥接提示条；
 * - 动效：layout 弹簧升位与拖拽排序、按钮弹簧变形（启用 ↔ 使用中 / 桥接中）；
 * - 不兼容来源灰显并提供「编辑协议」直达入口。
 */
export function DirectCandidateCard({
  agent,
  candidate,
  active,
  canWire,
  allBusy,
  modelDraft,
  onModelDraft,
  editingModel,
  onEditingModel,
  pendingModel,
  onPendingModel,
  directSubagent,
  onDirectSubagent,
  directTiers,
  onDirectTiers,
  longContext,
  onLongContext,
  effortLevel,
  onEffortLevel,
  onActivate,
  onEditProvider,
  draggable = false,
  dragging = false,
  dragOver = false,
  onDragStart,
  onDragOver,
  onDragEnd,
}: DirectCandidateCardProps) {
  const { t } = useI18n()
  const reduced = useEffectiveReducedMotion()
  const isBridge = isBridgeCandidate(candidate)
  const subtitleParts = candidate.kind === "auth"
    ? [t("官方订阅"), candidate.masked, t("解除托管不登出")].filter(Boolean)
    : [candidate.base_url ?? t("官方默认端点"), candidate.masked].filter(Boolean)
  const preModel = pendingModel ?? (candidate.kind === "api" ? (candidate.default_model ?? candidate.models[0] ?? "") : "")
  const preModelMissing = isPreEnableModelMissing(agent, candidate, pendingModel)
  const activeModelInvalid = isCatalogDirectAgent(agent) && !modelDraft.trim()
  const protocolBadges = candidate.kind === "api" && candidate.supported_protocols?.length
    ? candidate.supported_protocols.map((p) => protocolShortName(p))
    : []

  const activeBorderClass = isBridge
    ? "border-[1.5px] border-jn-info bg-jn-surface shadow-[0_6px_20px_rgba(11,31,21,0.08)] dark:shadow-[0_8px_24px_rgba(0,0,0,0.42)]"
    : "border-[1.5px] border-jn-primary bg-jn-surface shadow-[0_6px_20px_rgba(11,31,21,0.08)] dark:shadow-[0_8px_24px_rgba(0,0,0,0.42)]"

  return (
    <m.div
      layout={reduced ? false : "position"}
      transition={reduced ? { duration: 0 } : SPRING.tactileSoft}
      animate={
        dragging && !reduced
          ? { scale: 1.012 }
          : { scale: 1 }
      }
      draggable={draggable && !active}
      onDragStart={() => { if (draggable && !active) onDragStart?.() }}
      onDragOver={(e) => {
        if (!draggable || active) return
        e.preventDefault()
        onDragOver?.()
      }}
      onDragEnd={() => { onDragEnd?.() }}
      data-direct-card={candidate.connection_id}
      className={cn(
        "flex flex-col overflow-hidden rounded-[16px] border transition-colors",
        active ? activeBorderClass : "border-jn-line bg-jn-surface hover:border-jn-mint-2",
        !candidate.compatible && "opacity-65",
        dragging && "z-10 shadow-[0_14px_34px_rgba(11,31,21,0.16)] dark:shadow-[0_16px_38px_rgba(0,0,0,0.55)]",
        dragOver && !dragging && !active && "border-jn-primary/70 bg-jn-primary-wash/30",
      )}
    >
      <div className="flex flex-wrap items-center gap-3 px-4 py-3.5 sm:flex-nowrap">
        <span
          aria-hidden
          className={cn(
            "hidden shrink-0 text-jn-text-3/55 sm:block",
            draggable && !active ? "cursor-grab active:cursor-grabbing hover:text-jn-text-2" : "opacity-40",
          )}
          title={draggable && !active ? t("按住拖动排序") : undefined}
        >
          <Icon name="drag" size="sm" />
        </span>

        <span className="grid size-8 shrink-0 place-items-center rounded-[10px] bg-jn-well">
          <PlatformLogo platform={candidate.platform} size={20} />
        </span>

        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="truncate text-[14px] font-bold text-jn-text">{candidate.name}</span>

            {active && (
              <span
                className={cn(
                  "rounded-full px-2 py-0.5 text-[10.5px] font-semibold",
                  isBridge ? "bg-jn-info-soft text-jn-info" : "bg-jn-primary-soft text-jn-primary-ink",
                )}
              >
                {isBridge ? t("当前桥接") : t("当前使用")}
              </span>
            )}

            {candidate.compatible && (
              <span
                className={cn(
                  "rounded-full px-2 py-0.5 text-[10.5px] font-semibold",
                  isBridge
                    ? "bg-jn-info-soft text-jn-info"
                    : "bg-jn-primary-soft/85 text-jn-primary-ink",
                )}
              >
                {isBridge ? t("单连接路由 · 协议转换（需保持 Jolu 运行）") : t("直连模式 · 离线可用")}
              </span>
            )}
            {isBridge && candidate.compatible && candidate.bridge_caller_protocol && candidate.bridge_upstream_protocol && (
              <span className="rounded-full bg-jn-well px-2 py-0.5 font-mono text-[10px] font-semibold text-jn-text-2">
                {bridgeDirectionLabel(candidate.bridge_caller_protocol, candidate.bridge_upstream_protocol)}
              </span>
            )}
            {!candidate.compatible && (
              <span className="rounded-full bg-jn-warning-soft px-2 py-0.5 text-[10.5px] font-semibold text-jn-warning-ink">
                {candidate.kind === "auth" ? t("官方订阅") : protocolShortName(candidate.protocol)}
              </span>
            )}
          </div>

          <span className="truncate font-mono text-[11.5px] text-jn-text-3" title={subtitleParts.join(" · ")}>
            {candidate.compatible
              ? subtitleParts.join("  ·  ")
              : translateDynamic(candidate.reason ?? candidate.bridge_reason ?? t("当前不可用"))}
          </span>

          {candidate.compatible && (protocolBadges.length > 0 || (isBridge && !active)) && (
            <div className="flex flex-wrap items-center gap-1.5 pt-0.5 text-[10.5px]">
              {protocolBadges.map((label) => (
                <span key={label} className="rounded-[6px] bg-jn-well px-1.5 py-0.5 font-mono text-[9.5px] font-medium text-jn-text-2">
                  {label}
                </span>
              ))}
              {isBridge && !active && (
                <span className="text-jn-text-3">
                  {t("若中转支持原生协议，编辑勾选后可离线直连")}
                </span>
              )}
            </div>
          )}
        </div>

        {/* 右侧：模型选择 / 元信息 + 启用状态钮 */}
        <div className="flex shrink-0 items-center gap-2.5">
          {active && candidate.kind === "api" ? (
            candidate.models.length > 0 ? (
              <SelectField
                variant="default"
                width="md"
                searchable={candidate.models.length > 6}
                label={t("默认模型（可选）")}
                placeholder={candidate.default_model || t("工具默认模型")}
                value={modelDraft}
                disabled={allBusy}
                onValueChange={(nextModel) => {
                  onModelDraft(nextModel)
                  onActivate(candidate, nextModel)
                }}
                options={directModelOptions(agent, candidate.models, t("工具默认模型"), modelDraft)}
                className={cn(
                  "h-8 rounded-[10px] border font-mono text-[11.5px]",
                  isBridge
                    ? "border-jn-info bg-jn-info-soft/50 text-jn-info dark:bg-jn-well dark:text-jn-text"
                    : "border-jn-primary bg-jn-primary-wash/60 text-jn-primary-ink dark:bg-jn-well dark:text-jn-text",
                )}
              />
            ) : editingModel ? (
              <div className="flex items-center gap-1.5">
                <Input
                  value={modelDraft}
                  disabled={allBusy}
                  onChange={(e) => onModelDraft(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      if (activeModelInvalid) return
                      onEditingModel(false)
                      onActivate(candidate, modelDraft)
                    } else if (e.key === "Escape") {
                      onEditingModel(false)
                    }
                  }}
                  placeholder={isCatalogDirectAgent(agent) ? t("输入模型 ID（必填）") : t("留空则由工具默认")}
                  className="h-8 w-[160px] font-mono text-[11px]"
                />
                <Button
                  kind="soft"
                  size="sm"
                  disabled={allBusy || activeModelInvalid}
                  title={activeModelInvalid ? t("请先输入至少一个模型 ID") : undefined}
                  onClick={() => {
                    onEditingModel(false)
                    onActivate(candidate, modelDraft)
                  }}
                >
                  {t("应用")}
                </Button>
              </div>
            ) : (
              <button
                type="button"
                onClick={() => onEditingModel(true)}
                title={t("点击修改写入工具的默认模型")}
                className={cn(
                  "jn-interactive inline-flex h-8 items-center gap-1.5 rounded-[10px] border px-2.5 font-mono text-[11.5px] font-semibold",
                  isBridge
                    ? "border-jn-info bg-jn-info-soft/50 text-jn-info hover:bg-jn-info-soft dark:bg-jn-well dark:text-jn-text"
                    : "border-jn-primary bg-jn-primary-wash/60 text-jn-primary-ink hover:bg-jn-primary-wash dark:bg-jn-well dark:text-jn-text",
                )}
              >
                <span className="max-w-[150px] truncate">{modelDraft || t("工具默认模型")}</span>
                <Icon name="edit" size="xs" />
              </button>
            )
          ) : shouldShowPreEnableModelControl(agent, candidate) ? (
            candidate.models.length > 0 ? (
              <SelectField
                variant="default"
                width="md"
                searchable={candidate.models.length > 6}
                label={t("默认模型（可选）")}
                placeholder={candidate.default_model || t("工具默认模型")}
                value={preModel}
                disabled={allBusy}
                onValueChange={onPendingModel}
                options={directModelOptions(agent, candidate.models, t("工具默认模型"), preModel)}
                className="h-8 rounded-[9px] border border-jn-line bg-jn-well font-mono text-[11px]"
              />
            ) : (
              <Input
                value={preModel}
                disabled={allBusy}
                onChange={(e) => onPendingModel(e.target.value)}
                placeholder={isCatalogDirectAgent(agent) ? t("输入模型 ID（必填）") : t("留空则由工具默认")}
                className="h-8 w-[160px] font-mono text-[11px]"
              />
            )
          ) : (
            <span className="hidden rounded-[9px] bg-jn-well px-2.5 py-1.5 font-mono text-[11px] font-medium text-jn-text-2 sm:inline-flex">
              {candidate.kind === "auth"
                ? t("官方账号")
                : candidate.default_model
                  ? candidate.default_model
                  : candidate.models.length > 0
                    ? t("{count} 个模型", { count: candidate.models.length })
                    : "API Key"}
            </span>
          )}

          <Presence mode="popLayout" initial={false}>
            {active ? (
              <m.span
                key="active-pill"
                initial={reduced ? { opacity: 0 } : { opacity: 0, scale: 0.92 }}
                animate={{ opacity: 1, scale: 1 }}
                exit={reduced ? { opacity: 0 } : { opacity: 0, scale: 0.92 }}
                transition={reduced ? { duration: DURATION.feedback } : SPRING.tactile}
                className={cn(
                  "inline-flex h-8 min-w-[84px] items-center justify-center gap-1 rounded-[11px] px-3 text-[12px] font-semibold text-jn-on-primary",
                  isBridge ? "bg-jn-info" : "bg-jn-primary",
                )}
              >
                <Icon name="check" size="xs" />
                {isBridge ? t("桥接中") : t("使用中")}
              </m.span>
            ) : (
              <div key="idle-actions" className="flex items-center gap-1.5">
                {!candidate.compatible && onEditProvider && (
                  <button
                    type="button"
                    onClick={onEditProvider}
                    className="jn-interactive inline-flex h-8 items-center gap-0.5 rounded-[10px] px-2 text-[11.5px] font-semibold text-jn-primary-ink hover:bg-jn-primary-wash/60"
                  >
                    <span>{t("编辑协议")}</span>
                  </button>
                )}
                <TactileButton
                  type="button"
                  variant="button"
                  disabled={allBusy || !candidate.compatible || !canWire || preModelMissing}
                  title={preModelMissing ? t("请先输入至少一个模型 ID") : undefined}
                  onClick={() => onActivate(candidate, candidate.kind === "api" ? preModel : undefined)}
                  className="inline-flex h-8 min-w-[84px] items-center justify-center rounded-[11px] border border-jn-line bg-jn-well px-3 text-[12px] font-semibold text-jn-text hover:border-jn-primary hover:bg-jn-primary-wash hover:text-jn-primary-ink disabled:cursor-not-allowed disabled:opacity-45"
                >
                  {candidate.compatible ? t("启用") : t("不兼容")}
                </TactileButton>
              </div>
            )}
          </Presence>
        </div>
      </div>

      {/* 激活态单连接桥接提示细条（M5-05） */}
      {active && isBridge && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-jn-line/80 bg-jn-info-soft/70 px-4 py-2 text-[11px] text-jn-text-2 sm:pl-11 dark:bg-jn-well/85">
          <span>{t("若中转支持原生协议，编辑勾选后可离线直连")}</span>
          {onEditProvider && (
            <button
              type="button"
              onClick={onEditProvider}
              className="inline-flex items-center gap-0.5 font-semibold text-jn-info hover:underline"
            >
              <span>{t("编辑协议")}</span>
              <Icon name="external" size="xs" />
            </button>
          )}
        </div>
      )}

      {/* Claude Code 激活态内联档位与调优条（M5-01 / M5-03 / M5-04） */}
      {agent === "claude-code" && active && candidate.kind === "api" && (
        <ClaudeDirectTiersSection
          models={candidate.models}
          mainModel={modelDraft}
          subagent={directSubagent}
          onSubagent={onDirectSubagent}
          draft={directTiers}
          onDraft={onDirectTiers}
          longContext={longContext}
          onLongContext={onLongContext}
          effortLevel={effortLevel}
          onEffortLevel={onEffortLevel}
          busy={allBusy}
          onApply={() => onActivate(candidate, modelDraft)}
        />
      )}
    </m.div>
  )
}
