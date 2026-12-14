import { useI18n } from "@/i18n"
import type { AgentRow } from "@/lib/agentPage"
import type { DirectCandidateDto } from "@/lib/directWiringApi"
import type { TierDraft } from "@/lib/tierModels"
import { Button } from "@/ui"
import { AgentBadge } from "./AgentBadge"
import { DirectCandidateCard } from "./DirectCandidateCard"

export interface DirectEmptyStateProps {
  activeRow: AgentRow
  incompatibleCandidates: DirectCandidateDto[]
  canWire: boolean
  allBusy: boolean
  modelDraft: string
  onModelDraft: (model: string) => void
  editingModel: boolean
  onEditingModel: (editing: boolean) => void
  pendingModels: Record<string, string>
  onPendingModel: (connId: string, model: string) => void
  directSubagent: string
  onDirectSubagent: (model: string) => void
  directTiers: TierDraft
  onDirectTiers: (draft: TierDraft) => void
  onActivate: (candidate: DirectCandidateDto, explicitModel?: string | null) => void
  onOpenProviders: () => void
  onSwitchToRelay: () => void
}

/** M5-06 未接入空态与已有不兼容供应商协议勾选引导。 */
export function DirectEmptyState({
  activeRow,
  incompatibleCandidates,
  canWire,
  allBusy,
  modelDraft,
  onModelDraft,
  editingModel,
  onEditingModel,
  pendingModels,
  onPendingModel,
  directSubagent,
  onDirectSubagent,
  directTiers,
  onDirectTiers,
  onActivate,
  onOpenProviders,
  onSwitchToRelay,
}: DirectEmptyStateProps) {
  const { t } = useI18n()

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-col items-center gap-3 rounded-[18px] border border-jn-line bg-jn-surface px-6 py-9 text-center">
        <span className="grid size-12 place-items-center rounded-[15px] border border-jn-line bg-jn-well">
          <AgentBadge agent={activeRow.agent} name={activeRow.name} size={30} bare />
        </span>
        <div className="flex flex-col gap-1">
          <span className="text-[15px] font-bold text-jn-text">
            {t("还没有可用于 {name} 的直连来源", { name: activeRow.name })}
          </span>
          <span className="max-w-[500px] text-[12px] leading-relaxed text-jn-text-2">
            {t("支持原生协议离线直连，也支持通过本地单连接路由进行协议转换；请先在「供应商」页添加 API Key 或官方订阅连接。")}
          </span>
        </div>
        <div className="flex flex-wrap items-center justify-center gap-2.5 pt-1">
          <Button kind="primary" size="sm" icon="add" onClick={onOpenProviders}>
            {t("去添加连接")}
          </Button>
          <Button kind="ghost" size="sm" onClick={onSwitchToRelay}>
            {t("改用模型池路由")}
          </Button>
        </div>
      </div>

      {incompatibleCandidates.length > 0 && (
        <div className="flex flex-col gap-2.5 pt-1">
          <div className="flex items-center justify-between px-0.5">
            <span className="text-[12px] font-semibold text-jn-text-2">
              {t("已有其他供应商（编辑勾选兼容协议后即可直连）")}
            </span>
            <span className="font-mono text-[11px] text-jn-text-3">
              {t("{count} 个现有连接", { count: incompatibleCandidates.length })}
            </span>
          </div>
          <div className="flex flex-col gap-2.5" data-direct-candidates>
            {incompatibleCandidates.map((candidate) => (
              <DirectCandidateCard
                key={`${activeRow.agent}:${candidate.connection_id}`}
                agent={activeRow.agent}
                candidate={candidate}
                active={false}
                canWire={canWire}
                allBusy={allBusy}
                modelDraft={modelDraft}
                onModelDraft={onModelDraft}
                editingModel={editingModel}
                onEditingModel={onEditingModel}
                pendingModel={pendingModels[candidate.connection_id]}
                onPendingModel={(value) => onPendingModel(candidate.connection_id, value)}
                directSubagent={directSubagent}
                onDirectSubagent={onDirectSubagent}
                directTiers={directTiers}
                onDirectTiers={onDirectTiers}
                onActivate={onActivate}
                onEditProvider={onOpenProviders}
              />
            ))}
          </div>
        </div>
      )}
    </div>
  )
}
