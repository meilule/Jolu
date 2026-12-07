import { useEffect, useMemo, useState } from "react"
import { mcpApi, type McpImportCandidateDto, type McpImportPreviewDto } from "@/lib/mcpApi"
import { mcpAgentLabel, projectShortName, suggestEnvVarName } from "@/lib/mcpManager"
import { useToast } from "@/components/ui/Toast"
import { Icon } from "@/icons"
import { Button, Checkbox, Dialog, Input, StatusPill } from "@/ui"

interface CandidateSelection {
  checked: boolean
  targetName: string
  convertSecrets: boolean
}

/**
 * 从本机导入 MCP 弹窗（M-03）：只读扫描各已验证 Agent 的全局与项目配置，
 * 清晰区分「新增 / 自动合并 / 需手动处理（冲突或含明文）」，导入不修改原文件。
 */
export function McpImportDialog({
  open,
  onClose,
  onImported,
}: {
  open: boolean
  onClose: () => void
  onImported: () => void
}) {
  const toast = useToast()
  const [preview, setPreview] = useState<McpImportPreviewDto | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [importing, setImporting] = useState(false)
  const [selections, setSelections] = useState<Record<string, CandidateSelection>>({})

  useEffect(() => {
    if (!open) return
    let stale = false
    setLoading(true)
    setError(null)
    mcpApi
      .importScan()
      .then((res) => {
        if (stale) return
        setPreview(res)
        const init: Record<string, CandidateSelection> = {}
        for (const c of res.candidates) {
          const autoCheck = c.status === "new" || c.status === "merged"
          const suffix = c.sources[0]?.agent ? `-${c.sources[0].agent}` : ""
          init[c.id] = {
            checked: autoCheck,
            targetName: c.status === "conflict" ? `${c.name}${suffix}` : c.name,
            convertSecrets: false,
          }
        }
        setSelections(init)
      })
      .catch((err: unknown) => {
        if (!stale) setError(err instanceof Error ? err.message : String(err))
      })
      .finally(() => {
        if (!stale) setLoading(false)
      })
    return () => {
      stale = true
    }
  }, [open])

  const candidates = preview?.candidates ?? []

  const selectedCount = useMemo(
    () => candidates.filter((c) => selections[c.id]?.checked).length,
    [candidates, selections],
  )
  const skippedCount = candidates.length - selectedCount

  const updateSelection = (id: string, patch: Partial<CandidateSelection>) => {
    setSelections((prev) => ({
      ...prev,
      [id]: { ...(prev[id] ?? { checked: false, targetName: id, convertSecrets: false }), ...patch },
    }))
  }

  const handleImport = async () => {
    const choices = candidates
      .filter((c) => selections[c.id]?.checked)
      .map((c) => {
        const sel = selections[c.id]
        const hasPt = c.plaintext_env_keys.length > 0 || c.plaintext_header_keys.length > 0
        return {
          candidate_id: c.id,
          target_name: sel.targetName.trim() || c.name,
          convert_secrets_to_env_refs: hasPt ? sel.convertSecrets : false,
        }
      })
    if (choices.length === 0) return
    setImporting(true)
    try {
      const outcome = await mcpApi.importApply(choices)
      if (outcome.imported.length > 0) {
        toast.success(
          `已导入 ${outcome.imported.length} 项 MCP`,
          outcome.skipped.length > 0
            ? `${outcome.skipped.length} 项未导入：${outcome.skipped.map(([n, r]) => `${n}（${r}）`).join("；")}`
            : "仅收录到库，原配置文件未改动",
        )
        onImported()
        onClose()
      } else if (outcome.skipped.length > 0) {
        toast.warn("未能导入所选条目", outcome.skipped.map(([n, r]) => `${n}：${r}`).join("；"))
      }
    } catch (err) {
      toast.danger("导入失败", err instanceof Error ? err.message : String(err))
    } finally {
      setImporting(false)
    }
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => { if (!next) onClose() }}
      title="从本机导入 MCP"
      description={
        preview
          ? `扫描了 ${preview.scanned_agents} 个 Agent，发现 ${candidates.length} 项外部配置 · 仅收录到库，不修改原文件`
          : "正在扫描已验证 Agent 的 MCP 配置文件…"
      }
      width="md"
      placement="top"
      actions={
        <div className="flex w-full items-center justify-between gap-3">
          <span className="text-xs font-medium text-jn-text-3">
            已选 {selectedCount} 项{skippedCount > 0 ? ` · 跳过 ${skippedCount} 项` : ""}
          </span>
          <div className="flex items-center gap-2">
            <Button kind="ghost" size="md" onClick={onClose}>取消</Button>
            <Button
              kind="primary"
              size="md"
              icon="download"
              loading={importing}
              disabled={selectedCount === 0 || importing}
              onClick={() => void handleImport()}
            >
              导入 {selectedCount} 项
            </Button>
          </div>
        </div>
      }
    >
      <div className="flex flex-col gap-2.5">
        {error && (
          <div role="alert" className="rounded-[14px] bg-jn-danger-soft px-3.5 py-2.5 text-xs text-jn-danger">
            扫描失败：{error}
          </div>
        )}

        {loading ? (
          <div className="rounded-[16px] bg-jn-well px-4 py-8 text-center text-xs text-jn-text-3">
            正在读取各工具全局 MCP 配置…
          </div>
        ) : candidates.length === 0 ? (
          <div className="rounded-[16px] bg-jn-well px-4 py-8 text-center text-xs text-jn-text-3">
            没有发现新的外部 MCP 条目（或均已由 Jolu 管理）。
          </div>
        ) : (
          <div className="jn-scroll flex max-h-[380px] min-h-[200px] flex-col gap-2.5 overflow-y-auto pr-0.5 [scrollbar-gutter:stable]">
            {candidates.map((cand) => (
              <CandidateRow
                key={cand.id}
                candidate={cand}
                selection={selections[cand.id] ?? { checked: false, targetName: cand.name, convertSecrets: false }}
                onChange={(patch) => updateSelection(cand.id, patch)}
              />
            ))}
          </div>
        )}

        {!!preview?.failures.length && (
          <p className="text-[11px] text-jn-warning">
            有 {preview.failures.length} 个工具的配置文件未能解析：{preview.failures.map(([a]) => mcpAgentLabel(a)).join("、")}
          </p>
        )}

        <div className="flex items-center gap-1.5 px-1 pt-1 text-[11.5px] text-jn-text-3">
          <Icon name="info" size="xs" className="shrink-0" />
          <span>导入后暂不接管原配置，需在列表中勾选下发目标后才同步。</span>
        </div>
      </div>
    </Dialog>
  )
}

function CandidateRow({
  candidate,
  selection,
  onChange,
}: {
  candidate: McpImportCandidateDto
  selection: CandidateSelection
  onChange: (patch: Partial<CandidateSelection>) => void
}) {
  const hasPlaintext = candidate.plaintext_env_keys.length > 0 || candidate.plaintext_header_keys.length > 0
  const isConflict = candidate.status === "conflict"
  const needsAttention = isConflict || hasPlaintext
  const alreadySame = candidate.status === "exists_same"

  const sourceNames = candidate.sources.map((s) => mcpAgentLabel(s.agent)).join("、")
  const transportText = candidate.transport === "stdio" ? "本地命令 stdio" : `远程 ${candidate.transport.toUpperCase()}`

  const badge = candidate.status === "new"
    ? { tone: "success" as const, label: "新增" }
    : candidate.status === "merged"
      ? { tone: "info" as const, label: `合并 ${candidate.sources.length} 处` }
      : alreadySame
        ? { tone: "muted" as const, label: "已在库中" }
        : { tone: "warning" as const, label: "需手动处理" }

  const canCheck = !alreadySame && (!hasPlaintext || selection.convertSecrets || !selection.checked)

  return (
    <div className="flex flex-col gap-2.5 rounded-[16px] bg-jn-well px-4 py-3">
      <div className="flex items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-3">
          <Checkbox
            checked={selection.checked}
            disabled={alreadySame}
            label={`选择导入 ${candidate.name}`}
            onChange={(checked) => {
              if (!canCheck && checked) return
              onChange({ checked, convertSecrets: checked && hasPlaintext ? true : selection.convertSecrets })
            }}
          />
          <div className="flex min-w-0 flex-col gap-0.5">
            <div className="flex items-center gap-1.5">
              <span className="truncate text-[13.5px] font-semibold text-jn-text">{candidate.name}</span>
              {candidate.scope === "project" && candidate.project_dir && (
                <span className="shrink-0 rounded-full bg-jn-info-soft px-2 py-0.5 text-[10px] font-semibold text-jn-info">
                  项目 · {projectShortName(candidate.project_dir)}
                </span>
              )}
            </div>
            <span className={needsAttention ? "truncate text-[11.5px] text-jn-warning" : "truncate text-[11.5px] text-jn-text-3"}>
              {needsAttention
                ? candidate.conflict_reason ?? "存在冲突或明文密钥，已默认跳过"
                : candidate.status === "merged"
                  ? `来自 ${sourceNames} · 配置一致已自动合并`
                  : `来自 ${sourceNames} · ${transportText}`}
            </span>
          </div>
        </div>
        <StatusPill tone={badge.tone}>{badge.label}</StatusPill>
      </div>

      {needsAttention && (
        <div className="flex flex-col gap-2 border-t border-jn-line/70 pt-2.5 pl-8">
          {isConflict && (
            <div className="flex items-center gap-2">
              <span className="shrink-0 text-[11px] text-jn-text-2">导入后改名</span>
              <Input
                size="md"
                value={selection.targetName}
                onChange={(e) => onChange({ targetName: e.target.value })}
                className="h-8 bg-jn-surface font-mono text-[11.5px]"
              />
            </div>
          )}
          {hasPlaintext && (
            <label className="flex cursor-pointer items-center gap-2 text-[11.5px] text-jn-text-2">
              <Checkbox
                checked={selection.convertSecrets}
                onChange={(v) => onChange({ convertSecrets: v, checked: v ? true : selection.checked })}
              />
              <span>
                将明文键（{[...candidate.plaintext_env_keys, ...candidate.plaintext_header_keys].map(suggestEnvVarName).join("、")}）替换为环境变量引用后导入
              </span>
            </label>
          )}
        </div>
      )}
    </div>
  )
}
