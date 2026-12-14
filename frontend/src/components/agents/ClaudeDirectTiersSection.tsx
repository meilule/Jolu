import { useState } from "react"
import { useI18n } from "@/i18n"
import { Icon } from "@/icons"
import { countCustomizedDirectTiers } from "@/lib/directSwitch"
import { TIER_LABELS, TIERS, tierEfforts, type Tier, type TierDraft } from "@/lib/tierModels"
import { cn } from "@/lib/utils"
import { Collapse } from "@/motion"
import { Button, Input } from "@/ui"
import { SelectField } from "@/components/ui/SelectField"

export interface ClaudeDirectTiersSectionProps {
  models: string[]
  mainModel: string
  subagent: string
  onSubagent: (value: string) => void
  draft: TierDraft
  onDraft: (next: TierDraft) => void
  longContext?: string
  onLongContext?: (value: string) => void
  effortLevel?: string
  onEffortLevel?: (value: string) => void
  busy: boolean
  onApply?: () => void
  applyLabel?: string
}

/**
 * M5-01 / M5-03 Claude Code 直连模式的内联档位与调优条：
 * - 收起态紧贴激活卡底部，一行清晰预览当前自定义档位 / 1M / 思考强度；
 * - 展开态用 Collapse 原地顺滑展开 2×2 四档、子代理、自动模式及长对话/思考强度选项，零弹窗打断。
 */
export function ClaudeDirectTiersSection({
  models,
  mainModel,
  subagent,
  onSubagent,
  draft,
  onDraft,
  longContext,
  onLongContext,
  effortLevel,
  onEffortLevel,
  busy,
  onApply,
  applyLabel,
}: ClaudeDirectTiersSectionProps) {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)

  const hasMainModel = Boolean(mainModel.trim())
  const disabled = busy || !hasMainModel
  const customizedCount = countCustomizedDirectTiers(subagent, draft)

  const updateTierModel = (tier: Tier, nextModel: string) => {
    const allowed = nextModel ? tierEfforts(nextModel) : []
    const currentEffort = draft.efforts[tier]
    onDraft({
      ...draft,
      models: { ...draft.models, [tier]: nextModel },
      efforts: {
        ...draft.efforts,
        [tier]: currentEffort && allowed.includes(currentEffort) ? currentEffort : null,
      },
    })
  }

  const autoSelectValue = draft.auto.kind === "default"
    ? "default"
    : draft.auto.kind === "subagent"
      ? "subagent"
      : models.includes(draft.auto.model)
        ? `model:${draft.auto.model}`
        : "__custom__"

  const autoOptions = [
    { value: "default", label: t("默认（Claude Code 自己挑）") },
    { value: "subagent", label: t("跟随子代理") },
    ...models.map((m) => ({ value: `model:${m}`, label: m })),
    { value: "__custom__", label: t("指定模型") },
  ]

  const handleAutoSelect = (value: string) => {
    if (value === "default") {
      onDraft({ ...draft, auto: { kind: "default" } })
    } else if (value === "subagent") {
      onDraft({ ...draft, auto: { kind: "subagent" } })
    } else if (value === "__custom__") {
      const existing = draft.auto.kind === "model" && !models.includes(draft.auto.model) ? draft.auto.model : ""
      onDraft({ ...draft, auto: { kind: "model", model: existing } })
    } else if (value.startsWith("model:")) {
      onDraft({ ...draft, auto: { kind: "model", model: value.slice("model:".length) } })
    }
  }

  const summaryParts: string[] = []
  if (draft.models.opus.trim()) summaryParts.push(`Opus: ${draft.models.opus.trim()}`)
  if (draft.models.haiku.trim()) summaryParts.push(`Haiku: ${draft.models.haiku.trim()}`)
  if (subagent.trim()) summaryParts.push(`${t("子代理")}: ${subagent.trim()}`)
  if (longContext) {
    summaryParts.push(longContext === "full" ? t("完整窗口") : t("压缩 {value}", { value: longContext }))
  }
  if (effortLevel) {
    summaryParts.push(`${t("思考强度")}: ${effortLevel}`)
  }

  return (
    <div
      className="flex flex-col border-t border-jn-line/80 bg-jn-primary-wash/75 dark:bg-jn-well/85"
      data-direct-tiers
    >
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((prev) => !prev)}
        className="jn-interactive flex min-h-[36px] items-center justify-between gap-3 px-4 py-2 text-left sm:pl-11"
      >
        <div className="flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-0.5 text-[11px] text-jn-text-2">
          {summaryParts.length > 0 ? (
            summaryParts.map((part, idx) => (
              <span key={part} className="inline-flex items-center gap-2 font-mono">
                {idx > 0 && <span aria-hidden className="text-jn-text-3">·</span>}
                <span className="truncate">{part}</span>
              </span>
            ))
          ) : (
            <span>
              {customizedCount > 0
                ? t("已自定义 {count} 项", { count: customizedCount })
                : t("模型档位与子代理 · 全部跟随主模型")}
            </span>
          )}
        </div>

        <span className="inline-flex shrink-0 items-center gap-1 text-[11.5px] font-semibold text-jn-primary-ink">
          <span>{open ? t("收起") : t("展开档位与调优")}</span>
          <Icon
            name="expand"
            size="xs"
            className={cn("jn-chevron text-jn-primary", open && "rotate-180")}
          />
        </span>
      </button>

      <Collapse open={open}>
        <div className="flex flex-col gap-3 border-t border-jn-line/70 bg-jn-well/65 px-4 py-3 dark:bg-jn-well">
          {!hasMainModel && (
            <p className="rounded-[10px] bg-jn-warning-soft px-2.5 py-1.5 text-[11.5px] text-jn-warning-ink">
              {t("请先选择或填写主模型，再配置档位与子代理")}
            </p>
          )}

          {/* 4 个档位 */}
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
            {TIERS.map((tier) => (
              <div key={tier} className="flex flex-col gap-1">
                <span className="text-[11px] font-medium text-jn-text-2">{t(TIER_LABELS[tier])}</span>
                <div className="flex items-center gap-1.5">
                  <div className="min-w-0 flex-1">
                    <Input
                      value={draft.models[tier]}
                      disabled={disabled}
                      aria-label={t("{tier} 档调用模型", { tier })}
                      onChange={(e) => updateTierModel(tier, e.target.value)}
                      placeholder={t("跟随主模型")}
                      className="h-8 bg-jn-surface font-mono text-[11.5px]"
                    />
                  </div>
                  {models.length > 0 && (
                    <SelectField
                      variant="form"
                      width="xs"
                      menuWidth={220}
                      searchable={models.length > 6}
                      label={t("{tier} 档调用模型", { tier })}
                      triggerLabel={t("从清单选取")}
                      value={models.includes(draft.models[tier]) ? draft.models[tier] : ""}
                      disabled={disabled}
                      onValueChange={(next) => updateTierModel(tier, next)}
                      options={[
                        { value: "", label: t("跟随主模型") },
                        ...models.map((m) => ({ value: m, label: m })),
                      ]}
                      className="h-8 w-[104px] bg-jn-surface text-[11px]"
                    />
                  )}
                </div>
              </div>
            ))}
          </div>

          {/* 子代理模型 + 自动模式 */}
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
            <div className="flex flex-col gap-1">
              <span className="text-[11px] font-medium text-jn-text-2">{t("子代理模型")}</span>
              <div className="flex items-center gap-1.5">
                <div className="min-w-0 flex-1">
                  <Input
                    value={subagent}
                    disabled={disabled}
                    aria-label={t("子代理模型")}
                    onChange={(e) => onSubagent(e.target.value)}
                    placeholder={t("由 Claude Code 自己挑选")}
                    className="h-8 bg-jn-surface font-mono text-[11.5px]"
                  />
                </div>
                {models.length > 0 && (
                  <SelectField
                    variant="form"
                    width="xs"
                    menuWidth={220}
                    searchable={models.length > 6}
                    label={t("子代理模型")}
                    triggerLabel={t("从清单选取")}
                    value={models.includes(subagent) ? subagent : ""}
                    disabled={disabled}
                    onValueChange={onSubagent}
                    options={[
                      { value: "", label: t("由 Claude Code 自己挑选") },
                      ...models.map((m) => ({ value: m, label: m })),
                    ]}
                    className="h-8 w-[104px] bg-jn-surface text-[11px]"
                  />
                )}
              </div>
            </div>

            <div className="flex flex-col gap-1">
              <span className="text-[11px] font-medium text-jn-text-2">{t("自动模式模型")}</span>
              <div className="flex items-center gap-1.5">
                <div className="min-w-0 flex-1">
                  <SelectField
                    variant="form"
                    width="full"
                    searchable={models.length > 6}
                    label={t("自动模式模型")}
                    value={autoSelectValue}
                    disabled={disabled}
                    onValueChange={handleAutoSelect}
                    options={autoOptions}
                    className="h-8 bg-jn-surface text-[11.5px]"
                  />
                </div>
                {draft.auto.kind === "model" && (
                  <div className="min-w-[120px] flex-1">
                    <Input
                      value={draft.auto.model}
                      disabled={disabled}
                      aria-label={t("指定模型")}
                      onChange={(e) => onDraft({ ...draft, auto: { kind: "model", model: e.target.value } })}
                      onBlur={() => {
                        if (draft.auto.kind === "model") {
                          const trimmed = draft.auto.model.trim()
                          if (trimmed !== draft.auto.model) {
                            onDraft({ ...draft, auto: { kind: "model", model: trimmed } })
                          }
                        }
                      }}
                      placeholder={t("指定模型")}
                      className="h-8 bg-jn-surface font-mono text-[11.5px]"
                    />
                  </div>
                )}
              </div>
            </div>
          </div>

          {/* 1M 长对话压缩 + 新会话思考强度 + 应用钮 */}
          <div className="flex flex-wrap items-center justify-between gap-2 border-t border-jn-line/70 pt-2.5">
            <div className="flex flex-wrap items-center gap-3">
              {onLongContext && (
                <div className="flex items-center gap-1.5">
                  <span className="text-[11px] font-medium text-jn-text-3">{t("长对话压缩")}</span>
                  <SelectField
                    variant="form"
                    width="xs"
                    label={t("长对话压缩")}
                    value={longContext ?? ""}
                    disabled={busy}
                    onValueChange={onLongContext}
                    options={[
                      { value: "", label: t("默认（由工具决定）") },
                      { value: "272k", label: t("272K 时压缩") },
                      { value: "full", label: t("完整窗口") },
                    ]}
                    className="h-7 bg-jn-surface text-[11px]"
                  />
                </div>
              )}
              {onEffortLevel && (
                <div className="flex items-center gap-1.5">
                  <span className="text-[11px] font-medium text-jn-text-3">{t("新会话强度")}</span>
                  <SelectField
                    variant="form"
                    width="xs"
                    label={t("新会话强度")}
                    value={effortLevel ?? ""}
                    disabled={busy}
                    onValueChange={onEffortLevel}
                    options={[
                      { value: "", label: t("默认") },
                      { value: "low", label: t("低") },
                      { value: "medium", label: t("中") },
                      { value: "high", label: t("高") },
                      { value: "max", label: t("最高") },
                    ]}
                    className="h-7 bg-jn-surface text-[11px]"
                  />
                </div>
              )}
            </div>

            {onApply && (
              <Button kind="primary" size="sm" disabled={disabled} onClick={onApply}>
                {applyLabel ?? t("应用档位与子代理")}
              </Button>
            )}
          </div>
        </div>
      </Collapse>
    </div>
  )
}
