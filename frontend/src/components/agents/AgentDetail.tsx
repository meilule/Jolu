import { useEffect, useState } from "react"
import type { ProfileDto, WiringPreviewDto } from "@/lib/gatewayApi"
import type { AgentVersionRow } from "@/lib/settingsApi"
import { canRunAgentUpdate, formatVersionTag, isAgentUpdateAvailable } from "@/lib/opsSettings"
import { driftText, type AgentRow } from "@/lib/agentPage"
import { isDirectBridgeWiring } from "@/lib/directSwitch"
import type { TierDraft } from "@/lib/tierModels"
import { Icon } from "@/icons"
import { cn } from "@/lib/utils"
import { Banner, Button, IconButton, StatusPill, Switch, Tabs, type StatusTone } from "@/ui"
import { SelectField } from "@/components/ui/SelectField"
import { useI18n, translateDynamic } from "@/i18n"
import { AgentBadge } from "./AgentBadge"
import type { AgentSwitchOption } from "./agentScene"
import { AdvancedBody, BlockedBody, DiffBody, PreviewBody, ProfileMenu, UnsupportedBody } from "./AgentDetailPanels"
import { ClaudeModelSettings, GenericModelSettings } from "./AgentDetailModel"

export interface AgentDetailProps {
  row: AgentRow
  version: AgentVersionRow | null
  /** 模型路由是否在运行（中转模式）：没开时接入会先开启它 */
  routing: boolean
  onOpenDirect?: () => void
  preview: WiringPreviewDto | null
  previewError: string | null
  /** 今日经过该工具的路由请求数；null = 查询失败 / 还没拿到 */
  todayRoutes: number | null
  /** 可选模型（`<来源>/<模型>` 与 `group/<分组>`） */
  models: string[]
  /** 模型 id → 来源说明（「工作账号 · 订阅连接」）；缺 = 未知来源 */
  sourceNotes: Record<string, string>
  mainModel: string
  onMainModel: (model: string) => void
  subagent: string
  onSubagent: (model: string) => void
  draft: TierDraft
  onDraft: (draft: TierDraft) => void
  longContext: string
  onLongContext: (value: string) => void
  effortLevel: string
  onEffortLevel: (value: string) => void
  updatingAgent?: string | null
  onUpdateAgent?: (agent: string) => void
  profiles: ProfileDto[]
  hidden: boolean
  busy: boolean
  onBack: () => void
  onWire: () => void
  onUnwire: () => void
  onApplyTiers: (draft: TierDraft, mainModel: string, subagent: string) => void
  onAccept: () => void
  onRewire: () => void
  onFollowConfig: () => void
  onProfileApply: (name: string) => void
  onProfileSave: (name: string) => void
  onProfileDelete: (name: string) => void
  onToggleHidden: () => void
  /** 弹窗顶栏快捷切换其他工具（不关闭弹窗无缝切换） */
  switchOptions?: readonly AgentSwitchOption[]
  onSwitchAgent?: (agent: string) => void
  /** 进模型路由页看完整的模型清单 */
  onOpenModels: () => void
}

type DetailTab = "model" | "advanced" | "diff"

/**
 * Agent 右侧上层悬浮详情弹窗内容（设计稿 jolu-new.pen S-07）。
 *
 * 三段结构：
 * 1. **固定顶栏**：工具身份 / 版本 / 状态胶囊 / 接入开关 / 关闭钮 + 第二行页签栏与「切换工具」「配置方案」；
 * 2. **滚动主体（jn-stage 底）**：模型设置 / 高级（仅 Claude Code）/ 写入改动，或未接入预览；
 * 3. **固定底栏**：还原安全说明 + 「查看写入改动」快切 + 「完成」主按钮。
 */
export function AgentDetail(props: AgentDetailProps) {
  const { t } = useI18n()
  const { row, onBack, onOpenDirect } = props
  const [tab, setTab] = useState<DetailTab>("model")
  const wired = row.group === "wired"
  const claude = row.agent === "claude-code"
  const isDirectWired = Boolean(row.wiring?.is_direct_wired)
  const isBridgeWired = isDirectWired && isDirectBridgeWiring(row.wiring)
  const directSource = row.directConnectionName || row.wiring?.direct_connection_name || ""

  // 切换到非 Claude 工具时，若停留在「高级」页签自动回落到「模型设置」
  useEffect(() => {
    if (!claude && tab === "advanced") setTab("model")
  }, [claude, tab])

  const tabs: { key: DetailTab; label: string }[] = [
    { key: "model", label: t("模型设置") },
    ...(claude ? [{ key: "advanced" as DetailTab, label: t("高级") }] : []),
    { key: "diff", label: t("写入改动") },
  ]

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {/* 1 · 固定顶栏 */}
      <Header {...props} tab={tab} onTab={setTab} tabs={tabs} />

      {/* 2 · 独立滚动主体 */}
      <div className="flex min-h-0 flex-1 flex-col gap-3.5 overflow-y-auto bg-jn-stage px-5 py-4 [&>*]:shrink-0">
        {!row.supportsDirect && row.supported && row.group !== "blocked" && (
          <div className="flex items-center gap-2 rounded-[14px] bg-jn-well px-3.5 py-2 text-[11.5px] text-jn-text-3">
            <Icon name="info" size="xs" className="shrink-0" />
            <span>{t("该工具内置或使用专用配置格式，通过 Jolu 模型路由转发接入（不支持单来源直连）。")}</span>
          </div>
        )}
        {isDirectWired && (
          <Banner
            tone="info"
            action={onOpenDirect ? (
              <Button kind="soft" size="sm" onClick={onOpenDirect}>{t("去直连切换")}</Button>
            ) : undefined}
          >
            {isBridgeWired
              ? (directSource
                  ? t("当前正通过「直连切换」使用单连接路由（{name}）；在此开启接入将切换为模型路由转发。", { name: directSource })
                  : t("当前正通过「直连切换」使用单连接路由；在此开启接入将切换为模型路由转发。"))
              : (directSource
                  ? t("当前正通过「直连切换」直连 {name}；在此开启接入将切换为模型路由转发。", { name: directSource })
                  : t("当前正通过「直连切换」直连单一供应商；在此开启接入将切换为模型路由转发。"))}
          </Banner>
        )}
        {wired && !isDirectWired ? (
          <>
            {tab === "model" && (claude ? <ClaudeModelSettings {...props} /> : <GenericModelSettings {...props} />)}
            {tab === "advanced" && claude && <AdvancedBody {...props} />}
            {tab === "diff" && <DiffBody {...props} />}
          </>
        ) : row.group === "available" || (wired && isDirectWired) ? (
          row.supported ? <PreviewBody {...props} /> : <UnsupportedBody row={row} />
        ) : (
          <BlockedBody row={row} />
        )}
      </div>

      {/* 3 · 固定底栏 */}
      <footer className="flex h-[58px] shrink-0 items-center gap-2.5 border-t border-jn-line bg-jn-surface px-5">
        <span className="flex min-w-0 flex-1 items-center gap-1.5 truncate text-[11.5px] text-jn-text-3">
          <Icon name="shield" size="xs" className="shrink-0" />
          <span className="truncate">{t("断开时仅还原 Jolu 写入的键")}</span>
        </span>
        {wired && !isDirectWired && (
          <Button
            kind="ghost"
            size="sm"
            onClick={() => setTab(tab === "diff" ? "model" : "diff")}
          >
            {tab === "diff" ? t("返回模型设置") : t("查看写入改动")}
          </Button>
        )}
        <Button kind="primary" size="sm" onClick={onBack}>{t("完成", undefined, "action")}</Button>
      </footer>
    </div>
  )
}

function Header(props: AgentDetailProps & {
  tab: DetailTab
  onTab: (next: DetailTab) => void
  tabs: { key: DetailTab; label: string }[]
}) {
  const { t } = useI18n()
  const {
    row, version, busy, hidden, onBack, onWire, onUnwire, onToggleHidden,
    switchOptions, onSwitchAgent, tab, onTab, tabs, updatingAgent, onUpdateAgent,
  } = props
  const [menu, setMenu] = useState(false)
  const drift = row.wiring?.drift ?? null
  const wired = row.group === "wired"
  const isDirectWired = Boolean(row.wiring?.is_direct_wired)
  const hasUpdate = isAgentUpdateAvailable(version)
  const canAutoUpdate = hasUpdate && canRunAgentUpdate(version) && Boolean(onUpdateAgent)
  const isUpdating = updatingAgent === row.agent
  const versionTag = formatVersionTag(version?.version)
  const latestTag = formatVersionTag(version?.latest_version)
  const statusTone: StatusTone = wired
    ? row.tone === "danger" ? "danger" : row.tone === "warn" ? "warning" : "success"
    : row.group === "available" ? "neutral" : "muted"
  const statusLabel = wired
    ? drift
      ? driftText(drift) ?? t("已接入")
      : isDirectWired
        ? (row.directConnectionName ? t("直连 · {name}", { name: row.directConnectionName }) : t("已直连"))
        : t("已接入 · 配置一致")
    : row.group === "available" ? t("未接入") : t("不能接入")
  const subtitle = wired
    ? [row.wiring?.config_path, driftText(drift)].filter(Boolean).join(" · ") || (isDirectWired ? t("已直连 · 不经过模型路由") : t("已接入 · 经模型路由调用模型"))
    : row.group === "available"
      ? (row.wiring?.config_path ? t("现在用它自己的配置 · {path}", { path: row.wiring.config_path }) : t("现在用它自己的配置"))
      : row.subtitle

  return (
    <header className="flex shrink-0 flex-col gap-3 border-b border-jn-line bg-jn-surface px-5 pt-[18px] pb-3.5">
      {/* 行 1：工具身份 + 接入开关 + 更多 + 关闭 */}
      <div className="flex items-center gap-2.5">
        <AgentBadge agent={row.agent} name={row.name} size={40} />
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <div className="flex min-w-0 flex-wrap items-center gap-1.5">
            <span className="truncate text-[16.5px] leading-6 font-bold text-jn-text">{row.name}</span>
            {versionTag && (
              <span className="shrink-0 rounded-full bg-jn-well px-2 py-[1px] font-mono text-[10.5px] font-semibold text-jn-text-3">
                {versionTag}
              </span>
            )}
            <StatusPill tone={statusTone} className="max-w-[180px] overflow-hidden">{statusLabel}</StatusPill>
          </div>
          <span className={cn("truncate font-mono text-[11px]", row.tone === "danger" ? "text-jn-danger" : "text-jn-text-3")} title={subtitle}>
            {subtitle}
          </span>
        </div>

        {row.toggle !== null && (
          <Switch
            checked={row.toggle === "on"}
            disabled={busy}
            label={row.toggle === "on" ? t("断开 {name}", { name: row.name }) : t("接入 {name}", { name: row.name })}
            onChange={(next) => { if (next) onWire(); else onUnwire() }}
          />
        )}

        <div className="relative">
          <IconButton icon="more" label={t("更多操作")} kind="ghost" size="sm" aria-expanded={menu} onClick={() => setMenu((value) => !value)} />
          {menu && (
            <div role="menu" className="absolute top-9 right-0 z-30 w-40 rounded-[14px] border border-jn-line bg-jn-surface p-1.5 shadow-jn-surface">
              <button type="button" role="menuitem" onClick={() => { setMenu(false); onToggleHidden() }}
                className="w-full rounded-[10px] px-2.5 py-1.5 text-left text-[12px] text-jn-text hover:bg-jn-well">
                {hidden ? t("在列表里显示") : t("从列表隐藏")}
              </button>
            </div>
          )}
        </div>

        <IconButton icon="close" label={t("关闭详情")} kind="surface" size="sm" onClick={onBack} />
      </div>

      {/* 官方新版本更新提醒条 */}
      {hasUpdate && latestTag && (
        <div className="flex flex-wrap items-center gap-2 rounded-[14px] border border-jn-warning/30 bg-jn-warning-soft/75 px-3 py-2">
          <Icon name="update" size="sm" className="shrink-0 text-jn-warning-ink" />
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            <span className="text-[12px] font-semibold text-jn-text">
              {versionTag
                ? t("检测到官方新版本 {from} → {to}", { from: versionTag, to: latestTag })
                : t("检测到官方新版本 {version}", { version: latestTag })}
            </span>
            <span className="truncate text-[11px] text-jn-text-2" title={version?.update_command ?? (version?.update_note ? translateDynamic(version.update_note) : undefined)}>
              {canAutoUpdate && version?.update_command
                ? `${translateDynamic(version.update_note)} · ${version.update_command}`
                : (version?.update_note ? translateDynamic(version.update_note) : t("请按官方文档升级"))}
            </span>
          </div>
          {canAutoUpdate && (
            <Button
              kind="primary"
              size="sm"
              icon={isUpdating ? "loading" : "update"}
              disabled={busy || Boolean(updatingAgent)}
              onClick={() => onUpdateAgent?.(row.agent)}
            >
              {isUpdating ? t("更新中…") : t("更新到 {version}", { version: latestTag })}
            </Button>
          )}
        </div>
      )}

      {/* 行 2：Relay 详情页签 + 工具快切 + 配置方案 */}
      <div className="flex flex-wrap items-center gap-2">
        {wired && !isDirectWired && <Tabs value={tab} onChange={onTab} items={tabs} />}
        <span className="min-w-0 flex-1" />
        {switchOptions && switchOptions.length > 1 && onSwitchAgent && (
          <SelectField
            label={t("切换工具")}
            variant="toolbar"
            width="xs"
            menuWidth={228}
            searchable={switchOptions.length > 6}
            value={row.agent}
            triggerLabel={t("切换工具")}
            onValueChange={(next) => { if (next !== row.agent) onSwitchAgent(next) }}
            options={switchOptions.map((item) => ({
              value: item.id,
              label: item.name,
              description: item.status,
            }))}
            className="h-8 border border-jn-line bg-jn-well px-2.5 text-[11.5px] font-semibold text-jn-text-2"
          />
        )}
        {wired && !isDirectWired && <ProfileMenu {...props} />}
      </div>
    </header>
  )
}
