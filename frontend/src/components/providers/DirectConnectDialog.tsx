import { useEffect, useMemo, useRef, useState } from "react"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { ConfirmShell } from "@/components/providers/AccountDialogs"
import { JoluButton } from "@/components/ui/JoluButton"
import { SelectField } from "@/components/ui/SelectField"
import { DiffView } from "@/components/agents/DiffView"
import { useI18n, translateDynamic } from "@/i18n"
import { Icon } from "@/icons"
import { isTauri } from "@/lib/api"
import {
  bridgeDirectionLabel,
  isBridgeCandidate,
  protocolShortName,
} from "@/lib/directSwitch"
import {
  connectionDirectCompatibility,
  directWiringApi,
  loadDirectPreflightNotices,
  type DirectCandidateDto,
} from "@/lib/directWiringApi"
import type { AgentDiscoveryDto, WiringPreviewDto, WiringStatusDto } from "@/lib/gatewayApi"
import { agentLabel, isDirectWired, isRelayWired } from "@/lib/gatewayPage"
import { connectionLogoId, connectionProviderEntry } from "@/lib/providerCatalog"
import { cn } from "@/lib/utils"
import type { Connection } from "@/types"

/** 供应商「账号管理」页签中的统一「直连到 Agent」弹窗：选择兼容主力 CLI、预览 Diff 并直接写入配置。 */
export function DirectConnectDialog({
  account,
  wiring,
  discovery = [],
  onClose,
  onDone,
}: {
  account: Connection
  wiring: WiringStatusDto[]
  discovery?: AgentDiscoveryDto[]
  onClose: () => void
  onDone: (message: string) => void
}) {
  const { t } = useI18n()
  const entry = connectionProviderEntry(account)
  const compatibilityList = useMemo(() => connectionDirectCompatibility(account), [account])
  const compatibleAgents = useMemo(() => compatibilityList.map((item) => item.agent), [compatibilityList])
  const [selectedAgent, setSelectedAgent] = useState<string>(() => {
    const alreadyDirect = wiring.find((w) => isDirectWired(w) && w.direct_connection_id === account.id)?.agent
    if (alreadyDirect && (compatibleAgents as string[]).includes(alreadyDirect)) return alreadyDirect
    const installed = compatibleAgents.find((a) => discovery.some((d) => d.agent === a && d.installed))
    return installed ?? compatibleAgents[0] ?? ""
  })
  const [candidate, setCandidate] = useState<DirectCandidateDto | null>(null)
  const [model, setModel] = useState(account.model ?? "")
  const [preview, setPreview] = useState<WiringPreviewDto | null>(null)
  const [previewError, setPreviewError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [submitError, setSubmitError] = useState<string | null>(null)
  const [preflightNotices, setPreflightNotices] = useState<string[] | null>(null)
  const confirmLock = useRef(false)

  useEffect(() => {
    setPreflightNotices(null)
    setSubmitError(null)
  }, [selectedAgent, account.id])

  useEffect(() => {
    if (!isTauri || !selectedAgent) return
    let alive = true
    directWiringApi
      .candidates(selectedAgent)
      .then((list) => {
        if (!alive) return
        const hit = list.find((c) => c.connection_id === account.id) ?? null
        setCandidate(hit)
        if (hit?.kind === "api") {
          setModel((prev) => prev || hit.default_model || hit.models[0] || "")
        } else {
          setModel("")
        }
      })
      .catch(() => { if (alive) setCandidate(null) })
    return () => { alive = false }
  }, [selectedAgent, account.id])

  useEffect(() => {
    if (!isTauri || !selectedAgent) return
    let alive = true
    setPreviewError(null)
    const modelArg = account.kind === "api" ? (model.trim() || null) : null
    directWiringApi
      .previewDirect(selectedAgent, account.id, modelArg)
      .then((next) => { if (alive) setPreview(next) })
      .catch((err) => { if (alive) { setPreview(null); setPreviewError(String(err)) } })
    return () => { alive = false }
  }, [selectedAgent, account.id, account.kind, model])

  const selectedWiring = wiring.find((w) => w.agent === selectedAgent) ?? null
  const selectedCompat = compatibilityList.find((item) => item.agent === selectedAgent) ?? null
  const isBridgeSelected = candidate ? isBridgeCandidate(candidate) : selectedCompat?.transport === "bridge"
  const isRelayNow = selectedWiring ? isRelayWired(selectedWiring) : false
  const canConfirm = Boolean(selectedAgent && !busy && isTauri && (candidate ? candidate.compatible : true))

  const confirm = async () => {
    if (!canConfirm || confirmLock.current) return
    confirmLock.current = true
    setBusy(true)
    setSubmitError(null)
    try {
      if (preflightNotices === null && selectedAgent === "gemini") {
        const notices = await loadDirectPreflightNotices("gemini")
        if (notices.length > 0) {
          setPreflightNotices(notices)
          return
        }
      }
      const modelArg = account.kind === "api" ? (model.trim() || null) : null
      const msg = await directWiringApi.setDirect(selectedAgent, account.id, modelArg)
      onDone(msg)
    } catch (err) {
      setSubmitError(String(err))
    } finally {
      confirmLock.current = false
      setBusy(false)
    }
  }

  return (
    <ConfirmShell
      title={preflightNotices !== null ? t("接入 {name} 前请确认", { name: agentLabel(selectedAgent) }) : t("直连到 Agent 工具")}
      subtitle={`${entry.name} · ${account.baseName}${account.masked ? ` · ${account.masked}` : ""}`}
      onClose={onClose}
      busy={busy}
      footer={
        preflightNotices !== null ? (
          <>
            <JoluButton variant="outline" disabled={busy} onClick={() => { setPreflightNotices(null); setSubmitError(null) }}>{t("取消")}</JoluButton>
            <JoluButton variant="primary" disabled={busy} onClick={() => void confirm()}>
              {busy && <Icon name="loading" size="xs" className="animate-spin" />}
              {t("仍然接入")}
            </JoluButton>
          </>
        ) : (
          <>
            <JoluButton variant="outline" disabled={busy} onClick={onClose}>{t("取消")}</JoluButton>
            <JoluButton variant="primary" disabled={!canConfirm} onClick={() => void confirm()}>
              {busy && <Icon name="loading" size="xs" className="animate-spin" />}
              {t("确认直连")}
            </JoluButton>
          </>
        )
      }
    >
      {preflightNotices !== null ? (
        <div className="flex flex-col gap-3">
          <div className="flex items-start gap-2.5 rounded-xl bg-jn-warning-soft px-3.5 py-3 text-xs leading-relaxed text-jn-text">
            <Icon name="warning" size="sm" className="mt-0.5 shrink-0 text-jn-warning" />
            <p className="whitespace-pre-line">{preflightNotices.map((notice) => translateDynamic(notice)).join("\n")}</p>
          </div>
          {submitError && <p role="alert" className="text-xs text-jn-danger">{submitError}</p>}
        </div>
      ) : (
        <>
      <div className="flex items-center gap-2 rounded-lg bg-jn-well px-3 py-2 text-xs text-jn-text">
        <PlatformLogo platform={connectionLogoId(account)} />
        <span className="min-w-0 flex-1 truncate font-medium">{account.name}</span>
        <span className="shrink-0 rounded-full bg-jn-surface px-2 py-0.5 text-[10.5px] text-jn-text-3">
          {account.kind === "api"
            ? (account.supportedProtocols?.length
                ? account.supportedProtocols.map((p) => protocolShortName(p)).join(" / ")
                : protocolShortName(account.protocol))
            : t("官方订阅")}
        </span>
      </div>

      {compatibilityList.length === 0 ? (
        <p className="text-xs text-jn-danger">{t("当前连接协议暂不支持直连任何主力 CLI，可通过「模型路由」Pool 转发使用。")}</p>
      ) : (
        <>
          <div className="flex flex-col gap-1.5">
            <span className="text-xs font-medium text-jn-text">{t("选择要直连的工具 *")}</span>
            <div className="grid grid-cols-2 gap-2">
              {compatibilityList.map(({ agent, transport }) => {
                const st = wiring.find((w) => w.agent === agent)
                const installed = discovery.length === 0 || discovery.some((d) => d.agent === agent && d.installed)
                const badge = st && isDirectWired(st)
                  ? (st.direct_connection_id === account.id ? t("已直连此连接") : t("已直连 · {name}", { name: st.direct_connection_name ?? "" }))
                  : st && isRelayWired(st)
                    ? t("当前走路由转发")
                    : installed ? t("未接入") : t("未检测到安装")
                return (
                  <button
                    key={agent}
                    type="button"
                    disabled={busy}
                    onClick={() => setSelectedAgent(agent)}
                    className={cn(
                      "jn-interactive flex flex-col items-start gap-1 rounded-xl border px-3 py-2 text-left",
                      selectedAgent === agent
                        ? "border-jn-primary bg-jn-primary-wash/60 text-jn-text"
                        : "border-jn-line bg-jn-well text-jn-text-2 hover:border-jn-mint-2",
                    )}
                  >
                    <div className="flex w-full items-center justify-between gap-1.5">
                      <span className="truncate text-[12.5px] font-semibold text-jn-text">{agentLabel(agent)}</span>
                      <span
                        className={cn(
                          "shrink-0 rounded-full px-1.5 py-0.5 text-[9.5px] font-bold",
                          transport === "bridge"
                            ? "bg-jn-info-soft text-jn-info"
                            : "bg-jn-primary-soft text-jn-primary-ink",
                        )}
                      >
                        {transport === "bridge" ? t("协议桥接") : t("原生离线")}
                      </span>
                    </div>
                    <span className="truncate text-[10.5px] text-jn-text-3">{badge}</span>
                  </button>
                )
              })}
            </div>
          </div>

          {isBridgeSelected && (
            <div className="flex items-start gap-2 rounded-[10px] bg-jn-info-soft px-3 py-2 text-[11.5px] leading-relaxed text-jn-text">
              <Icon name="connect" size="xs" className="mt-0.5 shrink-0 text-jn-info" />
              <div className="flex flex-col gap-0.5">
                <span className="font-semibold text-jn-info">
                  {t("单连接路由 · 协议转换（需保持 Jolu 运行）")}
                  {selectedCompat?.callerProtocol && selectedCompat?.upstreamProtocol
                    ? ` · ${bridgeDirectionLabel(selectedCompat.callerProtocol, selectedCompat.upstreamProtocol)}`
                    : ""}
                </span>
                <span className="text-jn-text-2">{t("若中转支持原生协议，编辑勾选后可离线直连")}</span>
              </div>
            </div>
          )}

          {isRelayNow && (
            <div className="flex items-start gap-2 rounded-[10px] bg-jn-warning-soft px-3 py-2 text-[11.5px] leading-relaxed text-jn-text">
              <Icon name="warning" size="xs" className="mt-0.5 shrink-0 text-jn-warning" />
              <span>{t("{agent} 当前正接入本地模型路由；确认直连后将自动先清理中转配置，再写入直连凭据（无需开启本地网关）。", { agent: agentLabel(selectedAgent) })}</span>
            </div>
          )}

          {account.kind === "api" && (
            <div className="flex flex-col gap-1.5">
              <span className="text-xs font-medium text-jn-text">{t("写入默认模型（可选）")}</span>
              <div className="flex gap-2">
                <input
                  value={model}
                  disabled={busy}
                  onChange={(e) => setModel(e.target.value)}
                  placeholder={candidate?.default_model || t("留空则沿用工具默认")}
                  spellCheck={false}
                  autoComplete="off"
                  className="jn-interactive h-9 min-w-0 flex-1 rounded-lg border border-jn-line bg-jn-well px-3 font-mono text-xs text-jn-text outline-none focus:border-jn-primary"
                />
                {candidate && candidate.models.length > 0 && (
                  <SelectField
                    variant="form"
                    width="md"
                    searchable={candidate.models.length > 6}
                    label={t("选取模型")}
                    triggerLabel={t("清单选取")}
                    value={candidate.models.includes(model) ? model : ""}
                    onValueChange={setModel}
                    options={candidate.models.map((m) => ({ value: m, label: m }))}
                    className="h-9"
                  />
                )}
              </div>
            </div>
          )}

          {candidate && !candidate.compatible && (
            <p role="alert" className="text-xs text-jn-danger">{translateDynamic(candidate.reason ?? t("该连接暂不可直连"))}</p>
          )}

          {previewError && <p className="text-xs text-jn-danger">{t("配置预览失败：{error}", { error: previewError })}</p>}
          {preview?.files.map((file) => (
            <DiffView
              key={file.path}
              file={file}
              caption={
                isBridgeSelected
                  ? t("将写入 {agent} 单连接桥接配置", { agent: agentLabel(selectedAgent) })
                  : t("将写入 {agent} 原生配置", { agent: agentLabel(selectedAgent) })
              }
            />
          ))}
        </>
      )}

      {(submitError || (candidate === null && !preview && !previewError && compatibleAgents.length > 0)) && (
        submitError ? <p role="alert" className="text-xs text-jn-danger">{submitError}</p> : null
      )}
        </>
      )}
    </ConfirmShell>
  )
}
