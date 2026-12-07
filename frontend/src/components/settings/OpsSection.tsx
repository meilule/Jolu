import { useEffect, useState } from "react"
import { Coffee, Moon, Send, Terminal } from "lucide-react"
import { useI18n } from "@/i18n"
import { isTauri, listenEvent } from "@/lib/api"
import { EVENTS, type WarmupOutcomeDto } from "@/lib/events"
import { settingsApi, type AgentVersionRow } from "@/lib/settingsApi"
import { useSettings } from "@/hooks/useSettings"
import { useToast } from "@/components/ui/Toast"
import {
  OTLP_SCOPE_NOTICE,
  canRunAgentUpdate,
  formatAgentUpdateToast,
  formatVersionTag,
  hasRunnableUpdate,
  isAgentUpdateAvailable,
  normalizeWarmupHour,
  otlpEndpointHint,
  versionLabel,
  warmupStateText,
} from "@/lib/opsSettings"
import { ActionButton, SettingsGroup, SettingsRow, Switch } from "./settingsUi"

/**
 * 运维项（批次 G §3.12）：保持唤醒、每日 warm-up、OTLP 用量导出、Agent 版本。
 *
 * 待确认：`Jolu.pen` 模块 G（画板 86–103）没有覆盖这四项，按既有 `SettingsGroup` 布局
 * 挂在设置页末尾，画板补齐后再定稿。
 *
 * 三个开关的默认值都是「关」，理由各不相同但都在界面上写明：
 * - 保持唤醒改的是系统电源策略；
 * - warm-up 会真实消耗额度；
 * - OTLP 导出会把用量数据送出本机（只送聚合值）。
 */
export function OpsSection() {
  const { t } = useI18n()
  const cfg = useSettings()
  const toast = useToast()
  const settings = cfg.settings
  const [busy, setBusy] = useState<string | null>(null)
  const [versions, setVersions] = useState<AgentVersionRow[] | null>(null)
  const [versionsLoading, setVersionsLoading] = useState(false)
  const [versionsError, setVersionsError] = useState<string | null>(null)
  const [updatingAgent, setUpdatingAgent] = useState<string | null>(null)
  const [hourDraft, setHourDraft] = useState<string>(String(settings.warmup_hour ?? 9))
  const [endpointDraft, setEndpointDraft] = useState<string>(settings.otlp_endpoint ?? "")
  const [exporting, setExporting] = useState(false)
  const disabled = !cfg.ready || !isTauri

  // 后端广播新设置后，把草稿对齐（用户没在编辑时直接覆盖）
  useEffect(() => {
    setHourDraft(String(settings.warmup_hour ?? 9))
    setEndpointDraft(settings.otlp_endpoint ?? "")
  }, [settings.warmup_hour, settings.otlp_endpoint])

  // 最近一次 warm-up 结果：挂载时读一次，之后跟 warmup-finished 更新。失败不记日期、会重试，
  // 不单独记就在界面上完全看不到（无画板，状态文案标「待确认」）
  const [lastWarmup, setLastWarmup] = useState<WarmupOutcomeDto | null>(null)
  useEffect(() => {
    if (!isTauri) return
    let disposed = false
    let off: (() => void) | null = null
    void settingsApi.warmupLastOutcome().then((last) => { if (!disposed) setLastWarmup(last) }).catch(() => {})
    void listenEvent(EVENTS.WARMUP_FINISHED, (last) => { if (!disposed) setLastWarmup(last) })
      .then((un) => { if (disposed) un(); else off = un })
    return () => { disposed = true; off?.() }
  }, [])

  const loadVersions = (force = false) => {
    if (!isTauri) return
    setVersionsError(null)
    setVersionsLoading(true)
    settingsApi.agentVersions({ checkLatest: true, force })
      .then(setVersions)
      .catch((reason) => {
        setVersions(null)
        setVersionsError(String(reason))
      })
      .finally(() => setVersionsLoading(false))
  }

  const updateAgent = async (row: AgentVersionRow) => {
    if (!isTauri || updatingAgent) return
    setUpdatingAgent(row.agent)
    try {
      const result = await settingsApi.agentUpdate(row.agent)
      toast.success(formatAgentUpdateToast(result))
      loadVersions(true)
    } catch (reason) {
      toast.danger(t("更新 {name} 失败", { name: row.name }), String(reason))
    } finally {
      setUpdatingAgent(null)
    }
  }

  const toggleKeepAwake = async (next: boolean) => {
    setBusy("keep-awake")
    try {
      await settingsApi.setKeepAwake(next)
      toast.success(next ? t("已开启保持唤醒") : t("已关闭保持唤醒"), next ? t("运行期间系统不会进入睡眠") : t("恢复系统默认电源策略"))
    } catch (reason) {
      toast.danger(t("保持唤醒设置未保存"), String(reason))
    } finally {
      setBusy(null)
    }
  }

  const toggleWarmup = async (next: boolean) => {
    setBusy("warmup")
    try {
      await settingsApi.setWarmup(next, normalizeWarmupHour(Number(hourDraft)))
      toast.success(next ? t("已开启每日 warm-up") : t("已关闭每日 warm-up"), next ? t("每天会在设定时间发一条最小请求") : t("不再自动发请求"))
    } catch (reason) {
      toast.danger(t("warm-up 设置未保存"), String(reason))
    } finally {
      setBusy(null)
    }
  }

  const saveHour = async () => {
    const hour = normalizeWarmupHour(Number(hourDraft))
    setHourDraft(String(hour))
    setBusy("hour")
    try {
      await settingsApi.setWarmup(settings.warmup_enabled === true, hour)
      toast.success(t("已更新触发时间"), t("每天 {hour}:00 之后触发一次", { hour }))
    } catch (reason) {
      toast.danger(t("触发时间未保存"), String(reason))
    } finally {
      setBusy(null)
    }
  }

  const saveEndpoint = async () => {
    const value = endpointDraft.trim()
    setBusy("endpoint")
    try {
      const next = await settingsApi.setOtlpEndpoint(value === "" ? null : value)
      setEndpointDraft(next.otlp_endpoint ?? "")
      toast.success(value === "" ? t("已关闭用量导出") : t("已保存导出端点"), value === "" ? t("用量不再离开本机") : otlpEndpointHint(next.otlp_endpoint))
    } catch (reason) {
      toast.danger(t("导出端点未保存"), String(reason))
    } finally {
      setBusy(null)
    }
  }

  const exportNow = async () => {
    const endpoint = (settings.otlp_endpoint ?? "").trim()
    if (endpoint === "") {
      toast.danger(t("还没有导出端点"), t("先在上面填写并保存一个 OTLP 端点"))
      return
    }
    setExporting(true)
    try {
      const result = await settingsApi.otlpExportUsage(endpoint, 1, null)
      toast.success(t("已导出近 1 天用量"), t("{points} 组平台/模型聚合值 → {endpoint}", { points: result.points, endpoint: result.endpoint }))
    } catch (reason) {
      toast.danger(t("导出失败"), String(reason))
    } finally {
      setExporting(false)
    }
  }

  const today = new Date().toLocaleDateString("sv-SE")

  return (
    <>
      <SettingsGroup
        icon={Moon}
        title={t("保持唤醒")}
        desc={t("运行期间不让系统进入睡眠，避免自动化任务被挂起。")}
      >
        <SettingsRow
          className="min-h-[76px]"
          title={t("保持系统唤醒")}
          desc={t("开启后 Jolu 在运行期间阻止系统睡眠（屏幕仍可关闭）。只影响本机电源策略，退出应用立刻恢复。非 Windows 系统不支持。")}
          control={
            <Switch liquid
              label={t("保持系统唤醒")}
              on={settings.keep_awake === true}
              disabled={disabled || busy === "keep-awake"}
              onChange={(next) => void toggleKeepAwake(next)}
            />
          }
        />
      </SettingsGroup>

      <SettingsGroup
        icon={Coffee}
        title={t("每日 warm-up")}
        desc={t("每天定时发一条最小请求保活订阅通道。默认关闭。")}
      >
        <SettingsRow
          className="min-h-[76px]"
          title={t("启用每日 warm-up")}
          desc={t(
            "会真实消耗额度：每天到点通过已接线的 Claude Code 或 Codex 发一句「Reply with just: ok」，跑成功才记为已完成，失败会留到下一次检查重试。当前状态：{state}。",
            { state: warmupStateText(settings.warmup_enabled === true, settings.warmup_last_date, today, lastWarmup) },
          )}
          control={
            <Switch liquid
              label={t("启用每日 warm-up")}
              on={settings.warmup_enabled === true}
              disabled={disabled || busy === "warmup"}
              onChange={(next) => void toggleWarmup(next)}
            />
          }
        />
        <SettingsRow
          className="min-h-[64px]"
          title={t("触发时间")}
          desc={t("本地时间整点，0–23。到点后第一次调度检查就会发出（检查间隔 30 秒）。")}
          control={
            <div className="flex items-center gap-1.5">
              <input
                value={hourDraft}
                onChange={(event) => setHourDraft(event.target.value)}
                inputMode="numeric"
                aria-label={t("warm-up 触发小时")}
                className="h-8 w-[64px] rounded-lg border border-jn-line bg-jn-surface px-2 text-center text-[12px] text-jn-text outline-none focus:border-jn-primary"
              />
              <span className="text-[11px] text-jn-text-3">{t("点", undefined, "hour")}</span>
              <ActionButton disabled={disabled || busy === "hour"} onClick={() => void saveHour()}>{t("保存")}</ActionButton>
            </div>
          }
        />
      </SettingsGroup>

      <SettingsGroup
        icon={Send}
        title={t("用量导出（OTLP）")}
        desc={t("把本机用量按 OTLP 指标推给自建的可观测端点。默认不导出。")}
      >
        <SettingsRow
          className="min-h-[76px]"
          title={t("OTLP 端点")}
          desc={t("{notice} 留空即关闭。", { notice: t(OTLP_SCOPE_NOTICE) })}
          control={
            <div className="flex items-center gap-1.5">
              <input
                value={endpointDraft}
                onChange={(event) => setEndpointDraft(event.target.value)}
                placeholder="http://localhost:4318"
                aria-label={t("OTLP 端点")}
                className="h-8 w-[220px] rounded-lg border border-jn-line bg-jn-surface px-2 text-[12px] text-jn-text outline-none focus:border-jn-primary"
              />
              <ActionButton disabled={disabled || busy === "endpoint"} onClick={() => void saveEndpoint()}>{t("保存")}</ActionButton>
            </div>
          }
        />
        <SettingsRow
          className="min-h-[64px]"
          title={t("立即导出近 1 天")}
          desc={otlpEndpointHint(settings.otlp_endpoint)}
          control={
            <ActionButton
              busy={exporting}
              disabled={disabled || !settings.otlp_endpoint}
              onClick={() => void exportNow()}
            >{t("立即导出")}</ActionButton>
          }
        />
      </SettingsGroup>

      <SettingsGroup
        icon={Terminal}
        title={t("Agent 版本")}
        desc={t("检测各 Agent CLI 的本机版本与官方最新版；支持按原安装方式在 Jolu 内一键更新。")}
      >
        <div className="flex flex-col gap-2 border-t border-jn-line py-3.5">
          <div className="flex items-center justify-between">
            <span className="text-[11px] text-jn-text-3">
              {versions === null
                ? t("尚未检测", undefined, "ops")
                : (() => {
                    const foundCount = versions.filter((row) => row.found).length
                    const updateCount = versions.filter((row) => isAgentUpdateAvailable(row)).length
                    return updateCount > 0
                      ? t("已检测 {total} 个命令 · {found} 个已安装 · {updates} 个有官方新版本", { total: versions.length, found: foundCount, updates: updateCount })
                      : t("已检测 {total} 个命令 · {found} 个已安装", { total: versions.length, found: foundCount })
                  })()}
            </span>
            <ActionButton
              busy={versionsLoading}
              disabled={disabled || versionsLoading}
              onClick={() => loadVersions(versions !== null)}
            >
              {versions === null ? t("检测版本") : t("重新检测")}
            </ActionButton>
          </div>
          {versionsError && (
            <div className="rounded-lg bg-jn-danger-soft px-2.5 py-2 text-[9px] text-jn-danger">
              {t("检测失败：{error}", { error: versionsError })}
            </div>
          )}
          {versions !== null && (
            <div className="overflow-hidden rounded-lg border border-jn-line">
              <div className="grid grid-cols-[minmax(0,1fr)_130px_minmax(0,1.6fr)] items-center gap-2 bg-jn-surface px-2.5 py-1.5 text-[9px] font-medium text-jn-text-3">
                <span>Agent</span><span>{t("当前 / 最新")}</span><span>{t("升级方式")}</span>
              </div>
              {versions.map((row) => {
                const hasUpdate = isAgentUpdateAvailable(row)
                const canAuto = hasUpdate && canRunAgentUpdate(row)
                const latestTag = formatVersionTag(row.latest_version)
                return (
                  <div
                    key={row.agent}
                    className="grid grid-cols-[minmax(0,1fr)_130px_minmax(0,1.6fr)] items-center gap-2 border-t border-jn-line px-2.5 py-1.5 text-[11px]"
                  >
                    <span className="truncate text-jn-text" title={row.name}>{row.name}</span>
                    <span className="flex min-w-0 items-center gap-1 truncate">
                      <span className={row.found ? "text-jn-text" : "text-jn-text-3"}>{versionLabel(row)}</span>
                      {hasUpdate && latestTag && (
                        <span className="shrink-0 rounded-full bg-jn-warning-soft px-1.5 py-px font-mono text-[9px] font-semibold text-jn-warning-ink">
                          → {latestTag}
                        </span>
                      )}
                      {row.found && !hasUpdate && latestTag && (
                        <span className="shrink-0 text-[9px] text-jn-text-3">{t("最新")}</span>
                      )}
                    </span>
                    <div className="flex min-w-0 items-center justify-between gap-2">
                      {hasRunnableUpdate(row) ? (
                        <code className="min-w-0 flex-1 truncate font-mono text-[9px] text-jn-text" title={row.update_command ?? ""}>
                          {row.update_command}
                        </code>
                      ) : (
                        <span className="min-w-0 flex-1 truncate text-[9px] text-jn-text-3" title={row.update_note}>{row.update_note}</span>
                      )}
                      {canAuto && (
                        <ActionButton
                          busy={updatingAgent === row.agent}
                          disabled={disabled || Boolean(updatingAgent)}
                          onClick={() => void updateAgent(row)}
                        >
                          {t("更新")}
                        </ActionButton>
                      )}
                    </div>
                  </div>
                )
              })}
            </div>
          )}
        </div>
      </SettingsGroup>
    </>
  )
}
