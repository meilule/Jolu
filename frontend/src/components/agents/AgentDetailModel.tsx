import { useState } from "react"
import { Banner, Button, CapabilityTag, DataValue, Select, SourceNote, type SelectOption } from "@/ui"
import { cn } from "@/lib/utils"
import { Icon } from "@/icons"
import { Collapse } from "@/motion"
import { AGENT_PLATFORM, driftText, type AgentRow } from "@/lib/agentPage"
import { capLevel, capabilityRows, hasCapabilityPlatform } from "@/lib/capabilityVerification"
import { EFFORT_LABELS, TIERS, tierEfforts, type Tier } from "@/lib/tierModels"
import { useI18n, translateDynamic } from "@/i18n"
import type { AgentDetailProps } from "./AgentDetail"

/**
 * Agent 右侧悬浮详情弹窗 · 模型设置页（对齐 S-07 确认稿）。
 *
 * 适配 580px 悬浮上层弹窗单栏宽幅：
 * 1. 漂移告警与生效提示；
 * 2. 单行 3 格紧凑运行与能力摘要条（今天经过路由 / 菜单模型 / 能力验证，可展开完整能力矩阵）；
 * 3. 新会话默认模型 + Claude Code 4 档模型与思考强度 + /model 菜单入口。
 */

/** 模型下拉的公共选项：label = 模型 id，hint = 来源说明（来源：工作账号 · 订阅连接）。 */
export function modelOptions(models: readonly string[], sourceNotes: Record<string, string>): SelectOption[] {
  return models.map((model) => ({ value: model, label: model, hint: sourceNotes[model] }))
}

/** Claude Code 的模型设置：摘要条 + 默认模型 + 四档 + /model 菜单。 */
export function ClaudeModelSettings(props: AgentDetailProps) {
  const { t } = useI18n()
  const { models, sourceNotes, mainModel, row, busy, onMainModel, onOpenModels } = props
  return (
    <div className="flex min-w-0 flex-col gap-3.5">
      <DriftBanners {...props} />
      <Notice row={row} />
      <AgentSummaryStrip row={row} todayRoutes={props.todayRoutes} modelsCount={models.length} />

      <section className="flex flex-wrap items-center justify-between gap-3 rounded-jn-card border border-jn-line bg-jn-surface px-4 py-3.5 shadow-jn-surface">
        <div className="flex min-w-0 flex-1 flex-col gap-[3px]">
          <h3 className="text-[13.5px] font-bold text-jn-text">{t("新会话默认模型")}</h3>
          <span className="truncate text-[11.5px] text-jn-text-3">
            {sourceNotes[mainModel] ?? (mainModel ? t("来源未知（模型不在当前模型池）") : t("不选则保留工具自己的选择"))}
          </span>
        </div>
        <div className="w-[248px] shrink-0">
          <Select
            width="full"
            label={t("新会话默认模型")}
            value={mainModel || null}
            disabled={busy}
            onChange={onMainModel}
            placeholder={t("保留工具自己的选择")}
            options={modelOptions(models, sourceNotes)}
          />
        </div>
      </section>

      <TierCard {...props} />

      <section className="flex items-center gap-3 rounded-jn-card border border-jn-line bg-jn-surface px-4 py-3 shadow-jn-surface">
        <span className="flex size-9 shrink-0 items-center justify-center rounded-[12px] bg-jn-well">
          <Icon name="blocks" size="md" className="text-jn-text-2" />
        </span>
        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="truncate text-[13.5px] font-bold text-jn-text">{t("/model 菜单有 {count} 个模型", { count: models.length })}</span>
          <span className="truncate text-[11.5px] text-jn-text-3">{t("来自已启用厂商模型池与模型组合")}</span>
        </span>
        <Button kind="ghost" size="sm" icon="external" onClick={onOpenModels}>{t("查看模型")}</Button>
      </section>
    </div>
  )
}

/** 非 Claude 工具的模型设置：摘要条 + 只读当前模型 + 模型清单入口与同步按钮。 */
export function GenericModelSettings(props: AgentDetailProps) {
  const { t } = useI18n()
  const { row, models, sourceNotes, busy, onOpenModels, onRewire } = props
  const current = row.wiring?.current_resolved || row.wiring?.current_model
  return (
    <div className="flex min-w-0 flex-col gap-3.5">
      <DriftBanners {...props} />
      <Notice row={row} />
      <AgentSummaryStrip row={row} todayRoutes={props.todayRoutes} modelsCount={models.length} />

      <section className="flex flex-wrap items-center justify-between gap-3 rounded-jn-card border border-jn-line bg-jn-surface px-4 py-3.5 shadow-jn-surface">
        <div className="flex min-w-0 flex-1 flex-col gap-[3px]">
          <h3 className="text-[13.5px] font-bold text-jn-text">{t("当前模型")}</h3>
          <span className="truncate text-[11.5px] text-jn-text-3">
            {current ? (sourceNotes[current] ?? t("来源未知（模型不在当前模型池）")) : t("可用模型 {count} 个", { count: models.length })}
          </span>
        </div>
        <div className="flex h-9 w-[248px] shrink-0 items-center rounded-full bg-jn-well px-3.5 font-mono text-[12.5px] font-medium text-jn-text">
          <span className="truncate" title={current || undefined}>{current || t("工具自己上次的选择")}</span>
        </div>
      </section>

      <section className="flex flex-wrap items-center gap-3 rounded-jn-card border border-jn-line bg-jn-surface px-4 py-3 shadow-jn-surface">
        <span className="flex size-9 shrink-0 items-center justify-center rounded-[12px] bg-jn-well">
          <Icon name="blocks" size="md" className="text-jn-text-2" />
        </span>
        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="truncate text-[13.5px] font-bold text-jn-text">{t("模型列表有 {count} 个模型", { count: models.length })}</span>
          <span className="truncate text-[11.5px] text-jn-text-3">{t("厂商新增或调整模型后，可点「同步配置」重新写入")}</span>
        </span>
        <div className="flex shrink-0 items-center gap-1.5">
          <Button kind="ghost" size="sm" icon="refresh" disabled={busy} onClick={onRewire}>{t("同步配置")}</Button>
          <Button kind="ghost" size="sm" icon="external" onClick={onOpenModels}>{t("查看模型")}</Button>
        </div>
      </section>
    </div>
  )
}

/** Claude Code 档位表（适配 580px 浮窗宽度：62px 档名 + 弹性模型下拉 + 108px 思考强度）。 */
function TierCard(props: AgentDetailProps) {
  const { t } = useI18n()
  return (
    <section className="flex flex-col gap-1.5 rounded-jn-card border border-jn-line bg-jn-surface px-4 pt-3.5 pb-3 shadow-jn-surface">
      <div className="flex h-8 items-center gap-2">
        <Icon name="activity" size="md" className="text-jn-text-2" />
        <h3 className="text-[13.5px] font-bold text-jn-text">{t("Claude Code 档位")}</h3>
        <span className="min-w-0 flex-1" />
        <span className="text-[11.5px] text-jn-text-3">{t("{count} 个档位 · 改动即时写入", { count: TIERS.length })}</span>
      </div>
      <div className="flex h-6 items-center gap-2.5 px-2.5 text-[11px] font-medium text-jn-text-3">
        <span className="w-[58px] shrink-0">{t("档位")}</span>
        <span className="min-w-0 flex-1">{t("调用模型")}</span>
        <span className="w-[104px] shrink-0 text-right">{t("思考强度")}</span>
      </div>
      {TIERS.map((tier, index) => (
        <TierRow key={tier} tier={tier} striped={index % 2 === 0} {...props} />
      ))}
    </section>
  )
}

function TierRow({ tier, striped, models, sourceNotes, mainModel, subagent, draft, busy, onApplyTiers }: AgentDetailProps & { tier: Tier; striped: boolean }) {
  const { t } = useI18n()
  const model = draft.models[tier]
  const efforts = model ? tierEfforts(model) : []
  const setTier = (next: string) => {
    const nextEfforts = tierEfforts(next)
    const effort = draft.efforts[tier]
    onApplyTiers(
      {
        ...draft,
        models: { ...draft.models, [tier]: next },
        efforts: { ...draft.efforts, [tier]: effort && nextEfforts.includes(effort) ? effort : null },
      },
      mainModel,
      subagent,
    )
  }
  const setEffort = (effort: string) => onApplyTiers({ ...draft, efforts: { ...draft.efforts, [tier]: effort || null } }, mainModel, subagent)
  return (
    <div className={cn("flex h-[46px] items-center gap-2.5 px-2.5", striped && "rounded-[12px] bg-jn-well")}>
      <span className="w-[58px] shrink-0 truncate text-[13px] font-semibold text-jn-text">{tier[0].toUpperCase() + tier.slice(1)}</span>
      <div className="min-w-0 flex-1">
        <Select
          width="full"
          label={t("{tier} 档调用模型", { tier })}
          value={model || null}
          disabled={busy}
          onChange={setTier}
          placeholder={t("跟随新会话默认模型")}
          options={modelOptions(models, sourceNotes)}
        />
      </div>
      {efforts.length === 0 ? (
        <span className="w-[104px] shrink-0 truncate text-right text-[11.5px] text-jn-text-3" title={model ? t("这个模型不收思考强度") : t("跟随主模型时强度由 Claude Code 决定")}>
          {model ? t("模型不支持") : t("由工具决定")}
        </span>
      ) : (
        <div className="w-[104px] shrink-0">
          <Select
            width="full"
            label={t("{tier} 档思考强度", { tier })}
            value={draft.efforts[tier] ?? ""}
            disabled={busy}
            onChange={setEffort}
            options={[{ value: "", label: t("默认") }, ...efforts.map((effort): SelectOption => ({ value: effort, label: EFFORT_LABELS[effort] ? t(EFFORT_LABELS[effort]) : effort }))]}
          />
        </div>
      )}
    </div>
  )
}

/** 漂移提示：配置被改 / 主模型被换。 */
function DriftBanners({ row, busy, onRewire, onAccept, onFollowConfig }: AgentDetailProps) {
  const { t } = useI18n()
  const drift = row.wiring?.drift
  const current = row.wiring?.current_resolved || row.wiring?.current_model
  if (!drift) return null
  if (drift === "model_changed") {
    if (!current) return null
    return (
      <Banner tone="warning" className="gap-2.5 rounded-[14px] px-3.5 py-2.5 text-[12px] font-medium"
        action={<Button kind="ghost" size="sm" disabled={busy} onClick={onFollowConfig}>{t("以配置为准")}</Button>}>
        <span className="text-jn-text">
          {row.wiring?.current_resolved
            ? t("配置里的主模型已在 {name} 里改成 {model}（{resolved}）", { name: row.name, model: row.wiring?.current_model ?? "", resolved: row.wiring.current_resolved })
            : t("配置里的主模型已在 {name} 里改成 {model}", { name: row.name, model: row.wiring?.current_model ?? "" })}
        </span>
      </Banner>
    )
  }
  return (
    <Banner tone="danger" className="gap-2.5 rounded-[14px] px-3.5 py-2.5 text-[12px] font-medium"
      action={
        <span className="flex items-center gap-1.5">
          <Button kind="ghost" size="sm" disabled={busy} onClick={onRewire}>{t("重新接入")}</Button>
          <Button kind="ghost" size="sm" disabled={busy} onClick={onAccept}>{t("接受现状")}</Button>
        </span>
      }>
      <span className="text-jn-text">{t("{drift}：工具的配置已不指向模型路由，或接入没有完成。", { drift: driftText(drift) ?? "" })}</span>
    </Banner>
  )
}

/** `wiring.notice` 生效提示。 */
function Notice({ row }: { row: AgentRow }) {
  const { t } = useI18n()
  if (!row.wiring?.notice) return null
  const notice = translateDynamic(row.wiring.notice)
  return (
    <Banner tone="info" className="gap-2 rounded-[14px] px-3.5 py-2.5 text-[12px] font-medium">
      <span className="text-jn-text">
        {row.agent === "antigravity" || row.agent === "antigravity-desktop"
          ? notice
          : t("重开 {name} 后用 /model 选模型；{notice}", { name: row.name, notice })}
      </span>
    </Banner>
  )
}

/**
 * S-07 顶部 3 格紧凑运行与能力摘要卡（今天经过路由 / 菜单模型 / 能力验证，可原地展开完整能力矩阵）。
 *
 * 诚实数据边界：路由流水只按工具统计请求数，Token / 失败 / 改道在展开区中明确标注未按工具统计。
 */
function AgentSummaryStrip({ row, todayRoutes, modelsCount }: { row: AgentRow; todayRoutes: number | null; modelsCount: number }) {
  const { t } = useI18n()
  const [expanded, setExpanded] = useState(false)
  const platform = AGENT_PLATFORM[row.agent] ?? null
  const capRows = platform && hasCapabilityPlatform(platform) ? capabilityRows(platform) : []
  const verifiedCount = capRows.filter((item) => item.cell && (capLevel(item.cell.state) === "verified" || capLevel(item.cell.state) === "partial")).length

  return (
    <section className="flex flex-col overflow-hidden rounded-[16px] border border-jn-line bg-jn-surface shadow-jn-surface">
      <div className="grid grid-cols-3 divide-x divide-jn-line px-1 py-2.5">
        <div className="flex min-w-0 flex-col gap-0.5 px-3">
          <span className="text-[11px] text-jn-text-3">{t("今天经过路由")}</span>
          <div className="flex items-baseline gap-1 text-[14px] font-bold text-jn-text">
            {todayRoutes === null
              ? <DataValue state="unknown" />
              : <DataValue state={todayRoutes === 0 ? "zero" : "value"} value={todayRoutes} unit={t("次", undefined, "calls")} />}
          </div>
        </div>
        <div className="flex min-w-0 flex-col gap-0.5 px-3">
          <span className="text-[11px] text-jn-text-3">{t("菜单可用模型")}</span>
          <span className="tnum truncate text-[14px] font-bold text-jn-text">{t("{count} 个", { count: modelsCount })}</span>
        </div>
        <button
          type="button"
          aria-expanded={expanded}
          onClick={() => setExpanded((v) => !v)}
          className="jn-interactive flex min-w-0 flex-col gap-0.5 px-3 text-left"
        >
          <span className="flex items-center gap-1 text-[11px] text-jn-text-3">
            {t("能力验证")}
            <Icon name={expanded ? "collapse" : "expand"} size="xs" className="text-jn-text-3" />
          </span>
          <span className="truncate text-[12.5px] font-bold text-jn-primary-ink">
            {capRows.length === 0 ? t("暂无记录", undefined, "agents") : t("已核验 {verified}/{total} · 详情", { verified: verifiedCount, total: capRows.length })}
          </span>
        </button>
      </div>

      <Collapse open={expanded}>
        <div className="flex flex-col gap-2.5 border-t border-jn-line bg-jn-well/55 px-4 py-3">
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-[11.5px] text-jn-text-2">
            <span>{t("Token：")}<span className="text-jn-text-3">{t("— 未按工具统计")}</span></span>
            <span>{t("失败：")}<span className="text-jn-text-3">{t("— 未按工具统计")}</span></span>
            <span>{t("改道：")}<span className="text-jn-text-3">{t("— 未按工具统计")}</span></span>
          </div>
          <SourceNote source="routed" coverage={t("仅经过模型路由的请求")} detail={t("Token / 失败 / 改道暂无按工具聚合")} />
          {capRows.length > 0 ? (
            <div className="grid grid-cols-2 gap-x-4 gap-y-2 border-t border-jn-line/70 pt-2.5">
              {capRows.map((item) => (
                <div key={item.capability} className="flex items-center gap-2">
                  <span className="truncate text-[12px] font-medium text-jn-text">{translateDynamic(item.name)}</span>
                  <span className="min-w-0 flex-1" />
                  <CapabilityTag level={item.cell ? capLevel(item.cell.state) : "unknown"} />
                </div>
              ))}
            </div>
          ) : (
            <p className="text-[11.5px] text-jn-text-3">{t("能力矩阵还没有这家工具的记录；没有记录不等于不支持。")}</p>
          )}
          <p className="text-[10px] leading-relaxed text-jn-text-3">{t("依据 docs/verification 下的验收记录；合成测试不算真实跑通。")}</p>
        </div>
      </Collapse>
    </section>
  )
}
