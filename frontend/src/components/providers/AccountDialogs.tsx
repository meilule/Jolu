import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { ModelPicker } from "@/components/providers/ConnectDialog"
import { ProtocolUrlsField, SupportedProtocolsField } from "@/components/providers/ConnectionFields"
import { cleanProtocolUrls } from "@/components/providers/useConnectionDraft"
import { JoluButton } from "@/components/ui/JoluButton"
import { SelectField } from "@/components/ui/SelectField"
import { useI18n } from "@/i18n"
import { Icon, UI_ICONS } from "@/icons"
import { isTauri } from "@/lib/api"
import {
  API_PROTOCOLS,
  canStartVerify,
  connectionLogoId,
  connectionProviderEntry,
  connectionProviderId,
  editSaveState,
  fallsBackToManualModel,
  modelBusyAfter,
  modelFetchErrorText,
  requestGate,
  validateConnectionName,
  type ApiProtocol,
  type ModelBusy
} from "@/lib/providerCatalog"
import { providersApi } from "@/lib/providersApi"
import { cn } from "@/lib/utils"
import type { Connection } from "@/types"
import { Checkbox, Dialog as UiDialog } from "@/ui"
import { useEffect, useRef, useState, type ReactNode } from "react"
import { BillingEditSection, parseBillingMultiplier, type BillingMode } from "./BillingEditSection"
import { QuotaExtrasSection } from "./QuotaExtrasSection"

const { check: Check, danger: CircleAlert, loading: LoaderCircle, refresh: RefreshCw } = UI_ICONS

export function ConfirmShell({ title, subtitle, children, footer, onClose, busy }: {
  title: string
  subtitle: string
  children: ReactNode
  footer: ReactNode
  onClose: () => void
  busy: boolean
}) {
  return (
    <UiDialog
      open
      onOpenChange={(open) => { if (!open && !busy) onClose() }}
      preventClose={busy}
      width="md"
      title={title}
      description={subtitle}
      actions={footer}
    >
      {children}
    </UiDialog>
  )
}

export function useConfirm(onConfirm: () => Promise<void>) {
  const lock = useRef(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const run = async () => {
    if (lock.current) return
    lock.current = true
    setBusy(true)
    setError(null)
    try { await onConfirm() } catch (reason) { setError(String(reason)) } finally { lock.current = false; setBusy(false) }
  }
  return { busy, error, run }
}

export const NONE = "__none__"

/** S-06 ③ 删除账号弹窗：含当前使用替代选择 + 模型池分级影响提示 */
export function RemoveDialog({
  account,
  current,
  alternatives,
  poolRemainingCount,
  islandUsers,
  directAgents = [],
  onClose,
  onConfirm,
}: {
  account: Connection
  current: boolean
  alternatives: Connection[]
  poolRemainingCount: number | null
  islandUsers: string[]
  directAgents?: readonly string[]
  onClose: () => void
  onConfirm: (replacement: string | null) => Promise<void>
}) {
  const { t } = useI18n()
  const entry = connectionProviderEntry(account)
  const [replacement, setReplacement] = useState<string>(alternatives[0]?.id ?? "")
  const confirm = useConfirm(() => onConfirm(current && replacement ? replacement : null))
  return (
    <ConfirmShell
      title={current ? t("删除正在使用的账号？") : account.kind === "api" ? t("删除 API Key 账号？") : t("删除订阅账号？")}
      subtitle={`${entry.name} · ${account.baseName}`}
      onClose={onClose}
      busy={confirm.busy}
      footer={
        <>
          <JoluButton variant="outline" disabled={confirm.busy} onClick={onClose}>{t("取消")}</JoluButton>
          <JoluButton variant="danger" disabled={confirm.busy} onClick={() => void confirm.run()}>
            {confirm.busy && <LoaderCircle aria-hidden className="animate-spin" />}
            {current && replacement ? t("删除并切换") : t("删除账号")}
          </JoluButton>
        </>
      }
    >
      <p className="text-xs leading-relaxed text-jn-text">
        {current
          ? t("删除后，此账号将从 Jolu 移除。选择替代账号后，{name} 会使用新的连接。", { name: entry.name })
          : account.kind === "api"
            ? t("将移除本地连接配置及保存的凭据。远端 API Key 仍然有效，需要停用时请到供应商后台撤销。")
            : t("将从 Jolu 移除此连接及保存的凭据，不会注销远端账号。历史统计保留。")}
      </p>

      {current && (
        <div className="flex flex-col gap-1.5">
          <SelectField
            variant="form"
            width="full"
            label={t("替代账号")}
            value={replacement || NONE}
            onValueChange={(value) => setReplacement(value === NONE ? "" : value)}
            className="border border-jn-line bg-jn-well text-jn-text hover:bg-jn-track"
            options={[
              ...alternatives.map((a) => ({ value: a.id, label: `${a.baseName} · ${a.kind === "api" ? "API Key" : t("官方订阅", undefined, "accounts")}` })),
              { value: NONE, label: t("暂不使用 {name}", { name: entry.name }) },
            ]}
          />
          <span className="text-[12px] text-jn-text-3">{t("也可选择「暂不使用 {name}」。不会注销远端账号。", { name: entry.name })}</span>
        </div>
      )}

      {poolRemainingCount !== null && (
        poolRemainingCount > 0 ? (
          <div className="flex items-center gap-2 rounded-[11px] bg-jn-primary-wash px-3 py-2 text-[11.5px] leading-relaxed text-jn-primary-ink">
            <Icon name="shield" size="sm" className="shrink-0 text-jn-primary" />
            <span>{t("有替补不中断：删除后 {name} 模型池仍有 {count} 个账号/Key 继续服务，正在进行的对话不掉线。", { name: entry.name, count: poolRemainingCount })}</span>
          </div>
        ) : (
          <div className="flex items-center gap-2 rounded-[11px] bg-jn-warning-soft px-3 py-2 text-[11.5px] leading-relaxed text-jn-text">
            <Icon name="warning" size="sm" className="shrink-0 text-jn-warning" />
            <span>{t("这是 {name} 模型池最后 1 个可用来源：删除后对应模型将从模型池下架，已选该模型的 Agent 需重新指定。", { name: entry.name })}</span>
          </div>
        )
      )}

      {directAgents.length > 0 && (
        <div className="flex items-start gap-2 rounded-[11px] bg-jn-warning-soft px-3 py-2 text-[11.5px] leading-relaxed text-jn-text">
          <Icon name="warning" size="sm" className="mt-0.5 shrink-0 text-jn-warning" />
          <span>
            {t("以下工具正在直连此连接：{agents}。删除后将自动还原它们的原生配置（订阅账号则会解除托管）。", { agents: directAgents.join(t("、")) })}
          </span>
        </div>
      )}

      {islandUsers.length > 0 && (
        <p className="rounded-lg bg-jn-well px-3 py-2 text-[12px] text-jn-text-3">
          {t("受影响：{users}正在显示此账号，删除后需重新选择连接。", { users: islandUsers.join(t("、")) })}
        </p>
      )}
      {confirm.error && <p role="alert" className="text-xs text-jn-danger">{confirm.error}</p>}
    </ConfirmShell>
  )
}

export interface EditSavePayload {
  name: string
  baseUrl: string | null
  secret: string | null
  model: string | null
  protocol: ApiProtocol | null
  supportedProtocols: ApiProtocol[] | null
  protocolUrls: Partial<Record<ApiProtocol, string>> | null
  models: string[] | null
  billing: { mode: BillingMode; multiplier: number } | null
  syncDirect: boolean
  coreChanged: boolean
}

function sameProtocols(a: readonly ApiProtocol[], b: readonly ApiProtocol[]): boolean {
  return a.length === b.length && a.every((v, i) => v === b[i])
}

function sameProtocolUrls(
  a: Partial<Record<ApiProtocol, string>>,
  b: Partial<Record<ApiProtocol, string>>,
  selected: readonly ApiProtocol[],
): boolean {
  const cleanA = cleanProtocolUrls(a, selected) ?? {}
  const cleanB = cleanProtocolUrls(b, selected) ?? {}
  const keysA = Object.keys(cleanA) as ApiProtocol[]
  const keysB = Object.keys(cleanB) as ApiProtocol[]
  return keysA.length === keysB.length && keysA.every((k) => cleanA[k] === cleanB[k])
}

export function EditDialog({ account, others, directAgents = [], onClose, onSave, routing, onBillingOverridesChanged }: {
  account: Connection
  routing: ReactNode
  onBillingOverridesChanged: () => void
  others: Connection[]
  directAgents?: readonly string[]
  onClose: () => void
  onSave: (payload: EditSavePayload) => Promise<void>
}) {
  const { t } = useI18n()
  const entry = connectionProviderEntry(account)
  const isApi = account.kind === "api"
  const isCustom = account.platformId === "custom"
  const isMultiProtoApi = isApi && (
    isCustom
    || ["mimo", "minimax", "codearts", "ollama"].includes(account.platformId)
    || (account.supportedProtocols?.length ?? 0) > 1
    || Object.keys(account.protocolUrls ?? {}).length > 0
  )
  const baseLocked = Boolean(entry.baseUrl?.locked && !isCustom)
  const initialProto: ApiProtocol = account.protocol ?? "openai"
  const initialSupported: ApiProtocol[] = account.supportedProtocols?.length ? [...account.supportedProtocols] : [initialProto]

  const [name, setName] = useState(account.baseName)
  const [baseUrl, setBaseUrl] = useState(account.baseUrl ?? "")
  const [replacing, setReplacing] = useState(false)
  const [secret, setSecret] = useState("")
  const [model, setModel] = useState(account.model ?? "")
  const [modelReady, setModelReady] = useState(false)
  const [fetchedModels, setFetchedModels] = useState<string[] | null>(null)
  const [protocol, setProtocol] = useState<ApiProtocol>(initialProto)
  const [supportedProtocols, setSupportedProtocols] = useState<ApiProtocol[]>(initialSupported)
  const [protocolUrls, setProtocolUrls] = useState<Partial<Record<ApiProtocol, string>>>(() => ({ ...(account.protocolUrls ?? {}) }))
  const [syncDirect, setSyncDirect] = useState(true)
  const [billingMode, setBillingMode] = useState<BillingMode>(account.billingMode ?? "auto")
  const [multDraft, setMultDraft] = useState(String(account.priceMultiplier ?? 1))

  const nameError = validateConnectionName(name, others, connectionProviderId(account) ?? account.platformId, account.kind)
  const newSecret = replacing ? secret.trim() : ""
  const trimmedBase = baseUrl.trim().replace(/\/+$/, "")
  const initialBase = (account.baseUrl ?? "").trim().replace(/\/+$/, "")
  const urlError = isApi && baseUrl.trim() && !/^https?:\/\/[^\s/]+/i.test(baseUrl.trim()) ? t("请输入完整地址，例如 https://api.example.com/v1") : null
  const protoUrlError = isMultiProtoApi && supportedProtocols.some((p) => {
    const v = protocolUrls[p]?.trim()
    return Boolean(v) && !/^https?:\/\/[^\s/]+/i.test(v!)
  })
  const save = editSaveState({
    platformId: account.platformId, kind: account.kind, nameChanged: name.trim() !== account.baseName,
    nameValid: !nameError, newSecret, model, modelReady,
  })
  const parsedMult = parseBillingMultiplier(multDraft)
  const effectiveMult = billingMode === "free" ? 1 : parsedMult.value
  const billingValid = billingMode === "free" || parsedMult.valid
  const billingDirty =
    billingMode !== (account.billingMode ?? "auto") ||
    (billingMode !== "free" && parsedMult.valid && Math.abs(parsedMult.value - (account.priceMultiplier ?? 1)) > 1e-6)
  const baseDirty = isApi && !baseLocked && trimmedBase !== initialBase
  const protoDirty = isMultiProtoApi && (protocol !== initialProto || !sameProtocols(supportedProtocols, initialSupported))
  const urlsDirty = isMultiProtoApi && !sameProtocolUrls(protocolUrls, account.protocolUrls ?? {}, supportedProtocols)
  const modelDirty = isApi && model.trim() !== (account.model ?? "").trim()
  const coreDirty = name.trim() !== account.baseName || Boolean(newSecret) || baseDirty || protoDirty || urlsDirty || modelDirty
  const customBaseNeedsModel = isCustom && isApi && baseDirty && !newSecret && !model.trim()
  const coreValid = !nameError && !urlError && !protoUrlError && !(isCustom && isApi && !trimmedBase) && !customBaseNeedsModel && (!newSecret || save.canSave)
  const canSubmit = billingValid && (coreDirty ? coreValid : billingDirty)
  const effectiveUrl = (protocolUrls[protocol]?.trim() || trimmedBase || initialBase)

  const confirm = useConfirm(() =>
    onSave({
      name: name.trim(),
      baseUrl: isApi ? (trimmedBase || null) : null,
      secret: newSecret || null,
      model: isApi ? (model.trim() || null) : null,
      protocol: isMultiProtoApi ? protocol : account.protocol,
      supportedProtocols: isMultiProtoApi ? supportedProtocols : null,
      protocolUrls: isMultiProtoApi ? (cleanProtocolUrls(protocolUrls, supportedProtocols) ?? {}) : null,
      models: fetchedModels,
      billing: billingDirty ? { mode: billingMode, multiplier: effectiveMult } : null,
      syncDirect,
      coreChanged: coreDirty,
    }),
  )
  return (
    <ConfirmShell
      title={t("编辑已保存的连接")}
      subtitle={`${entry.name} · ${account.kind === "api" ? "API Key" : t("订阅授权")}`}
      onClose={onClose}
      busy={confirm.busy}
      footer={
        <>
          <JoluButton variant="outline" disabled={confirm.busy} onClick={onClose}>{t("取消")}</JoluButton>
          <JoluButton variant="primary" disabled={confirm.busy || !canSubmit} onClick={() => void confirm.run()}>
            {confirm.busy && <LoaderCircle aria-hidden className="animate-spin" />}
            {t("保存")}
          </JoluButton>
        </>
      }
    >
      <label className="flex flex-col gap-[7px]">
        <span className="text-xs font-medium text-jn-text">{t("连接名称 *")}</span>
        <input value={name} onChange={(event) => setName(event.target.value)} spellCheck={false} autoComplete="off" className="jn-interactive h-10 rounded-lg border border-jn-line bg-jn-well px-3 text-[13px] text-jn-text outline-none focus:border-jn-primary" />
        {nameError && name !== account.baseName && <span className="text-[12px] text-jn-danger">{nameError}</span>}
      </label>
      {isApi && (
        <>
          {isMultiProtoApi && (
            <SupportedProtocolsField
              primary={protocol}
              selected={supportedProtocols}
              protocols={isCustom ? API_PROTOCOLS : ["openai", "anthropic"]}
              showAllPreset={isCustom}
              onChange={(nextSelected, nextPrimary) => {
                setSupportedProtocols(nextSelected)
                setProtocol(nextPrimary)
              }}
            />
          )}
          <label className="flex flex-col gap-[7px]">
            <span className="text-xs font-medium text-jn-text">{isCustom ? "Base URL *" : "Base URL"}</span>
            <input value={baseUrl} readOnly={baseLocked} onChange={(event) => setBaseUrl(event.target.value)} placeholder="https://api.example.com/v1" spellCheck={false} autoComplete="off" className={cn("jn-interactive h-10 rounded-lg border border-jn-line px-3 font-mono text-[13px] outline-none focus:border-jn-primary", baseLocked ? "bg-jn-surface text-jn-text-3" : "bg-jn-well text-jn-text")} />
            {urlError && <span className="text-[12px] text-jn-danger">{urlError}</span>}
          </label>
          {isMultiProtoApi && (
            <ProtocolUrlsField
              protocols={supportedProtocols}
              urls={protocolUrls}
              onChange={setProtocolUrls}
              defaultOpen={Object.keys(account.protocolUrls ?? {}).length > 0}
            />
          )}
          <div className="flex flex-col gap-[7px]">
            <span className="text-xs font-medium text-jn-text">API Key</span>
            {replacing ? (
              <input type="password" value={secret} onChange={(event) => { setSecret(event.target.value); setModelReady(false) }} placeholder={t("粘贴新的 API Key")} spellCheck={false} autoComplete="off" className="jn-interactive h-10 rounded-lg border border-jn-line bg-jn-well px-3 font-mono text-[13px] text-jn-text outline-none focus:border-jn-primary" />
            ) : (
              <div className="jn-interactive flex h-10 items-center justify-between rounded-lg border border-jn-line bg-jn-well px-3 text-[13px] text-jn-text-3">
                <span className="font-mono">{t("已保存 · {masked}", { masked: account.masked || "••••" })}</span>
                <JoluButton size="sm" variant="soft" className="h-7" onClick={() => setReplacing(true)}>{t("更换密钥")}</JoluButton>
              </div>
            )}
          </div>
        </>
      )}
      {save.needsModel && effectiveUrl ? (
        <CustomModelSection
          key={`${newSecret}:${protocol}:${effectiveUrl}`}
          baseUrl={effectiveUrl}
          secret={newSecret}
          protocol={protocol}
          model={model}
          onModel={(next, ready, list) => { setModel(next); setModelReady(ready); if (list) setFetchedModels(list) }}
        />
      ) : isApi && (
        <label className="flex flex-col gap-[7px]">
          <span className="text-xs font-medium text-jn-text">{t("默认模型")}</span>
          <input value={model} onChange={(event) => setModel(event.target.value)} placeholder={t("输入默认模型 ID（留空保持不变）")} spellCheck={false} autoComplete="off" className="jn-interactive h-10 rounded-lg border border-jn-line bg-jn-well px-3 font-mono text-[13px] text-jn-text outline-none focus:border-jn-primary" />
        </label>
      )}
      <BillingEditSection
        account={account}
        billingMode={billingMode}
        multDraft={multDraft}
        dirty={billingDirty}
        onBillingModeChange={setBillingMode}
        onMultDraftChange={setMultDraft}
        onChanged={onBillingOverridesChanged}
      />
      <QuotaExtrasSection
        account={account}
        onChanged={onBillingOverridesChanged}
        defaultExpanded={!account.hasQuotaExtras}
      />
      {directAgents.length > 0 && account.kind === "api" && (
        <div
          onClick={() => { if (!confirm.busy) setSyncDirect((v) => !v) }}
          className="jn-interactive flex cursor-pointer items-start gap-2.5 rounded-[12px] bg-jn-primary-wash px-3 py-2.5"
        >
          <span className="mt-0.5" onClick={(e) => e.stopPropagation()}>
            <Checkbox
              checked={syncDirect}
              disabled={confirm.busy}
              aria-label={t("保存后同步更新直连工具的配置")}
              onChange={setSyncDirect}
            />
          </span>
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            <span className="text-[12px] font-semibold text-jn-primary-ink">{t("保存后同步更新直连工具的配置")}</span>
            <span className="text-[11px] text-jn-text-2">
              {t("已直连：{agents}（若已在外部手动修改，将跳过并标出需同步提示）", { agents: directAgents.join(t("、")) })}
            </span>
          </div>
        </div>
      )}
      {routing}
      {coreDirty && save.reason && <p className="text-[12px] text-jn-text-3">{save.reason}</p>}
      {confirm.error && <p role="alert" className="text-xs text-jn-danger">{confirm.error}</p>}
    </ConfirmShell>
  )
}

export function CustomModelSection({ baseUrl, secret, protocol, model, onModel }: {
  baseUrl: string
  secret: string
  protocol: ApiProtocol
  model: string
  onModel: (model: string, ready: boolean, list?: string[]) => void
}) {
  const { t } = useI18n()
  const [models, setModels] = useState<string[]>([])
  const [fetchError, setFetchError] = useState<string | null>(null)
  const [manual, setManual] = useState(false)
  const [askVerify, setAskVerify] = useState(false)
  const [verifyResult, setVerifyResult] = useState<{ ok: boolean; text: string } | null>(null)
  const gate = useRef(requestGate()).current
  const [busy, setBusy] = useState<ModelBusy>("idle")
  const fetching = busy === "fetching"
  const verifying = busy === "verifying"
  const start = (kind: "fetching" | "verifying") => setBusy((b) => modelBusyAfter(b, { type: "start", kind }))
  const finish = (id: number) => {
    const current = gate.isCurrent(id)
    setBusy((b) => modelBusyAfter(b, { type: "end", current }))
  }

  useEffect(() => () => gate.invalidate(), [gate])

  const fetchModels = async () => {
    const id = gate.begin()
    start("fetching")
    setFetchError(null)
    setVerifyResult(null)
    try {
      const list = await providersApi.fetchRemoteModels("custom", baseUrl, secret, protocol)
      if (!gate.isCurrent(id)) return
      setModels(list)
      setManual(false)
      onModel(list.includes(model) ? model : "", list.includes(model), list)
    } catch (reason) {
      if (!gate.isCurrent(id)) return
      setFetchError(String(reason))
      if (fallsBackToManualModel(String(reason))) { setManual(true); onModel(model, false) }
    } finally {
      finish(id)
    }
  }

  const verify = async () => {
    if (!canStartVerify(busy)) return
    const id = gate.begin()
    const target = model.trim()
    setAskVerify(false)
    start("verifying")
    setVerifyResult(null)
    try {
      await providersApi.verifyCustomModel(baseUrl, secret, protocol, target)
      if (!gate.isCurrent(id)) return
      setVerifyResult({ ok: true, text: t("验证通过：服务已接受该模型的请求。") })
      onModel(target, true)
    } catch (reason) {
      if (!gate.isCurrent(id)) return
      setVerifyResult({ ok: false, text: String(reason) })
      onModel(target, false)
    } finally {
      finish(id)
    }
  }

  return (
    <div className="flex flex-col gap-2">
      {manual && fetchError && (
        <div role="alert" className="flex items-center gap-2.5 rounded-lg bg-jn-danger-soft px-2.5 py-2 text-[12px] text-jn-danger">
          <CircleAlert aria-hidden className="size-3.5 shrink-0" />
          <span className="min-w-0 flex-1 break-all">{modelFetchErrorText(fetchError)}</span>
        </div>
      )}
      <span className="text-xs font-medium text-jn-text">{manual ? t("模型 ID *") : t("默认模型 *")}</span>
      <div className="flex gap-2">
        {manual ? (
          <input
            value={model}
            disabled={verifying}
            onChange={(event) => { onModel(event.target.value, false); setVerifyResult(null) }}
            placeholder={t("输入服务支持的完整模型 ID")}
            aria-label={t("模型 ID")}
            spellCheck={false}
            autoComplete="off"
            className="jn-interactive h-10 min-w-0 flex-1 rounded-lg border border-jn-line bg-jn-well px-3 font-mono text-[13px] text-jn-text outline-none placeholder:text-jn-text-3 focus:border-jn-primary disabled:opacity-60"
          />
        ) : (
          <ModelPicker models={models} value={models.length ? model : ""} onChange={(next) => onModel(next, true, models)} />
        )}
        {manual && (
          <JoluButton variant="outline" className="h-10 px-3" disabled={!model.trim() || !canStartVerify(busy) || !isTauri} onClick={() => setAskVerify(true)}>
            {verifying && <LoaderCircle aria-hidden className="animate-spin" />}
            {t("验证模型")}
          </JoluButton>
        )}
        <JoluButton variant="soft" className="h-10 w-[116px] px-3" disabled={fetching || !secret || !isTauri} onClick={() => void fetchModels()}>
          {fetching ? <LoaderCircle aria-hidden className="animate-spin" /> : <RefreshCw aria-hidden />}
          {models.length ? t("重新获取") : t("获取模型")}
        </JoluButton>
      </div>
      {askVerify && (
        <div role="alertdialog" aria-label={t("验证模型")} className="flex items-center gap-3 rounded-[10px] border border-jn-line bg-jn-surface px-4 py-2.5 text-xs text-jn-text">
          <span className="min-w-0 flex-1">{t("验证会向服务发送一次最小请求，可能产生少量 API 用量。")}</span>
          <JoluButton size="sm" variant="outline" onClick={() => setAskVerify(false)}>{t("取消")}</JoluButton>
          <JoluButton size="sm" variant="soft" disabled={!canStartVerify(busy)} onClick={() => void verify()}>{t("继续验证")}</JoluButton>
        </div>
      )}
      {fetching ? (
        <span role="status" className="flex items-center gap-1.5 text-[12px] text-jn-text-3">
          <LoaderCircle aria-hidden className="size-3 animate-spin" />{t("正在获取可用模型…")}
        </span>
      ) : verifyResult ? (
        <span role={verifyResult.ok ? "status" : "alert"} className={cn("text-[12px]", verifyResult.ok ? "text-jn-primary-ink" : "text-jn-danger")}>{verifyResult.text}</span>
      ) : fetchError && !manual ? (
        <span role="alert" className="text-[12px] text-jn-danger">{modelFetchErrorText(fetchError)}</span>
      ) : (
        <span className="text-[12px] text-jn-text-3">
          {manual ? t("模型接口不支持枚举时才展示。") : t("重新获取后再选择默认模型。")}
        </span>
      )}
    </div>
  )
}

export function PromoteDialog({ account, onClose, onConfirm }: { account: Connection; onClose: () => void; onConfirm: () => Promise<void> }) {
  const { t } = useI18n()
  const entry = connectionProviderEntry(account)
  const confirm = useConfirm(onConfirm)
  return (
    <ConfirmShell
      title={t("将「{name}」设为当前账号", { name: account.baseName })}
      subtitle={t("仅更改 {name} 的当前账号", { name: entry.name })}
      onClose={onClose}
      busy={confirm.busy}
      footer={
        <>
          <JoluButton variant="outline" disabled={confirm.busy} onClick={onClose}>{t("取消")}</JoluButton>
          <JoluButton variant="primary" disabled={confirm.busy} onClick={() => void confirm.run()}>
            {confirm.busy ? <LoaderCircle aria-hidden className="animate-spin" /> : <Check aria-hidden className="text-jn-on-primary" />}
            {t("设为当前")}
          </JoluButton>
        </>
      }
    >
      <div className="flex items-center gap-2 rounded-lg bg-jn-well px-3 py-2.5 text-xs text-jn-text">
        <PlatformLogo platform={connectionLogoId(account)} />
        {account.baseName} · {account.kind === "api" ? "API Key" : t("订阅授权")}
      </div>
      <p className="text-xs leading-relaxed text-jn-text">
        {account.kind === "api"
          ? t("新的连接可能按 API 用量计费。会写入本机 CLI 配置（原配置先备份）；已有会话是否支持切换取决于对应工具。")
          : t("切换后 {name} 使用此订阅账号，会写入本机 CLI 配置（原配置先备份）；已有会话是否支持切换取决于对应工具。", { name: entry.name })}
      </p>
      {confirm.error && <p role="alert" className="text-xs text-jn-danger">{confirm.error}</p>}
    </ConfirmShell>
  )
}
