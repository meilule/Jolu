import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { translateDynamic, useI18n } from "@/i18n"
import { Icon } from "@/icons"
import { isTauri } from "@/lib/api"
import { canDirectWireRow, type AgentRow } from "@/lib/agentPage"
import {
  deriveDirectSwitchState,
  normalizeDirectTierDraft,
  resolveCandidateModelDraft,
  sameDirectTargetConfig,
  sortDirectCandidates,
} from "@/lib/directSwitch"
import { directWiringApi, loadDirectPreflightNotices, type DirectAgentSnapshot, type DirectCandidateDto } from "@/lib/directWiringApi"
import type { GatewayStatusDto, WiringPreviewDto } from "@/lib/gatewayApi"
import type { AgentVersionRow } from "@/lib/settingsApi"
import { emptyTierDraft, tierDraftFrom, tierModelsFrom, type TierDraft } from "@/lib/tierModels"
import { cn } from "@/lib/utils"
import { Presence } from "@/motion"
import { ConfirmDialog } from "@/ui"
import { DirectCandidateCard } from "./DirectCandidateCard"
import { DirectDiffDrawer } from "./DirectDiffDrawer"
import { DirectEmptyState } from "./DirectEmptyState"
import { DirectIconDock } from "./DirectIconDock"
import { DirectStageHeader } from "./DirectStageHeader"
import { useDirectCandidates } from "./useDirectCandidates"

export interface DirectSwitchStageProps {
  rows: AgentRow[]
  versions?: AgentVersionRow[]
  updatingAgent?: string | null
  onUpdateAgent?: (agent: string) => void
  longContext?: string
  onLongContext?: (value: string) => void
  effortLevel?: string
  onEffortLevel?: (value: string) => void
  activeAgent: string
  onSelectAgent: (agent: string) => void
  prefetchedSnapshots?: Record<string, DirectAgentSnapshot> | null
  status: GatewayStatusDto | null
  busy: boolean
  run: (work: () => Promise<unknown>, ok?: string, rethrow?: boolean) => Promise<boolean>
  onUnwire: (agent: string) => void
  onOpenProviders: () => void
  onSwitchToRelay: () => void
}

function orderStorageKey(agent: string): string {
  return `jolu:direct:order:${agent}`
}

function readCandidateOrder(agent: string): string[] {
  try {
    const raw = localStorage.getItem(orderStorageKey(agent))
    const parsed: unknown = raw ? JSON.parse(raw) : []
    return Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === "string") : []
  } catch {
    return []
  }
}

function writeCandidateOrder(agent: string, ids: string[]) {
  try {
    localStorage.setItem(orderStorageKey(agent), JSON.stringify(ids))
  } catch {
    // 仅本机排序偏好，失败不影响直连切换
  }
}

/**
 * M5 定稿「直连切换」工作台（方案 A）：
 * - 统一居中 904px 主脊线：顶部内凹滑轨弹性白胶囊 Dock + 状态/版本/Diff 行 + 可拖拽重排供应商栈；
 * - 激活卡内置可原地展开的四档与调优条（Collapse）或单连接桥接提示条；
 * - 点击「查看 Diff」在右侧平滑滑出脱敏配置抽屉，不遮挡左侧卡片列。
 */
export function DirectSwitchStage({
  rows,
  versions = [],
  updatingAgent = null,
  onUpdateAgent,
  longContext,
  onLongContext,
  effortLevel,
  onEffortLevel,
  activeAgent,
  onSelectAgent,
  prefetchedSnapshots = null,
  status,
  busy,
  run,
  onUnwire,
  onOpenProviders,
  onSwitchToRelay,
}: DirectSwitchStageProps) {
  const { t } = useI18n()
  const directRows = useMemo(() => rows.filter((row) => row.supportsDirect), [rows])
  const activeRow = useMemo(
    () => directRows.find((row) => row.agent === activeAgent) ?? directRows[0] ?? null,
    [directRows, activeAgent],
  )

  const [modelDraft, setModelDraft] = useState("")
  const [directSubagent, setDirectSubagent] = useState("")
  const [directTiers, setDirectTiers] = useState<TierDraft>(emptyTierDraft)
  const [pendingModels, setPendingModels] = useState<Record<string, string>>({})
  const [editingModel, setEditingModel] = useState(false)
  const [diffOpen, setDiffOpen] = useState(false)
  const [preview, setPreview] = useState<WiringPreviewDto | null>(null)
  const [previewError, setPreviewError] = useState<string | null>(null)
  const [preflightBusy, setPreflightBusy] = useState(false)
  const [preflightConfirm, setPreflightConfirm] = useState<{ title: string; description: string; onConfirm: () => void } | null>(null)
  const [geminiNotices, setGeminiNotices] = useState<string[]>([])
  const [justSynced, setJustSynced] = useState(false)
  const [customOrder, setCustomOrder] = useState<string[]>([])
  const [draggingId, setDraggingId] = useState<string | null>(null)
  const [dragOverId, setDragOverId] = useState<string | null>(null)
  const preflightLock = useRef(false)
  const syncedTimerRef = useRef<number | null>(null)

  const targetAgent = activeRow?.agent ?? null
  const targetAgentRef = useRef<string | null>(targetAgent)
  targetAgentRef.current = targetAgent
  const switchState = useMemo(
    () => deriveDirectSwitchState(targetAgent ?? "", activeRow?.wiring, status),
    [targetAgent, activeRow?.wiring, status],
  )
  const currentDirectConnId = activeRow?.wiring?.is_direct_wired ? activeRow.wiring.direct_connection_id ?? "" : ""
  const isDirectWired = Boolean(activeRow?.wiring?.is_direct_wired)
  const isRelayWired = Boolean(activeRow?.wiring?.is_relay_wired)
  const isOutdated = activeRow?.wiring?.drift === "credential_outdated"
  const isBridgeUnreachable = switchState.mode === "direct_bridge" && activeRow?.wiring?.drift === "unreachable"
  const canWire = activeRow ? canDirectWireRow(activeRow) : false
  const allBusy = busy || preflightBusy

  const activeVersion = useMemo(
    () => (targetAgent ? versions.find((entry) => entry.agent === targetAgent && entry.found) ?? null : null),
    [versions, targetAgent],
  )

  const flashSynced = useCallback(() => {
    setJustSynced(true)
    if (syncedTimerRef.current) window.clearTimeout(syncedTimerRef.current)
    syncedTimerRef.current = window.setTimeout(() => setJustSynced(false), 1800)
  }, [])

  useEffect(() => () => {
    if (syncedTimerRef.current) window.clearTimeout(syncedTimerRef.current)
  }, [])

  useEffect(() => {
    setEditingModel(false)
    setDiffOpen(false)
    setPendingModels({})
    setPreflightConfirm(null)
    setDraggingId(null)
    setDragOverId(null)
    setCustomOrder(targetAgent ? readCandidateOrder(targetAgent) : [])
  }, [targetAgent])

  useEffect(() => {
    if (!isTauri || targetAgent !== "gemini" || isDirectWired) {
      setGeminiNotices([])
      return
    }
    let alive = true
    void loadDirectPreflightNotices("gemini").then((list) => {
      if (alive) setGeminiNotices(list)
    })
    return () => { alive = false }
  }, [targetAgent, isDirectWired])

  const {
    candidates,
    applied,
    isInitialLoading,
    showSpinner,
    prefetchSingleAgent,
  } = useDirectCandidates({
    directRows,
    targetAgent,
    activeRow,
    currentDirectConnId,
    status,
    prefetchedSnapshots,
  })

  const activeCandidate = useMemo(
    () => candidates.find((c) => c.connection_id === currentDirectConnId) ?? null,
    [candidates, currentDirectConnId],
  )

  const appliedHydrationKey = applied
    ? JSON.stringify([
        applied.direct_connection_id ?? null,
        applied.model ?? null,
        applied.subagent_model ?? null,
        applied.tiers?.opus ?? null,
        applied.tiers?.sonnet ?? null,
        applied.tiers?.haiku ?? null,
        applied.tiers?.fable ?? null,
        applied.tiers?.autoMode ?? null,
      ])
    : ""

  useEffect(() => {
    if (!activeCandidate) {
      setModelDraft("")
      setDirectSubagent("")
      setDirectTiers(emptyTierDraft())
      return
    }
    if (applied && applied.direct_connection_id === activeCandidate.connection_id) {
      setModelDraft(applied.model ?? activeCandidate.default_model ?? "")
      setDirectSubagent(applied.subagent_model ?? "")
      setDirectTiers(tierDraftFrom(applied.tiers, applied.subagent_model))
      return
    }
    setModelDraft(activeCandidate.default_model ?? "")
    setDirectSubagent("")
    setDirectTiers(emptyTierDraft())
  }, [activeCandidate?.connection_id, activeCandidate?.default_model, appliedHydrationKey])

  const previewTarget = useMemo(() => {
    if (activeCandidate?.compatible) return activeCandidate
    return candidates.find((c) => c.compatible) ?? null
  }, [activeCandidate, candidates])

  useEffect(() => {
    if (!isTauri || !diffOpen || !targetAgent || !activeRow || !canWire || !previewTarget) {
      setPreview(null)
      setPreviewError(null)
      return
    }
    let alive = true
    setPreviewError(null)
    const isTargetActive = isDirectWired && previewTarget.connection_id === currentDirectConnId
    const rawModel = previewTarget.kind === "api"
      ? (isTargetActive
        ? modelDraft.trim() || null
        : resolveCandidateModelDraft(targetAgent, previewTarget, pendingModels[previewTarget.connection_id]).trim() || null)
      : null
    const isClaudeTarget = targetAgent === "claude-code" && previewTarget.kind === "api" && isTargetActive
    const subagentArg = isClaudeTarget && rawModel ? (directSubagent.trim() || null) : null
    const tiersArg = isClaudeTarget && rawModel
      ? tierModelsFrom(normalizeDirectTierDraft(directTiers), rawModel, directSubagent.trim())
      : null
    const isSame = isTargetActive
      && sameDirectTargetConfig(previewTarget.connection_id, applied?.direct_connection_id, rawModel, subagentArg, tiersArg, applied)
    directWiringApi
      .previewDirect(targetAgent, previewTarget.connection_id, isSame ? null : rawModel, isSame ? null : subagentArg, isSame ? null : tiersArg)
      .then((value) => { if (alive) setPreview(value) })
      .catch((error) => { if (alive) { setPreview(null); setPreviewError(String(error)) } })
    return () => { alive = false }
  }, [diffOpen, targetAgent, activeRow, canWire, previewTarget, isDirectWired, currentDirectConnId, modelDraft, pendingModels, directSubagent, directTiers, applied])

  const sortedCandidates = useMemo(() => {
    const base = sortDirectCandidates(candidates, currentDirectConnId)
    if (customOrder.length === 0) return base
    const rank = new Map(customOrder.map((id, idx) => [id, idx]))
    const activeItems = base.filter((c) => c.connection_id === currentDirectConnId)
    const compatibleIdle = base.filter((c) => c.connection_id !== currentDirectConnId && c.compatible)
    const incompatible = base.filter((c) => c.connection_id !== currentDirectConnId && !c.compatible)
    compatibleIdle.sort((a, b) => {
      const ra = rank.get(a.connection_id)
      const rb = rank.get(b.connection_id)
      if (ra !== undefined && rb !== undefined) return ra - rb
      if (ra !== undefined) return -1
      if (rb !== undefined) return 1
      return 0
    })
    return [...activeItems, ...compatibleIdle, ...incompatible]
  }, [candidates, currentDirectConnId, customOrder])

  const compatibleCandidates = useMemo(() => sortedCandidates.filter((c) => c.compatible), [sortedCandidates])
  const incompatibleCandidates = useMemo(() => sortedCandidates.filter((c) => !c.compatible), [sortedCandidates])

  const handleReorderOver = useCallback(
    (overId: string) => {
      if (!targetAgent || !draggingId || draggingId === overId) return
      setDragOverId(overId)
      const idleIds = sortedCandidates
        .filter((c) => c.connection_id !== currentDirectConnId && c.compatible)
        .map((c) => c.connection_id)
      const from = idleIds.indexOf(draggingId)
      const to = idleIds.indexOf(overId)
      if (from < 0 || to < 0 || from === to) return
      const next = [...idleIds]
      const [moved] = next.splice(from, 1)
      next.splice(to, 0, moved)
      setCustomOrder(next)
      writeCandidateOrder(targetAgent, next)
    },
    [targetAgent, draggingId, sortedCandidates, currentDirectConnId],
  )

  const handleActivate = useCallback(
    (candidate: DirectCandidateDto, explicitModel?: string | null) => {
      if (!activeRow || !candidate.compatible || busy || preflightLock.current) return
      const modelArg = candidate.kind === "api"
        ? (explicitModel !== undefined ? (explicitModel?.trim() || null) : (candidate.default_model ?? candidate.models[0] ?? null))
        : null
      const isCurrentClaude = activeRow.agent === "claude-code"
        && candidate.kind === "api"
        && candidate.connection_id === currentDirectConnId
      const subagentArg = isCurrentClaude && modelArg ? (directSubagent.trim() || null) : null
      const tiersArg = isCurrentClaude && modelArg
        ? tierModelsFrom(normalizeDirectTierDraft(directTiers), modelArg, directSubagent.trim())
        : null
      const executeActivate = () => {
        void run(
          () => directWiringApi.setDirect(activeRow.agent, candidate.connection_id, modelArg, subagentArg, tiersArg),
          t("已将 {name} 直连到 {source}", { name: activeRow.name, source: candidate.name }),
        ).then((ok) => { if (ok) flashSynced() })
      }
      if (activeRow.agent !== "gemini") {
        executeActivate()
        return
      }
      const requestedAgent = activeRow.agent
      preflightLock.current = true
      setPreflightBusy(true)
      void loadDirectPreflightNotices(requestedAgent).then((notices) => {
        preflightLock.current = false
        setPreflightBusy(false)
        if (targetAgentRef.current !== requestedAgent) return
        if (notices.length > 0) {
          setPreflightConfirm({
            title: t("接入 {name} 前请确认", { name: activeRow.name }),
            description: notices.map((n) => translateDynamic(n)).join("\n"),
            onConfirm: executeActivate,
          })
        } else {
          executeActivate()
        }
      })
    },
    [activeRow, busy, currentDirectConnId, directSubagent, directTiers, run, t, flashSynced],
  )

  const handleSyncDirect = useCallback(() => {
    if (!activeRow || !currentDirectConnId) return
    const isAuth = activeRow.wiring?.direct_kind === "auth"
    const modelArg = isAuth ? null : (modelDraft.trim() || applied?.model || null)
    const isClaudeSync = activeRow.agent === "claude-code" && !isAuth && Boolean(modelArg)
    const subagentArg = isClaudeSync ? (directSubagent.trim() || null) : null
    const tiersArg = isClaudeSync && modelArg
      ? tierModelsFrom(normalizeDirectTierDraft(directTiers), modelArg, directSubagent.trim())
      : null
    void run(
      () => directWiringApi.setDirect(activeRow.agent, currentDirectConnId, modelArg, subagentArg, tiersArg),
      t("已同步 {name} 直连配置", { name: activeRow.name }),
    ).then((ok) => { if (ok) flashSynced() })
  }, [activeRow, currentDirectConnId, modelDraft, applied?.model, directSubagent, directTiers, run, t, flashSynced])

  if (!activeRow) {
    return (
      <div className="flex flex-1 items-center justify-center text-[12px] text-jn-text-3">
        {t("正在加载支持直连的 Agent 工具…")}
      </div>
    )
  }

  const isEmptyCompatible = !isInitialLoading && compatibleCandidates.length === 0

  return (
    <div
      style={{ scrollbarGutter: "stable" }}
      className="flex min-h-0 min-w-0 flex-1 flex-col items-center overflow-y-auto px-4 pt-9 pb-6 [&>*]:shrink-0"
    >
      <div
        className={cn(
          "flex w-full flex-col items-center gap-4 transition-[max-width] duration-200",
          diffOpen ? "max-w-[1080px]" : "max-w-[904px]",
        )}
      >
        <div className={cn("flex w-full flex-col gap-4 lg:flex-row lg:items-start", !diffOpen && "items-center")}>
          <div className={cn("flex min-w-0 flex-1 flex-col items-center gap-3.5", diffOpen ? "w-full" : "w-full max-w-[904px]")}>
            <DirectIconDock
              rows={directRows}
              activeAgent={activeRow.agent}
              onSelect={onSelectAgent}
              onHoverAgent={prefetchSingleAgent}
            />

            <div className="flex min-h-[280px] w-full flex-col gap-3">
              <DirectStageHeader
                activeRow={activeRow}
                switchState={switchState}
                activeVersion={activeVersion}
                updatingAgent={updatingAgent}
                onUpdateAgent={onUpdateAgent}
                canWire={canWire}
                allBusy={allBusy}
                isDirectWired={isDirectWired}
                isRelayWired={isRelayWired}
                isOutdated={isOutdated}
                isBridgeUnreachable={isBridgeUnreachable}
                hasPreviewTarget={Boolean(previewTarget)}
                diffOpen={diffOpen}
                onToggleDiff={() => setDiffOpen((open) => !open)}
                justSynced={justSynced}
                geminiNotices={geminiNotices}
                onSyncDirect={handleSyncDirect}
                onUnwire={onUnwire}
                onSwitchToRelay={onSwitchToRelay}
              />

              {isInitialLoading ? (
                <div className="flex min-h-[200px] items-center justify-center gap-2 rounded-[16px] border border-jn-line bg-jn-surface py-12 text-[12px] text-jn-text-3">
                  {showSpinner && (
                    <>
                      <Icon name="loading" size="sm" className="animate-spin" />
                      <span>{t("正在加载可用直连来源…")}</span>
                    </>
                  )}
                </div>
              ) : isEmptyCompatible ? (
                <DirectEmptyState
                  activeRow={activeRow}
                  incompatibleCandidates={incompatibleCandidates}
                  canWire={canWire}
                  allBusy={allBusy}
                  modelDraft={modelDraft}
                  onModelDraft={setModelDraft}
                  editingModel={editingModel}
                  onEditingModel={setEditingModel}
                  pendingModels={pendingModels}
                  onPendingModel={(id, value) => setPendingModels((prev) => ({ ...prev, [id]: value }))}
                  directSubagent={directSubagent}
                  onDirectSubagent={setDirectSubagent}
                  directTiers={directTiers}
                  onDirectTiers={setDirectTiers}
                  onActivate={handleActivate}
                  onOpenProviders={onOpenProviders}
                  onSwitchToRelay={onSwitchToRelay}
                />
              ) : (
                <>
                  <div className="flex flex-col gap-2.5" data-direct-candidates>
                    {sortedCandidates.map((candidate) => {
                      const isRowActive = candidate.connection_id === currentDirectConnId
                      const canDrag = !isRowActive && candidate.compatible && compatibleCandidates.length > 1
                      return (
                        <DirectCandidateCard
                          key={`${activeRow.agent}:${candidate.connection_id}`}
                          agent={activeRow.agent}
                          candidate={candidate}
                          active={isRowActive}
                          canWire={canWire}
                          allBusy={allBusy}
                          modelDraft={modelDraft}
                          onModelDraft={setModelDraft}
                          editingModel={editingModel}
                          onEditingModel={setEditingModel}
                          pendingModel={pendingModels[candidate.connection_id]}
                          onPendingModel={(value) => setPendingModels((prev) => ({ ...prev, [candidate.connection_id]: value }))}
                          directSubagent={directSubagent}
                          onDirectSubagent={setDirectSubagent}
                          directTiers={directTiers}
                          onDirectTiers={setDirectTiers}
                          longContext={longContext}
                          onLongContext={onLongContext}
                          effortLevel={effortLevel}
                          onEffortLevel={onEffortLevel}
                          onActivate={handleActivate}
                          onEditProvider={onOpenProviders}
                          draggable={canDrag}
                          dragging={draggingId === candidate.connection_id}
                          dragOver={dragOverId === candidate.connection_id}
                          onDragStart={() => setDraggingId(candidate.connection_id)}
                          onDragOver={() => handleReorderOver(candidate.connection_id)}
                          onDragEnd={() => { setDraggingId(null); setDragOverId(null) }}
                        />
                      )
                    })}
                  </div>

                  <button
                    type="button"
                    onClick={onOpenProviders}
                    className="jn-interactive flex h-[46px] w-full items-center justify-center gap-2 rounded-[14px] border border-dashed border-jn-line bg-jn-surface/75 text-[12.5px] font-semibold text-jn-primary-ink hover:border-jn-primary hover:bg-jn-primary-wash/45"
                  >
                    <Icon name="add" size="sm" />
                    <span>{t("添加新的 {name} 直连供应商（API Key / 官方订阅）", { name: activeRow.name })}</span>
                  </button>
                </>
              )}
            </div>
          </div>

          <Presence>
            {diffOpen && (
              <DirectDiffDrawer
                agentName={activeRow.name}
                configPath={activeRow.configPath ?? null}
                preview={preview}
                previewError={previewError}
                onClose={() => setDiffOpen(false)}
              />
            )}
          </Presence>
        </div>
      </div>

      {preflightConfirm && (
        <ConfirmDialog
          open
          onOpenChange={(open) => { if (!open) setPreflightConfirm(null) }}
          title={preflightConfirm.title}
          description={preflightConfirm.description}
          confirmText={t("仍然接入")}
          loading={busy}
          onConfirm={() => {
            const confirmWork = preflightConfirm.onConfirm
            setPreflightConfirm(null)
            confirmWork()
          }}
        />
      )}
    </div>
  )
}
