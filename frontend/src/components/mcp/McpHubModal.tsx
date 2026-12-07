import { useEffect, useState } from "react"
import { i18nKey, useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import { mcpApi, type McpHubAgentStatusDto, type McpHubStateDto } from "@/lib/mcpApi"
import { mcpAgentDotClass, mcpDiscoveryHint } from "@/lib/mcpManager"
import { useToast } from "@/components/ui/Toast"
import { Icon } from "@/icons"
import { Button, Dialog, StatusPill } from "@/ui"

function agentStateMeta(item: McpHubAgentStatusDto, checked: boolean, hubEnabled: boolean): {
  label: string
  ctx?: string
  toneClass: string
} {
  if (!hubEnabled) {
    return checked
      ? { label: i18nKey("开启后接入"), toneClass: "text-jn-primary-ink" }
      : { label: i18nKey("保持直连"), toneClass: "text-jn-text-3" }
  }
  if (!checked) return { label: i18nKey("保持直连"), toneClass: "text-jn-text-3" }
  switch (item.state) {
    case "connected":
      return { label: i18nKey("已接入汇聚"), toneClass: "text-jn-primary-ink" }
    case "needs_approval":
      return { label: i18nKey("需工具内批准"), toneClass: "text-jn-warning" }
    case "gateway_offline":
      return { label: i18nKey("网关未运行"), toneClass: "text-jn-warning" }
    case "foreign_conflict":
      return { label: i18nKey("同名冲突 · 直连"), toneClass: "text-jn-warning" }
    case "pending":
      return { label: i18nKey("待写入入口"), toneClass: "text-jn-info" }
    case "error":
      return { label: i18nKey("配置异常", "mcp.hub"), ctx: "mcp.hub", toneClass: "text-jn-danger" }
    default:
      return { label: i18nKey("已接入汇聚"), toneClass: "text-jn-primary-ink" }
  }
}

/**
 * 网关汇聚接入与进程状态弹窗（M-07）：
 * - 网关未运行时提供琥珀色降级提示与一键「启动网关」；
 * - 展示全部已适配 Agent 的汇聚开关与状态（ZCode 也可经本地回环接入）；
 * - 每个接入的 Agent 标出工具怎么出现：完整列表、按需发现（第三期，待确认：无画板）或自带工具搜索；
 * - 展示后台共享进程状态与探测失败重试入口；
 * - 提供「关闭并切回直连」一键回滚恢复直连配置。
 */
export function McpHubModal({
  open,
  hub,
  onClose,
  onChanged,
}: {
  open: boolean
  hub: McpHubStateDto | null
  onClose: () => void
  onChanged: () => void
}) {
  const { t } = useI18n()
  const toast = useToast()
  const [selectedAgents, setSelectedAgents] = useState<Set<string>>(new Set())
  const [dirty, setDirty] = useState(false)
  const [busy, setBusy] = useState(false)
  const [startingGw, setStartingGw] = useState(false)
  const [busyServer, setBusyServer] = useState<string | null>(null)

  useEffect(() => {
    if (!open || !hub) return
    setSelectedAgents(new Set(hub.agents.filter((a) => a.enabled).map((a) => a.agent)))
    setDirty(false)
  }, [open, hub])

  if (!hub) return null

  const toggleAgent = (agent: string) => {
    setSelectedAgents((prev) => {
      const next = new Set(prev)
      if (next.has(agent)) next.delete(agent)
      else next.add(agent)
      return next
    })
    setDirty(true)
  }

  const handleApply = async (enableHub: boolean) => {
    setBusy(true)
    try {
      const list = [...selectedAgents]
      const res = await mcpApi.hubSet(enableHub, list)
      toast.success(
        enableHub ? t("网关汇聚配置已应用") : t("已关闭汇聚并切回直连"),
        enableHub
          ? t("已接入 {count} 个 Agent（改写前已自动备份）", { count: res.hub.connected_agents })
          : t("已移除汇聚入口并恢复各 MCP 直连配置（改写前已自动备份）"),
      )
      setDirty(false)
      onChanged()
      if (!enableHub) onClose()
    } catch (err) {
      toast.danger(t("应用汇聚配置失败"), err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  const handleStartGateway = async () => {
    setStartingGw(true)
    try {
      await mcpApi.startGateway()
      toast.success(t("已启动模型路由网关"), t("汇聚入口 http://127.0.0.1:{port}/mcp/jolu/hub/<agent> 已就绪", { port: hub.gateway_port }))
      onChanged()
    } catch (err) {
      toast.danger(t("启动网关失败"), err instanceof Error ? err.message : String(err))
    } finally {
      setStartingGw(false)
    }
  }

  const handleRestart = async (name: string) => {
    setBusyServer(`restart:${name}`)
    try {
      await mcpApi.restartProcess(name)
      toast.success(t("已重启 {name}", { name }), t("下次调用时将按最新配置拉起共享进程"))
      onChanged()
    } catch (err) {
      toast.danger(t("重启失败"), err instanceof Error ? err.message : String(err))
    } finally {
      setBusyServer(null)
    }
  }

  const handleRetryProbe = async (name: string) => {
    setBusyServer(`probe:${name}`)
    try {
      const res = await mcpApi.probeTools(name)
      toast.success(t("已检测到 {count} 个子工具", { count: res.tools.length }), t("{name} 工具清单已刷新", { name }))
      onChanged()
    } catch (err) {
      toast.danger(t("拉取工具失败"), err instanceof Error ? err.message : String(err))
    } finally {
      setBusyServer(null)
    }
  }

  const offlineDegraded = hub.enabled && !hub.gateway_running
  const nativeLabels = hub.agents.filter((a) => a.discovery === "native").map((a) => a.label)

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => { if (!next) onClose() }}
      width="lg"
      title={
        <span className="flex items-center gap-2">
          <span>{t("网关汇聚接入与进程状态")}</span>
          <StatusPill tone={!hub.enabled ? "muted" : offlineDegraded ? "warning" : "success"}>
            {!hub.enabled ? t("未开启") : offlineDegraded ? t("网关未运行") : t("运行中 · {count} 个共享进程", { count: hub.running_processes })}
          </StatusPill>
        </span>
      }
      description={
        <span className="font-mono text-[11px]">
          {hub.hub_url_template} · {t("局域网远端仅允许调用远程 HTTP MCP")}
        </span>
      }
      actions={
        <div className="flex w-full flex-wrap items-center justify-between gap-3">
          <span className="flex items-center gap-1.5 text-[11px] text-jn-text-3">
            <Icon name="shield" size="xs" className="shrink-0" />
            <span>{t("关闭汇聚将自动恢复各 MCP 的直连配置，改写前自动备份")}</span>
          </span>
          <div className="flex items-center gap-2">
            {hub.enabled && (
              <Button kind="ghost" size="md" disabled={busy} onClick={() => void handleApply(false)}>
                {t("关闭并切回直连")}
              </Button>
            )}
            {dirty || !hub.enabled ? (
              <Button kind="primary" size="md" icon="check" loading={busy} onClick={() => void handleApply(true)}>
                {hub.enabled ? t("保存接入变更") : t("开启网关汇聚")}
              </Button>
            ) : (
              <Button kind="primary" size="md" onClick={onClose}>{t("完成")}</Button>
            )}
          </div>
        </div>
      }
    >
      <div className="flex flex-col gap-3.5">
        {offlineDegraded && (
          <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-[14px] bg-jn-warning-soft px-3.5 py-2.5">
            <span className="flex min-w-0 items-center gap-2 text-xs font-semibold text-jn-warning">
              <Icon name="warning" size="sm" className="shrink-0" />
              <span>{t("模型路由网关当前未运行，已接入汇聚的工具暂不可调用（保持直连项不受影响）")}</span>
            </span>
            <Button kind="primary" size="sm" icon="play" loading={startingGw} onClick={() => void handleStartGateway()}>
              {t("启动网关")}
            </Button>
          </div>
        )}

        {/* Agent 汇聚接入开关矩阵 */}
        <section className="flex flex-col gap-2.5 rounded-[18px] bg-jn-well p-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-[12.5px] font-semibold text-jn-text">
              {t("Agent 汇聚接入（{selected} / {total}）", { selected: selectedAgents.size, total: hub.agents.length })}
            </span>
            <span className="text-[11px] text-jn-text-3">
              {t("均支持本地回环汇聚；取消勾选或存在同名 jolu-hub 时自动留在直连")}
            </span>
          </div>
          <p className="text-[11px] leading-4 text-jn-text-3">
            {nativeLabels.length > 0
              ? t("工具超过 {threshold} 个时，不会自己搜索工具的 Agent 只拿到 find_tools / call_tool 两个入口，按需查找后再调用；{agents} 自带工具搜索，照常拿完整列表。", { threshold: hub.on_demand_threshold, agents: nativeLabels.join(t("、")) })
              : t("工具超过 {threshold} 个时，不会自己搜索工具的 Agent 只拿到 find_tools / call_tool 两个入口，按需查找后再调用。", { threshold: hub.on_demand_threshold })}
          </p>
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
            {hub.agents.map((item) => {
              const checked = selectedAgents.has(item.agent)
              const meta = agentStateMeta(item, checked, hub.enabled)
              const hint = checked ? mcpDiscoveryHint(item) : null
              return (
                <button
                  key={item.agent}
                  type="button"
                  onClick={() => toggleAgent(item.agent)}
                  title={item.detail ?? item.path}
                  className={cn(
                    "flex h-[40px] items-center justify-between gap-2 rounded-[11px] px-3 text-left transition-colors",
                    checked ? "bg-jn-surface hover:bg-jn-surface/85" : "bg-jn-stage/80 hover:bg-jn-surface/70",
                  )}
                >
                  <span className="flex min-w-0 items-center gap-2">
                    <span aria-hidden className={cn("size-2 shrink-0 rounded-full", checked ? mcpAgentDotClass(item.agent) : "bg-jn-track")} />
                    <span className="flex min-w-0 flex-col">
                      <span className={cn("truncate text-xs", checked ? "font-semibold text-jn-text" : "font-medium text-jn-text-3")}>
                        {item.label}
                      </span>
                      {hint && (
                        <span className="truncate text-[10.5px] leading-[13px] text-jn-text-3" data-mcp-discovery={item.discovery}>
                          {hint}
                        </span>
                      )}
                    </span>
                  </span>
                  <span className={cn("shrink-0 text-[11px] font-medium", meta.toneClass)}>
                    {t(meta.label, undefined, meta.ctx)}
                  </span>
                </button>
              )
            })}
          </div>
        </section>

        {/* 后台共享进程与探测状态 */}
        <section className="flex flex-col gap-2 rounded-[18px] bg-jn-well p-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-[12.5px] font-semibold text-jn-text">{t("后台共享进程与工具探测")}</span>
            <span className="text-[11px] text-jn-text-3">{t("列工具 40s / 调用 50s 超时 · 闲置 10 分钟自动回收")}</span>
          </div>
          {hub.processes.length === 0 ? (
            <div className="rounded-[12px] bg-jn-surface px-3.5 py-3 text-xs text-jn-text-3">
              {t("当前没有设为「跟随网关汇聚」的已启用 MCP 条目。")}
            </div>
          ) : (
            <div className="flex max-h-[210px] flex-col gap-2 overflow-y-auto pr-0.5">
              {hub.processes.map((proc) => (
                <div key={proc.server} className="flex items-center justify-between gap-3 rounded-[12px] bg-jn-surface px-3.5 py-2.5">
                  <div className="flex min-w-0 flex-col gap-0.5">
                    <div className="flex items-center gap-2">
                      <span className="truncate font-mono text-xs font-semibold text-jn-text">{proc.server}</span>
                      <span className="text-[11px] text-jn-text-3">
                        {proc.tool_count > 0 ? t("{count} 个工具", { count: proc.tool_count }) : t("尚未检测工具")}
                      </span>
                    </div>
                    {proc.last_error ? (
                      <span className="truncate text-[11px] font-medium text-jn-danger" title={proc.last_error}>
                        {proc.last_error}
                      </span>
                    ) : (
                      <span className="truncate text-[11px] text-jn-text-3">
                        {proc.running
                          ? proc.transport === "stdio"
                            ? proc.pid
                              ? t("共享进程运行中（PID {pid}） · 今日转发 {calls} 次（不记敏感入参）", { pid: proc.pid, calls: proc.calls_today })
                              : t("共享进程运行中 · 今日转发 {calls} 次（不记敏感入参）", { calls: proc.calls_today })
                            : t("远程 HTTP 就绪 · 今日转发 {calls} 次（不记敏感入参）", { calls: proc.calls_today })
                          : t("待机中 · 首次被 Agent 调用时自动拉起")}
                      </span>
                    )}
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    {proc.last_error ? (
                      <Button
                        kind="soft"
                        size="sm"
                        icon="refresh"
                        loading={busyServer === `probe:${proc.server}`}
                        disabled={busyServer !== null}
                        onClick={() => void handleRetryProbe(proc.server)}
                      >
                        {t("重试")}
                      </Button>
                    ) : (
                      <Button
                        kind="ghost"
                        size="sm"
                        icon="retry"
                        loading={busyServer === `restart:${proc.server}`}
                        disabled={busyServer !== null}
                        onClick={() => void handleRestart(proc.server)}
                      >
                        {t("重启")}
                      </Button>
                    )}
                  </div>
                </div>
              ))}
            </div>
          )}
        </section>
      </div>
    </Dialog>
  )
}
