import { useEffect, useRef, useState } from "react"
import { Activity, CircleAlert, CircleCheck, Globe, Info, Link, Monitor, Network } from "lucide-react"
import { cn } from "@/lib/utils"
import { useI18n } from "@/i18n"
import { api, isTauri, type ProxyStatusDto } from "@/lib/api"
import { portError } from "@/lib/settingsPage"
import { settingsApi } from "@/lib/settingsApi"
import { PLATFORMS } from "@/lib/platforms"
import {
  NETWORK_MODES, diagnosisSummary, isNetworkDraft, latencyText, networkStatusLine, normalizeNetworkMode, probeStatus, proxyUrlError,
  type NetworkDiagnosisDto, type NetworkMode, type Tone,
} from "@/lib/networkSettings"
import { useSettings } from "@/hooks/useSettings"
import { useToast } from "@/components/ui/Toast"
import { Tip } from "@/components/ui/Tip"
import { ActionButton, Segmented, SettingsGroup, SettingsRow, Switch } from "./settingsUi"

type Cfg = ReturnType<typeof useSettings>
type SetDirty = (key: string, dirty: boolean) => void

const INPUT = "jn-interactive h-[34px] rounded-lg border border-jn-line bg-jn-surface px-3 text-xs text-jn-text outline-none placeholder:text-jn-text-3 focus-visible:border-jn-primary disabled:opacity-45"

const TONE_TEXT: Record<Tone, string> = { ok: "text-jn-primary-ink", danger: "text-jn-danger", muted: "text-jn-text-3" }

/** 网络与代理（画板 90 / 102）：应用联网方式、CLI 本地代理与连接诊断 */
export function NetworkSection({ cfg, setDirty }: { cfg: Cfg; setDirty: SetDirty }) {
  const { t } = useI18n()
  const toast = useToast()
  const s = cfg.settings
  const savedMode = normalizeNetworkMode(s.network_mode)
  // 草稿：手动代理在点「保存配置」前不生效；跟随系统 / 直连切换即保存
  const [mode, setMode] = useState<NetworkMode>(savedMode)
  const [urlDraft, setUrlDraft] = useState(s.network_proxy_url ?? "")
  useEffect(() => { setMode(savedMode) }, [savedMode])
  useEffect(() => { setUrlDraft(s.network_proxy_url ?? "") }, [s.network_proxy_url])

  const draft = isNetworkDraft(mode, urlDraft, s)
  useEffect(() => { setDirty("network-proxy", draft) }, [draft, setDirty])
  useEffect(() => () => setDirty("network-proxy", false), [setDirty])
  const urlError = mode === "manual" && urlDraft.trim() !== "" ? proxyUrlError(urlDraft) : null
  const disabled = !cfg.ready || cfg.isSaving("network")

  const choose = (next: NetworkMode) => {
    setMode(next)
    // 手动代理等「保存配置」；切回已保存的方式只是放弃草稿，不必重写设置
    if (next === "manual" || next === savedMode) return
    void cfg.setNetwork(next, null).then((saved) => {
      // 失败由页面顶部的错误条播报，界面回到已保存的方式
      if (!saved) { setMode(savedMode); return }
      toast.success(next === "direct" ? t("已切换为直连") : t("已切换为跟随系统"), t("额度查询与检查更新按新的联网方式发出"))
    })
  }
  const canSaveManual = !disabled && draft && !proxyUrlError(urlDraft)
  const saveManual = () => {
    if (!canSaveManual) return
    void cfg.setNetwork("manual", urlDraft.trim()).then((saved) => {
      if (!saved) return
      // 后端会规整地址（协议小写、去掉结尾的 /），用保存结果回填，避免一直显示草稿态
      const url = saved.network_proxy_url ?? ""
      setUrlDraft(url)
      toast.success(t("已切换为手动代理"), url)
    })
  }

  return (
    <>
      <SettingsGroup icon={Globe} title={t("应用联网")} desc={t("用于 Jolu 的额度查询与更新，不修改 CLI 配置。")}>
        <div className="flex h-12 items-center gap-3 border-t border-jn-line">
          <span className="flex-1 text-[13px] font-medium text-jn-text">{t("连接方式", undefined, "network")}</span>
          <Segmented
            label={t("连接方式", undefined, "network")}
            value={mode}
            disabled={disabled}
            items={NETWORK_MODES.map((item) => ({ value: item.value, label: t(item.label) }))}
            onChange={choose}
          />
        </div>
        {mode === "manual" ? (
          <div className="flex flex-col gap-2 pt-2 pb-3.5">
            <div className="flex items-center gap-2">
              <label className={cn("flex h-9 min-w-0 flex-1 items-center gap-2 rounded-lg border border-jn-line px-2.5 focus-within:border-jn-primary", urlError && "border-jn-danger")}>
                <Link aria-hidden className="size-[15px] shrink-0 text-jn-text-3" />
                <input
                  aria-label={t("代理地址")}
                  value={urlDraft}
                  disabled={disabled}
                  aria-invalid={!!urlError}
                  placeholder="http://127.0.0.1:7890"
                  spellCheck={false}
                  onChange={(e) => setUrlDraft(e.target.value)}
                  onKeyDown={(e) => { if (e.key === "Enter") saveManual() }}
                  className="min-w-0 flex-1 bg-transparent text-xs text-jn-text outline-none placeholder:text-jn-text-3 disabled:opacity-45"
                />
              </label>
              <ActionButton tone="soft" disabled={!canSaveManual} onClick={saveManual}>{t("保存配置")}</ActionButton>
            </div>
            {urlError
              ? <span role="alert" className="text-[11px] text-jn-danger">{urlError}</span>
              : <span className="text-[11px] text-jn-text-3">{urlDraft.trim() === "" ? t("填写代理服务地址，仅支持 http:// 或 https://") : networkStatusLine(mode, s, urlDraft)}</span>}
          </div>
        ) : (
          <div className="flex h-[42px] items-center gap-2 border-t border-jn-line text-[12px] text-jn-text-3">
            <Monitor aria-hidden className="size-3.5" />
            <span className="flex-1">{networkStatusLine(mode, s, urlDraft)}</span>
            <span className="text-[11px]">{t("切换后自动保存")}</span>
          </div>
        )}
      </SettingsGroup>

      <ProxyGroup cfg={cfg} setDirty={setDirty} />

      <DiagnosisPanel mode={mode} proxyUrl={mode === "manual" ? urlDraft.trim() : null} draft={draft} blocked={!!(mode === "manual" && proxyUrlError(urlDraft))} />

      <p className="text-[11px] text-jn-text-3">{t("官方订阅直连保持原方式；缺少延迟数据时显示「—」。")}</p>
    </>
  )
}

type DiagnosisState =
  | { phase: "idle" }
  | { phase: "running" }
  | { phase: "done"; result: NetworkDiagnosisDto; draft: boolean }
  | { phase: "error"; message: string }

/** 连接诊断（画板 90 / 102）：用当前草稿参数检测，不保存设置 */
function DiagnosisPanel({ mode, proxyUrl, draft, blocked }: { mode: NetworkMode; proxyUrl: string | null; draft: boolean; blocked: boolean }) {
  const { t } = useI18n()
  const [state, setState] = useState<DiagnosisState>({ phase: "idle" })
  // 每次检测一个序号；参数一变序号就过期，进行中的检测结果到达后直接丢弃
  const request = useRef(0)
  useEffect(() => { request.current++; setState({ phase: "idle" }) }, [mode, proxyUrl])

  const run = () => {
    const id = ++request.current
    setState({ phase: "running" })
    settingsApi.diagnoseNetwork(mode, proxyUrl)
      .then((result) => { if (request.current === id) setState({ phase: "done", result, draft }) })
      .catch((reason) => { if (request.current === id) setState({ phase: "error", message: String(reason) }) })
  }

  return (
    <div className="flex flex-col gap-2.5 rounded-xl bg-jn-surface p-4">
      <div className="flex items-center gap-2.5">
        <Activity aria-hidden className="size-[18px] shrink-0 text-jn-primary-ink" />
        <span className="flex min-w-0 flex-1 flex-col gap-1">
          <span className="text-[13px] font-medium text-jn-text">{t("连接诊断")}</span>
          <span className="text-[12px] text-jn-text-3">{t("检查当前网络配置和已连接供应商的连通性。")}</span>
        </span>
        <ActionButton
          icon={<Activity aria-hidden className="size-3.5" />}
          busy={state.phase === "running"}
          disabled={!isTauri || blocked}
          onClick={run}
        >
          {t("测试连接")}
        </ActionButton>
      </div>
      {state.phase === "idle" && (
        <div className="flex items-center gap-3 text-[12px] text-jn-text-3">
          <span>{t("尚未检测")}</span>
          <span className="text-[11px]">{t("检测不会发送模型请求")}</span>
        </div>
      )}
      {state.phase === "running" && <div role="status" className="text-[12px] text-jn-text-3">{t("正在检测…")}</div>}
      {state.phase === "error" && <div role="alert" className="text-[12px] text-jn-danger">{t("检测失败：{message}", { message: state.message })}</div>}
      {state.phase === "done" && <DiagnosisResult result={state.result} draft={state.draft} />}
    </div>
  )
}

function DiagnosisResult({ result, draft }: { result: NetworkDiagnosisDto; draft: boolean }) {
  const { t } = useI18n()
  const summary = diagnosisSummary(result)
  const allOk = summary.every((item) => item.tone === "ok")
  const StatusIcon = allOk ? CircleCheck : CircleAlert
  return (
    <div role="status" className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-[12px]">
        <StatusIcon aria-hidden className={cn("size-3.5", allOk ? "text-jn-primary-ink" : "text-jn-danger")} />
        {summary.map((item) => <span key={item.text} className={TONE_TEXT[item.tone]}>{item.text}</span>)}
        {result.proxy && !result.proxy.ok && result.proxy.error && <span className="text-jn-text-3">{result.proxy.error}</span>}
        <span className="text-[11px] text-jn-text-3">{draft ? t("草稿检测") : t("当前配置")}</span>
      </div>
      {/* 待确认：画板 102 只画了摘要行；逐个连接的结果按「名称 · 状态 · 延迟」一行一个列出 */}
      {result.endpoints.length > 0 && (
        <ul className="flex flex-col border-t border-jn-line">
          {result.endpoints.map((row, index) => {
            const status = probeStatus(row.probe)
            return (
              <li key={`${row.connection_name}-${index}`} className="flex h-8 items-center gap-3 border-b border-jn-line text-[12px] last:border-b-0">
                <span className="min-w-0 flex-1 truncate text-xs text-jn-text">
                  {row.connection_name}
                  <span className="ml-2 text-[12px] text-jn-text-3">{platformName(row.platform)}</span>
                </span>
                <span className={cn("max-w-[45%] truncate", TONE_TEXT[status.tone])}>{status.text}</span>
                <span className="w-14 shrink-0 text-right tabular-nums text-jn-text-3">{latencyText(row.probe)}</span>
              </li>
            )
          })}
        </ul>
      )}
    </div>
  )
}

function platformName(id: string): string {
  return PLATFORMS.find((platform) => platform.id === id)?.name ?? id
}

/** CLI 本地代理：开关即接管或还原；端口草稿不覆盖当前运行配置，点击应用后生效 */
function ProxyGroup({ cfg, setDirty }: { cfg: Cfg; setDirty: SetDirty }) {
  const { t } = useI18n()
  const toast = useToast()
  const [status, setStatus] = useState<ProxyStatusDto | null>(null)
  const [portDraft, setPortDraft] = useState(String(cfg.settings.proxy_port))
  const [busy, setBusy] = useState(false)
  const s = cfg.settings

  useEffect(() => {
    if (!isTauri) return
    let stopped = false
    api.proxyStatus().then((next) => { if (!stopped) setStatus(next) }).catch(() => {})
    return () => { stopped = true }
  }, [s.proxy_enabled, s.proxy_port])

  useEffect(() => { setPortDraft(String(s.proxy_port)) }, [s.proxy_port])

  const error = portError(portDraft)
  const changed = portDraft.trim() !== String(s.proxy_port)
  useEffect(() => { setDirty("proxy-port", changed) }, [changed, setDirty])
  useEffect(() => () => setDirty("proxy-port", false), [setDirty])

  const apply = (patch: { enabled?: boolean; fallback?: boolean; port?: number }) => {
    if (busy) return
    setBusy(true)
    const enabled = patch.enabled ?? s.proxy_enabled
    const fallback = patch.fallback ?? s.proxy_fallback_direct
    const port = patch.port ?? s.proxy_port
    void cfg.setProxy(port, enabled, fallback)
      .then((ok) => {
        // 失败由页面顶部的错误条播报，这里不重复出声
        if (!ok) return
        if (patch.enabled !== undefined) {
          if (enabled) toast.success(t("本地代理已启用 · 127.0.0.1:{port}", { port }), t("CLI 网关流量经本机转发并记录用时 / 首字"))
          else toast.success(t("已停止本地代理"), t("CLI 配置已还原直连"))
        } else if (patch.port !== undefined) {
          toast.success(t("监听端口已改为 {port}", { port }), enabled ? t("已按新端口重新接管") : t("启用本地代理后按此端口监听"))
        } else if (patch.fallback !== undefined) {
          toast.success(fallback ? t("已开启失败自动回退直连") : t("已关闭失败自动回退直连"))
        }
      })
      .finally(() => {
        setBusy(false)
        if (isTauri) api.proxyStatus().then(setStatus).catch(() => {})
      })
  }

  const disabled = !cfg.ready || busy
  // 端口被占用时后端会自动改用随机端口并落库；这里如实标出实际值，
  // 否则用户看到的永远是自己填的数字，看不出已经被替换。
  const portSwitched = s.proxy_enabled && !!status?.running && !!status.port && status.port !== s.proxy_port
  const runningNote = (() => {
    if (!s.proxy_enabled) return t("当前关闭 · 本地 Token 统计正常采集")
    if (status?.fallback_reason) return t("已自动回退直连：{reason}", { reason: status.fallback_reason })
    if (!status) return t("正在读取代理状态…")
    if (!status.running) return t("正在启动监听…")
    return t("运行中 · 127.0.0.1:{port}", { port: status.port })
  })()

  return (
    <SettingsGroup icon={Network} title={t("CLI 本地代理")} desc={t("转发适配的网关请求，采集首字与总耗时。")}>
      <SettingsRow
        className="min-h-[60px]"
        title={t("启用本地代理")}
        desc={runningNote}
        descClassName={status?.fallback_reason && s.proxy_enabled ? "text-jn-danger" : undefined}
        control={<Switch liquid label={t("启用本地代理")} on={s.proxy_enabled} disabled={disabled} onChange={(on) => apply({ enabled: on })} />}
      />
      <div className="flex flex-col gap-1.5 border-t border-jn-line py-3">
        <div className="flex items-center gap-5">
          <div className="flex min-w-0 flex-1 flex-col gap-1.5">
            <span className="text-[13px] font-medium text-jn-text">{t("监听端口")}</span>
            <span className="text-[12px] text-jn-text-3">
              {t("仅监听本机 127.0.0.1")}
              {portSwitched && (
                <span className="text-jn-danger">
                  {t(" · 端口 {configured} 被占用，实际使用 {actual}", { configured: s.proxy_port, actual: status.port })}
                </span>
              )}
            </span>
          </div>
          <input
            aria-label={t("监听端口")}
            inputMode="numeric"
            value={portDraft}
            disabled={disabled}
            aria-invalid={!!error}
            onChange={(e) => setPortDraft(e.target.value.replace(/[^\d]/g, ""))}
            className={cn(INPUT, "w-[100px]", error && "border-jn-danger")}
          />
          <ActionButton
            disabled={disabled || !changed || !!error}
            onClick={() => apply({ port: Number(portDraft) })}
          >
            {s.proxy_enabled ? t("应用并重启") : t("保存端口")}
          </ActionButton>
        </div>
        {error && changed && <span role="alert" className="text-right text-[12px] text-jn-danger">{error}</span>}
      </div>
      <SettingsRow
        className="min-h-[60px]"
        title={t("失败自动回退直连")}
        desc={t("连续 3 次上游不可达后，还原配置并停止代理。")}
        control={<Switch liquid label={t("失败自动回退直连")} on={s.proxy_fallback_direct} disabled={disabled} onChange={(on) => apply({ fallback: on })} />}
      />
      {s.proxy_enabled && status && (
        <div className="flex flex-col gap-1.5 border-t border-jn-line py-3">
          <span className="text-[12px] text-jn-text-3">{t("当前接管")}</span>
          <TakeoverRow name="Claude Code" taken={status.claude_taken_over} reason={status.claude_taken_over ? t("转发到 {upstream}", { upstream: status.claude_upstream ?? t("原上游") }) : t("官方直连或环境变量上游暂不支持接管")} />
          <TakeoverRow name="Codex" taken={status.codex_taken_over} reason={status.codex_taken_over ? t("转发到 {upstream}", { upstream: status.codex_upstream ?? t("原上游") }) : t("官方订阅暂不支持接管")} />
          {status.last_error && <span role="status" className="text-[12px] text-jn-danger">{t("最近转发错误：{error}", { error: status.last_error })}</span>}
        </div>
      )}
    </SettingsGroup>
  )
}

function TakeoverRow({ name, taken, reason }: { name: string; taken: boolean; reason: string }) {
  const { t } = useI18n()
  return (
    <div className="flex h-6 items-center gap-2 text-xs">
      <span className="flex-1 text-jn-text">{name}</span>
      <span className={cn("text-[12px]", taken ? "text-jn-primary-ink" : "text-jn-text-3")}>{taken ? t("已接管") : t("未接管")}</span>
      <Tip label={reason}>
        <span tabIndex={0} aria-label={reason} className="grid size-6 place-items-center rounded-md outline-none focus-visible:outline-2 focus-visible:outline-jn-primary">
          {taken ? <CircleCheck aria-hidden className="size-3.5 text-jn-primary-ink" /> : <Info aria-hidden className="size-3.5 text-jn-text-3" />}
        </span>
      </Tip>
    </div>
  )
}
