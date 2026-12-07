import { SelectField } from "@/components/ui/SelectField"
import { useI18n } from "@/i18n"
import { useBrowserAuthorization } from "@/hooks/useBrowserAuthorization"
import { OPENCODE_SERVICES } from "@/lib/providerCatalog"
import { useEffect, useId, useRef, useState, type ReactNode } from "react"
import * as Menu from "@radix-ui/react-dropdown-menu"
import { Check, ChevronDown, CircleAlert, CircleCheck, Eye, EyeOff, LoaderCircle, Search } from "lucide-react"
import { api, isTauri, type LoginDetectionDto } from "@/lib/api"
import { canLiveFetchModels, gatewayApi } from "@/lib/gatewayApi"
import { cn } from "@/lib/utils"
import { Collapse, useGlidePill } from "@/motion"
import {
  API_PROTOCOLS,
  canEnterManualModel,
  choiceSkipsRemoteFetch,
  findBaseUrlChoice,
  PROVIDERS,
  defaultMode,
  fallsBackToManualModel,
  filterModels,
  modeAfterPlatformSwitch,
  modelFetchErrorText,
  presetModelsFor,
  providerEditionSiblings,
  providerEntry,
  quotaExtrasKindForUrl,
  quotaSupportFor,
  showsModeTabs,
  singleModeReason,
  protocolBaseUrlHint,
  protocolLabel,
  validateConnectionName,
  type ApiProtocol,
  type ConnectMode,
  type ProviderId,
} from "@/lib/providerCatalog"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { useToast } from "@/components/ui/Toast"
import { Icon } from "@/icons"
import { Button, Checkbox, ConfirmDialog, Dialog as UiDialog, Tabs, Tag } from "@/ui"
import type { Connection, PlatformId } from "@/types"
import {
  QuotaExtrasDraftSection,
  emptyQuotaExtrasDraft,
  toQuotaExtrasPayload,
  type QuotaExtrasDraft,
} from "./QuotaExtrasSection"

export interface ConnectActions {
  connections: readonly Connection[]
  readLocal: (platform: string, kind: "auth" | "api", name?: string, edition?: string, serve?: boolean) => Promise<{ added: number; existing: number; warnings?: string[] }>
  add: (input: { platform: string; kind: "auth" | "api"; name: string; secret?: string | null; base_url?: string | null; model?: string | null; service?: string | null; protocol?: ApiProtocol | null; edition?: string | null; serve?: boolean; models?: string[] | null }) => Promise<void>
}

/**
 * 新建连接弹窗（Jolu.pen 画板 11 订阅 / 13 仅订阅 / 15–17 API Key）。
 * 订阅：检测本机登录 → 显示账号 → 保存；API Key：填写地址与密钥 → 获取模型 → 选择 → 保存（后端验证后入库）。
 * 自定义供应商（D-11）复用 API Key 结构，多一个「协议」选择；模型接口不可用时改为手填模型 ID，
 * 后端以「获取模型成功」或「手填模型」作为接口可达的依据，不查余额。
 */
export function ConnectDialog({ platform: initialPlatform, actions, onClose, onSaved }: {
  platform: ProviderId
  actions: ConnectActions
  onClose: () => void
  onSaved?: () => void
}) {
  const { t } = useI18n()
  const toast = useToast()
  const [provider, setProvider] = useState(initialPlatform)
  const entry = providerEntry(provider)
  const platform = entry.platformId
  const [service,setService]=useState<string>("opencode-go")
  const [mode, setMode] = useState<ConnectMode>(initialPlatform==="opencode"?"apiKey":defaultMode(entry))
  const [name, setName] = useState("")
  const [error, setError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const savingRef = useRef(false)
  // 订阅
  const [detecting, setDetecting] = useState(false)
  const [detection, setDetection] = useState<LoginDetectionDto | null>(null)
  const edition = entry.edition ?? "default"
  const loginRequest = useRef(0)
  const browser = useBrowserAuthorization(platform, edition, mode === "subscription")
  const actualDetection = browser.detection ?? detection
  // API Key
  const [baseUrl, setBaseUrl] = useState(entry.baseUrl?.value ?? "")
  const [secret, setSecret] = useState("")
  const [secretVisible, setSecretVisible] = useState(false)
  const [models, setModels] = useState<string[]>(() => presetModelsFor(entry, entry.baseUrl?.value ?? ""))
  const [model, setModel] = useState("")
  const [protocol, setProtocol] = useState<ApiProtocol>(entry.baseUrlChoices?.[0].protocol ?? "openai")
  const [fetching, setFetching] = useState(false)
  /** 每次地址 / 密钥变化或重新获取都递增；旧请求回来时直接丢弃，防止串到新地址 */
  const modelRequest = useRef(0)
  const [pendingPlatform, setPendingPlatform] = useState<ProviderId | null>(null)
  /** 模型列表为空或接口不支持枚举时，改为手动填写模型 ID（画板 27） */
  const [manualModel, setManualModel] = useState(false)
  const [modelError, setModelError] = useState<string | null>(null)
  const [askVerify, setAskVerify] = useState(false)
  const [verifying, setVerifying] = useState(false)
  const verifyingRef = useRef(false)
  const [verifyResult, setVerifyResult] = useState<{ ok: boolean; message: string } | null>(null)
  const [confirmDiscard, setConfirmDiscard] = useState(false)
  const [autoServe, setAutoServe] = useState(true)
  const [extrasDraft, setExtrasDraft] = useState<QuotaExtrasDraft>(emptyQuotaExtrasDraft)

  // 对话框卸载后，正在返回的获取 / 验证结果不再写入草稿。
  useEffect(() => () => { modelRequest.current++ }, [])

  const resetVerification = () => {
    verifyingRef.current = false
    setVerifying(false)
    setAskVerify(false)
    setVerifyResult(null)
  }

  const custom = platform === "custom"
  const multiProtoApi = custom || platform === "zcode" || platform === "mimo" || platform === "minimax" || platform === "codearts" || platform === "ollama"
  const presetApi = custom || platform === "mimo" || platform === "minimax" || platform === "codearts"
  const siblings = providerEditionSiblings(provider)
  const tabs = platform!=="opencode" && showsModeTabs(entry)
  const reason = singleModeReason(entry)
  const kind = mode === "subscription" ? "auth" : "api"
  const hasDraft = Boolean(name.trim() || secret.trim() || actualDetection || browser.pending)

  const switchPlatform = (next: ProviderId) => {
    if (savingRef.current) return
    const nextEntry = providerEntry(next)
    // 更换平台不携带原平台的密钥与检测结果（画板 29）
    modelRequest.current++
    setFetching(false)
    resetVerification()
    setProvider(next)
    ++loginRequest.current
    setDetecting(false)
    browser.cancel()
    setMode(modeAfterPlatformSwitch(entry, nextEntry, mode))
    setService("opencode-go")
    setName("")
    setDetection(null)
    const nextBaseUrl = nextEntry.baseUrl?.value ?? ""
    setBaseUrl(nextBaseUrl)
    setSecret("")
    setSecretVisible(false)
    setModels(presetModelsFor(nextEntry, nextBaseUrl))
    setModel("")
    setProtocol(nextEntry.baseUrlChoices?.[0].protocol ?? "openai")
    setManualModel(false)
    setModelError(null)
    setError(null)
    setPendingPlatform(null)
    setExtrasDraft(emptyQuotaExtrasDraft())
  }

  const detect = async () => {
    if (detecting || savingRef.current) return
    const request = ++loginRequest.current
    browser.cancel()
    setDetecting(true)
    setError(null)
    try {
      const result = await api.detectLocalLogin(platform, entry.edition)
      if (request === loginRequest.current) setDetection(result)
    } catch (reason) {
      if (request === loginRequest.current) { setDetection(null); setError(t("检测失败：{reason}", { reason: String(reason) })) }
    } finally {
      if (request === loginRequest.current) setDetecting(false)
    }
  }

  const invalidateModels = (nextBaseUrl?: string) => {
    modelRequest.current++
    resetVerification()
    const seeded = presetModelsFor(entry, nextBaseUrl ?? baseUrl)
    setModels(seeded)
    if (!manualModel) setModel((current) => (seeded.includes(current) ? current : ""))
    setModelError(null)
    setFetching(false)
  }

  const cancelFetch = () => {
    modelRequest.current++
    setFetching(false)
  }

  const fetchModels = async () => {
    const request = ++modelRequest.current
    resetVerification()
    setFetching(true)
    setModelError(null)
    try {
      const list = await api.fetchRemoteModels(platform, baseUrl.trim(), secret.trim(), multiProtoApi ? protocol : null)
      if (request !== modelRequest.current) return
      setModels(list)
      setManualModel(false)
      // 空列表或新列表不含原选择时不自动选中（画板 29）
      setModel((current) => (list.includes(current) ? current : ""))
      toast.success(t("已获取 {count} 个模型", { count: list.length }))
    } catch (reason) {
      if (request !== modelRequest.current) return
      // 失败就地说明，已填写内容保留（画板 27）
      const errText = String(reason)
      setModelError(errText)
      const fallback = presetModelsFor(entry, baseUrl)
      // 模型接口不可用时优先回退官方套餐预设清单，否则改为手填（画板 27）；密钥被拒时不改。
      if (multiProtoApi && !manualModel && fallsBackToManualModel(errText)) {
        if (fallback.length > 0) {
          setModels(fallback)
        } else {
          setManualModel(true)
          setModel("")
        }
      }
    } finally {
      if (request === modelRequest.current) setFetching(false)
    }
  }

  const verifyModel = async () => {
    if (verifyingRef.current || fetching || !model.trim() || !secret.trim() || !baseUrl.trim()) return
    const request = ++modelRequest.current
    verifyingRef.current = true
    setVerifying(true)
    setAskVerify(false)
    setVerifyResult(null)
    try {
      await api.verifyCustomModel(baseUrl.trim(), secret.trim(), protocol, model.trim())
      if (request === modelRequest.current) {
        setVerifyResult({ ok: true, message: t("验证通过：服务已接受该模型的请求。") })
        setModelError(null)
      }
    } catch (reason) {
      if (request === modelRequest.current) setVerifyResult({ ok: false, message: String(reason) })
    } finally {
      if (request === modelRequest.current) {
        verifyingRef.current = false
        setVerifying(false)
      }
    }
  }

  const nameError = mode === "apiKey" ? validateConnectionName(name, actions.connections, provider, kind) : null
  const urlError = baseUrl.trim() && !/^https?:\/\/[^\s/]+/i.test(baseUrl.trim()) ? t("请输入完整地址，例如 https://api.example.com/v1") : null
  const canSave = !saving && !nameError && (mode === "subscription"
    ? Boolean(actualDetection?.found) && !browser.pending && !detecting
    : Boolean(baseUrl.trim() && !urlError && secret.trim() && model.trim())
      && (platform !== "zcode" || (!fetching && !verifying && (!manualModel || verifyResult?.ok === true))))

  const canPool = kind === "api" || ["claude", "codex", "gemini", "grok", "opencode", "workbuddy", "qoder", "trae", "zcode", "croli", "mimo", "minimax", "codearts"].includes(platform)
  const peerCount = actions.connections.filter((c) => {
    if (!c.serve_enabled) return false
    if (provider === "custom") return Boolean(baseUrl.trim() && c.baseUrl && c.baseUrl.replace(/\/+$/, "") === baseUrl.trim().replace(/\/+$/, ""))
    return c.platformId === platform
  }).length

  const save = async () => {
    if (!canSave || savingRef.current) return
    savingRef.current = true
    setSaving(true)
    setError(null)
    const shouldServe = canPool && autoServe
    const entryName = t(entry.name)
    try {
      if (mode === "subscription") {
        if (browser.detection?.found) {
          const savedId = await browser.save("", shouldServe)
          if (shouldServe && savedId && canLiveFetchModels(platform, "auth")) {
            void gatewayApi.refreshModels(savedId).catch(() => {})
          }
          onSaved?.()
          toast.success(t("已连接 {name}", { name: entryName }), shouldServe ? t("已自动加入模型池参与轮替") : t("已保存账号，可继续添加同一供应商的其他账号"))
          onClose()
          return
        }
        const summary = await actions.readLocal(platform, "auth", undefined, entry.edition, shouldServe)
        if (!summary.added && !summary.existing) throw new Error(t("未读取到可保存的登录，请重新检测"))
        toast.success(summary.added ? t("已连接 {name}", { name: entryName }) : t("该账号已连接，无需重复添加"), summary.warnings?.join("；"))
      } else {
        const trimmedModel = model.trim()
        const savedModels = manualModel
          ? (trimmedModel ? [trimmedModel, ...models.filter((item) => item !== trimmedModel)] : null)
          : (models.length ? models : (trimmedModel ? [trimmedModel] : null))
        const extrasPayload = toQuotaExtrasPayload(quotaExtrasKindForUrl(baseUrl), extrasDraft)
        const existingIds = new Set(actions.connections.map((c) => c.id))
        await actions.add({
          platform,
          service: platform === "opencode" ? service : null,
          kind: "api",
          name: name.trim(),
          secret: secret.trim(),
          base_url: baseUrl.trim(),
          model: trimmedModel,
          protocol: multiProtoApi ? protocol : null,
          edition: entry.edition ?? null,
          serve: shouldServe,
          models: savedModels,
        })
        let extrasWarning: string | null = null
        if (extrasPayload && isTauri) {
          try {
            const after = await api.listConnections()
            const created = after.find((c) => !existingIds.has(c.id) && c.kind === "api" && c.name === name.trim())
            if (created) {
              await api.setConnectionQuotaExtras(created.id, extrasPayload)
            }
          } catch (extraErr) {
            extrasWarning = String(extraErr)
          }
        }
        if (extrasWarning) {
          toast.warn(t("已连接 {name}，但套餐额度凭据未生效", { name: entryName }), t("{warning}；可在「账号管理 → 编辑连接」重新配置", { warning: extrasWarning }))
        } else {
          toast.success(
            t("已连接 {name}", { name: entryName }),
            shouldServe
              ? (peerCount > 0
                  ? (extrasPayload
                      ? t("已加入模型池（与已有 {count} 个 {name} 连接自动轮替） · 已绑定套餐额度凭据", { count: peerCount, name: entryName })
                      : t("已加入模型池（与已有 {count} 个 {name} 连接自动轮替）", { count: peerCount, name: entryName }))
                  : (extrasPayload
                      ? t("已加入模型池 · 已绑定套餐额度凭据")
                      : t("已加入模型池")))
              : custom
                ? (manualModel ? t("模型 ID 为手动填写，未经模型接口验证；余额将在账号管理中独立查询") : t("已通过模型接口验证；余额将在账号管理中独立查询"))
                : t("接口可达已验证；模型调用权限与额度分别展示"),
          )
        }
      }
      onSaved?.()
      onClose()
    } catch (reason) {
      // 失败保留输入（画板 29）
      setError(String(reason))
    } finally {
      savingRef.current = false
      setSaving(false)
    }
  }

  return (
    <UiDialog
      open
      onOpenChange={(open) => {
        if (open || savingRef.current) return
        if (hasDraft) setConfirmDiscard(true)
        else onClose()
      }}
      preventClose={saving}
      width="lg"
      panelClassName="h-[min(660px,calc(100dvh-100px))]"
      title={custom ? t("新建自定义供应商连接") : mode === "subscription" ? t("新建订阅连接") : t("新建 API Key 连接")}
      description={
        mode === "subscription"
          ? t("读取官方客户端的当前登录，或在浏览器授权页切换账号；验证通过后即可保存。")
          : t("填写地址与密钥后获取模型，再从列表选择；保存时后端会验证。")
      }
      subheader={
        <fieldset disabled={saving} className="flex min-w-0 flex-col gap-3 border-0 p-0">
          <div className="flex h-10 items-center gap-2.5">
            <span className="grid size-8 place-items-center rounded-[10px] bg-jn-well"><PlatformLogo platform={provider} size={20} /></span>
            <span className="text-sm font-semibold text-jn-text">{t(entry.name)}</span>
            <span className="flex-1" />
            {!tabs && !custom && <Tag>{mode === "subscription" ? t("当前仅订阅") : t("当前仅 API Key")}</Tag>}
            <PlatformSwitcher
              current={provider}
              onPick={(next) => {
                if (savingRef.current) return
                if (next === provider) return
                if (hasDraft) setPendingPlatform(next)
                else switchPlatform(next)
              }}
            />
          </div>
          <Collapse open={Boolean(pendingPlatform)}>
            {pendingPlatform && (
              <div role="alert" className="flex items-center gap-3 rounded-[14px] border border-jn-line bg-jn-well px-4 py-2.5 text-xs text-jn-text">
                <span className="min-w-0 flex-1">{t("更换为 {name} 会清空已填写的内容与检测结果。", { name: t(providerEntry(pendingPlatform).name) })}</span>
                <Button size="sm" kind="ghost" disabled={saving} onClick={() => setPendingPlatform(null)}>{t("继续填写")}</Button>
                <Button size="sm" kind="soft" disabled={saving} onClick={() => switchPlatform(pendingPlatform)}>{t("更换平台")}</Button>
              </div>
            )}
          </Collapse>
          {(siblings.length > 1 || tabs) && (
            <div className="flex flex-wrap items-center gap-2.5">
              {siblings.length > 1 && (
                <Tabs
                  style="segment"
                  value={provider}
                  onChange={(next) => {
                    if (savingRef.current || next === provider) return
                    if (hasDraft) setPendingPlatform(next)
                    else switchPlatform(next)
                  }}
                  items={siblings.map((sibling) => ({ key: sibling.id, label: sibling.label }))}
                />
              )}
              {tabs && (
                <Tabs
                  style="segment"
                  value={mode}
                  onChange={(value) => {
                    if (!savingRef.current && value !== mode) {
                      invalidateModels()
                      setMode(value)
                      setError(null)
                    }
                  }}
                  items={[
                    { key: "subscription", label: t("订阅") },
                    { key: "apiKey", label: "API Key" },
                  ]}
                />
              )}
            </div>
          )}
          {!tabs && reason && <p className="text-xs text-jn-text-3">{reason}</p>}
        </fieldset>
      }
      actions={
        <>
          <Button kind="ghost" size="md" disabled={saving} onClick={() => (hasDraft ? setConfirmDiscard(true) : onClose())}>{t("取消")}</Button>
          <Button kind="primary" size="md" icon="check" loading={saving} disabled={!canSave} onClick={() => void save()}>
            {saving ? (mode === "apiKey" ? t("正在验证") : t("正在保存")) : t("保存连接")}
          </Button>
        </>
      }
    >
      <fieldset disabled={saving} className="flex min-w-0 flex-col gap-3.5 border-0 p-0">

            {mode === "subscription" ? (
              <Field label={t("账号")} hint={actualDetection?.found ? t("账号来自本机登录或官方授权，保存时自动识别。") : t("读取本地登录或完成浏览器授权后显示账号。")}>
                {(id) => <TextInput id={id} value={actualDetection?.account ?? ""} onChange={() => {}} readOnly placeholder={actualDetection?.found ? t("未获取账号标识") : t("尚未获取账号")} />}
              </Field>
            ) : (
              <Field label={custom ? t("名称 *") : t("连接名称 *")} hint={t("用于区分多个账号或服务，不影响供应商配置。")} error={name && nameError ? nameError : null}>
                {(id) => <TextInput id={id} value={name} onChange={setName} placeholder={custom ? t("例如：公司内部网关") : t("例如：工作 API")} />}
              </Field>
            )}

            {platform==="opencode" && <label className="text-xs text-jn-text">{t("模型服务")}<SelectField width="full" label={t("模型服务")} className="mt-2 h-10" value={service} options={OPENCODE_SERVICES.map(s=>({value:s.id,label:t(s.label)}))} onValueChange={value=>{const selected=OPENCODE_SERVICES.find(s=>s.id===value)!;setService(selected.id);setMode(selected.mode);setBaseUrl(selected.baseUrl);setSecret("");setDetection(null);invalidateModels()}} /></label>}
            {mode === "subscription" ? (
              <>
              <SubscriptionSection
                platform={platform}
                providerName={t(entry.name)}
                detecting={detecting || browser.pending}
                detection={actualDetection}
                onDetect={() => void detect()}
                browserPending={browser.pending}
                browserMessage={browser.message}
                browserLoginUrl={browser.loginUrl}
                browserSupported={browser.supported}
                browserReady={!!browser.detection?.found}
                onBrowser={() => { if (savingRef.current) return; ++loginRequest.current; setDetection(null); setError(null); void browser.start() }}
                tabs={tabs}
              />
              </>
            ) : (
              <>
                {(custom || platform === "mimo" || platform === "minimax" || platform === "codearts" || platform === "ollama") && (
                  <ProtocolPicker
                    value={protocol}
                    onChange={(next) => {
                      if (next === protocol) return
                      // 协议决定鉴权头，切换后已获取的模型作废
                      setProtocol(next)
                      invalidateModels()
                    }}
                  />
                )}
                {entry.baseUrlChoices && (
                  <label className="text-xs text-jn-text">
                    {t("服务套餐与协议")}
                    <SelectField
                      width="full"
                      label={t("服务套餐与协议")}
                      placeholder={t("自定义地址")}
                      className="mt-2 h-10"
                      value={findBaseUrlChoice(entry, baseUrl)?.value ?? ""}
                      options={entry.baseUrlChoices.map((c) => ({ value: c.value, label: t(c.label) }))}
                      onValueChange={(value) => {
                        const choice = entry.baseUrlChoices!.find((c) => c.value === value)!
                        setBaseUrl(choice.value)
                        setProtocol(choice.protocol)
                        setManualModel(false)
                        invalidateModels(choice.value)
                      }}
                    />
                  </label>
                )}
                {(() => {
                  const qs = quotaSupportFor(entry, baseUrl)
                  if (!qs) return null
                  const isConsoleOnly = qs === "console-only"
                  const text =
                    qs === "key-plan"
                      ? t("已内置套餐额度查询：保存此 API Key 后即可在账号管理与灵动岛查看实时额度窗口。")
                      : qs === "extras-aksk"
                        ? t("套餐通过此 API Key 推理；可在下方「套餐额度凭据（选填）」一并填入只读 IAM/CAM 密钥以实时查询套餐窗口。")
                        : qs === "extras-session"
                          ? t("套餐通过此 API Key 推理；可在下方「套餐额度凭据（选填）」绑定 StepFun 官网会话以实时查询 5h / 周 / 积分额度。")
                          : qs === "console-only"
                            ? t("该套餐通过专属地址 + API Key 直接推理（已预载官方套餐模型）；厂商官方暂未开放编程套餐余量查询接口，余量需在其云控制台查看。")
                            : t("支持凭此 API Key 自动查询官方钱包余额。")
                  return (
                    <div
                      className={cn(
                        "flex items-start gap-2 rounded-[10px] px-3 py-2 text-[11.5px] leading-relaxed",
                        isConsoleOnly ? "bg-jn-well text-jn-text-2" : "bg-jn-primary-wash/80 text-jn-primary-ink",
                      )}
                    >
                      <Icon name="shield" size="xs" className={cn("mt-0.5 shrink-0", isConsoleOnly ? "text-jn-text-3" : "text-jn-primary")} />
                      <span>{text}</span>
                    </div>
                  )
                })()}
                <Field label="Base URL *" hint={entry.baseUrl?.locked ? t("该服务限定官方地址，不开放编辑。") : undefined} error={urlError}>
                  {(id) => (
                    <TextInput
                      id={id}
                      value={baseUrl}
                      readOnly={platform==="opencode"?service!=="openai-compatible":entry.baseUrl?.locked}
                      onChange={(value) => { setBaseUrl(value); invalidateModels(value) }}
                      placeholder={t("请输入完整地址，例如 {hint}", { hint: custom ? protocolBaseUrlHint(protocol) : "https://api.example.com/v1" })}
                      mono
                    />
                  )}
                </Field>
                <Field label="API Key *" hint={t("默认隐藏；点击眼睛临时显示。")}>
                  {(id) => (
                    <TextInput
                      id={id}
                      value={secret}
                      onChange={(value) => { setSecret(value); invalidateModels() }}
                      // 离开输入区后恢复遮罩（画板 29）
                      onBlur={() => setSecretVisible(false)}
                      type={secretVisible ? "text" : "password"}
                      placeholder={t("粘贴 API Key")}
                      mono
                      trailing={
                        <button
                          type="button"
                          aria-label={secretVisible ? t("隐藏 API Key") : t("显示 API Key")}
                          onMouseDown={(event) => event.preventDefault()}
                          onClick={() => setSecretVisible((value) => !value)}
                          className="grid size-6 place-items-center rounded text-jn-text-3 hover:text-jn-text"
                        >
                          {secretVisible ? <Eye aria-hidden className="size-4" /> : <EyeOff aria-hidden className="size-4" />}
                        </button>
                      }
                    />
                  )}
                </Field>
                <div className="flex flex-col gap-2">
                  {custom && manualModel && modelError && !fetching && (
                    <div role="alert" className="flex items-center gap-2.5 rounded-lg bg-jn-danger-soft px-2.5 py-2 text-[12px] text-jn-danger">
                      <CircleAlert aria-hidden className="size-3.5 shrink-0" />
                      <span className="min-w-0 flex-1 break-all">{modelFetchErrorText(modelError)}</span>
                    </div>
                  )}
                  <span className="text-xs font-medium text-jn-text">{manualModel ? t("模型 ID *") : t("默认模型 *")}</span>
                  <div className="flex gap-2">
                    {manualModel ? (
                      <div className="min-w-0 flex-1">
                        <TextInput id="manual-model" value={model} disabled={fetching || verifying} onChange={(value) => { modelRequest.current++; resetVerification(); setModel(value) }} placeholder={t("输入服务支持的完整模型 ID")} mono />
                      </div>
                    ) : (
                      <ModelPicker models={models} value={model} onChange={setModel} />
                    )}
                    {fetching ? (
                      <Button kind="ghost" size="md" onClick={cancelFetch}>{t("取消获取")}</Button>
                    ) : (
                      <Button
                        kind="soft"
                        size="md"
                        icon="refresh"
                        disabled={verifying || !baseUrl.trim() || Boolean(urlError) || !secret.trim() || !isTauri}
                        onClick={() => void fetchModels()}
                      >
                        {custom ? (models.length ? t("重新获取") : t("获取模型")) : models.length || modelError ? t("重新获取") : t("获取模型")}
                      </Button>
                    )}
                    {platform === "zcode" && manualModel && (
                      <Button kind="ghost" size="md" icon="success" loading={verifying} disabled={fetching || verifying || !model.trim() || !secret.trim() || !isTauri} onClick={() => setAskVerify(true)}>
                        {verifying ? t("正在验证") : t("验证模型")}
                      </Button>
                    )}
                  </div>
                  {platform === "zcode" && manualModel && (
                    <>
                      {askVerify && (
                        <div role="alertdialog" aria-label={t("验证模型")} className="flex items-center gap-3 rounded-[14px] border border-jn-line bg-jn-well px-4 py-2.5 text-xs text-jn-text">
                          <span className="min-w-0 flex-1">{t("验证会向服务发送一次最小请求，可能产生少量 API 用量。")}</span>
                          <Button size="sm" kind="ghost" onClick={() => setAskVerify(false)}>{t("取消")}</Button>
                          <Button size="sm" kind="soft" disabled={fetching || verifying} onClick={() => void verifyModel()}>{t("继续验证")}</Button>
                        </div>
                      )}
                      <span role={verifyResult?.ok === false ? "alert" : "status"} className={cn("flex items-center gap-1.5 text-[12px]", verifyResult ? verifyResult.ok ? "text-jn-primary-ink" : "text-jn-danger" : "text-jn-text-3")}>
                        {verifyResult?.ok && <CircleCheck aria-hidden className="size-3.5 shrink-0" />}
                        {verifying ? t("正在验证模型，请等待服务返回…") : verifyResult?.message ?? t("未验证 · 验证模型通过后才能保存连接。")}
                      </span>
                    </>
                  )}
                  {fetching ? (
                    <span role="status" className="flex items-center gap-1.5 text-[12px] text-jn-text-3">
                      <LoaderCircle aria-hidden className="size-3 animate-spin" />{t("正在获取可用模型…等待接口返回，请勿重复提交。")}
                    </span>
                  ) : modelError && !(custom && manualModel) ? (
                    <div role="alert" className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[12px]">
                      <span className="text-jn-danger">{t("获取失败：{error}", { error: modelError })}</span>
                      {!manualModel && canEnterManualModel(platform, modelError) && (
                        <button type="button" onClick={() => { setManualModel(true); setModel("") }} className="font-medium text-jn-primary-ink hover:underline">
                          {t("手动填写模型")}
                        </button>
                      )}
                    </div>
                  ) : (
                    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[12px] text-jn-text-3">
                      <span>
                        {presetApi
                          ? manualModel
                            ? t("手填模型后即可保存，作为接口可达的依据；可切换回列表或点击「获取模型」。")
                            : choiceSkipsRemoteFetch(entry, baseUrl)
                              ? t("该套餐端点无独立模型枚举接口，已预载官方套餐模型；如需自定义接入点（如 ep-…）可手填。")
                              : presetModelsFor(entry, baseUrl).length > 0
                                ? t("已预载官方套餐模型，可直接选择；也可填密钥后点「获取模型」刷新或手动填写。")
                                : t("填写地址与密钥后点击「获取模型」，再从下拉框选择；模型接口不可用时改为手填模型 ID。")
                          : manualModel ? platform === "zcode" ? t("模型接口不支持枚举时手动填写；验证当前模型后再保存。") : t("模型接口不支持枚举时手动填写；保存时会验证地址与密钥。") : t("填写地址与密钥后点击「获取模型」，再从下拉框选择；修改后需重新获取。")}
                      </span>
                      {presetApi && !manualModel && models.length > 0 && (
                        <button type="button" onClick={() => setManualModel(true)} className="font-medium text-jn-primary-ink hover:underline">
                          {t("手动填写模型")}
                        </button>
                      )}
                      {presetApi && manualModel && models.length > 0 && (
                        <button type="button" onClick={() => { setManualModel(false); setModel((cur) => (models.includes(cur) ? cur : "")) }} className="font-medium text-jn-primary-ink hover:underline">
                          {t("从预设列表选择")}
                        </button>
                      )}
                    </div>
                  )}
                </div>
                <QuotaExtrasDraftSection
                  baseUrl={baseUrl}
                  draft={extrasDraft}
                  onChange={setExtrasDraft}
                />
              </>
            )}
          {canPool && (
            <div
              onClick={() => { if (!saving) setAutoServe((v) => !v) }}
              className="jn-interactive flex cursor-pointer items-center gap-2.5 rounded-[12px] bg-jn-primary-wash px-3 py-2.5"
            >
              <span onClick={(e) => e.stopPropagation()}>
                <Checkbox
                  checked={autoServe}
                  disabled={saving}
                  aria-label={t("保存后加入模型池")}
                  onChange={setAutoServe}
                />
              </span>
              <span className="min-w-0 flex-1 text-[12px] font-semibold text-jn-primary-ink">
                {peerCount > 0
                  ? t("保存后加入模型池（与现有 {count} 个 {name} 账号/Key 自动合并轮替）", { count: peerCount, name: t(entry.name) })
                  : t("保存后自动加入模型池（同厂商多账号自动合并轮替）")}
              </span>
            </div>
          )}
          {(error || browser.error) && <p role="alert" className="text-xs text-jn-danger">{error || browser.error}</p>}
      </fieldset>
      <ConfirmDialog
        open={confirmDiscard}
        onOpenChange={setConfirmDiscard}
        title={t("放弃未保存的更改？")}
        description={t("已填写的内容不会保存。")}
        cancelText={t("继续编辑")}
        confirmText={t("放弃更改")}
        loading={saving}
        onConfirm={onClose}
      />
    </UiDialog>
  )
}

function SubscriptionSection({ providerName, detecting, detection, onDetect, tabs, browserPending, browserMessage, browserLoginUrl, browserSupported, browserReady, onBrowser }: {
  platform: PlatformId
  providerName: string
  detecting: boolean
  detection: LoginDetectionDto | null
  onDetect: () => void
  tabs: boolean
  browserPending: boolean
  browserMessage: string | null
  browserLoginUrl: string | null
  browserSupported: boolean
  browserReady: boolean
  onBrowser: () => void
}) {
  const { t } = useI18n()
  const detectButton = (
    <Button kind="primary" size="md" icon="refresh" loading={detecting} disabled={detecting || !isTauri} onClick={onDetect}>
      {t("读取本地登录信息")}
    </Button>
  )
  const browserButton = (
    <Button aria-label={t("浏览器授权")} kind="soft" size="md" icon="external" loading={browserPending} disabled={detecting || browserPending || !browserSupported || !isTauri} onClick={onBrowser}>
      {t("浏览器授权")}
    </Button>
  )

  if (detection?.found) {
    const account = detection.account ?? (detection.sources.length ? detection.sources.join(t("、")) : t("未获取账号"))
    return (
      <>
        <div className="flex flex-col gap-3 rounded-[16px] bg-jn-primary-wash p-5">
          <span className="flex items-center gap-2 text-[13px] font-semibold text-jn-primary-ink">
            <Icon name="success" size="md" />
            {browserReady ? t("浏览器账号已验证") : detection.sources.length && !detection.account ? t("已检测到本机来源") : t("已检测到账号")}
          </span>
          <div className="flex flex-wrap items-center gap-3">
            <span className="break-all text-base font-bold text-jn-text">{account}</span>
            {detection.plan && <Tag>{detection.plan}</Tag>}
          </div>
          <div className="flex gap-6 text-xs">
            <Info label={t("凭证标识")} value={detection.masked ?? t("未获取")} />
            <Info label={t("套餐")} value={detection.plan ?? t("未获取")} />
          </div>
          <span className="text-xs text-jn-text-3">{browserReady ? t("账号已通过官方身份验证；套餐与额度按平台实际能力显示。") : t("账号与套餐以本机客户端记录为准，未记录时显示「未获取」。")}</span>
          {browserReady && detection.message && <span className="text-xs leading-relaxed text-jn-text-3">{detection.message}</span>}
        </div>
        <div className="flex flex-wrap gap-2.5">
          {detectButton}
          {browserButton}
        </div>
        {!tabs && <p className="text-xs text-jn-text-3">{t("只提供订阅连接")}</p>}
      </>
    )
  }

  return (
    <>
      <div className="flex flex-col gap-3.5 rounded-[16px] bg-jn-well p-5">
        <Icon name="connect" size="lg" className="text-jn-primary-ink" />
        <span className="text-base font-bold text-jn-text">{t("使用 {providerName} 账号连接", { providerName })}</span>
        <span className="text-xs leading-relaxed text-jn-text-3">{browserSupported ? t("读取官方客户端的当前登录，或在浏览器授权页切换账号，分别保存多个账号。") : t("读取官方客户端的本地登录；此供应商的浏览器授权待接入。")}</span>
        <div className="flex flex-wrap gap-2.5">
          {detectButton}
          {browserButton}
        </div>
      </div>
      <div className="flex items-center gap-3 rounded-[16px] border border-jn-line p-4">
        <Icon name="loading" size="md" className={cn("shrink-0 text-jn-text-3", detecting && "animate-spin text-jn-primary")} />
        <div className="flex min-w-0 flex-col gap-1">
          <span className="text-[13px] font-medium text-jn-text">{browserPending ? t("等待浏览器授权与额度验证") : detecting ? t("正在读取本地登录") : t("尚未获取有效登录")}</span>
          <span role="status" className="text-xs text-jn-text-3">{browserPending ? browserMessage ?? t("请在系统默认浏览器完成官方登录，验证成功后会自动返回。") : detection?.message ?? t("读取或授权成功后才能保存连接。")}</span>
          {browserPending && browserLoginUrl && <CopyLoginUrl url={browserLoginUrl} />}
        </div>
      </div>
    </>
  )
}

/**
 * 浏览器没有自动弹出时的备用办法：复制官方授权链接，自己粘到浏览器打开。
 * 待确认：设计稿没有这个状态，布局按 2026-12-07 与鼠鼠确认的线框（等待卡片内一行低强调文字按钮）。
 */
function CopyLoginUrl({ url }: { url: string }) {
  const { t } = useI18n()
  const toast = useToast()
  const [copied, setCopied] = useState(false)
  useEffect(() => {
    if (!copied) return
    const timer = window.setTimeout(() => setCopied(false), 2_000)
    return () => window.clearTimeout(timer)
  }, [copied])
  const copy = () => {
    void navigator.clipboard.writeText(url).then(() => {
      setCopied(true)
      toast.success(t("已复制"), t("粘贴到浏览器地址栏打开；完成后这里会自动继续"))
    }, () => toast.danger(t("复制失败"), t("请重试")))
  }
  return (
    <div className="mt-1 flex flex-wrap items-center gap-2">
      <span className="text-xs text-jn-text-3">{t("浏览器没有弹出？")}</span>
      <Button kind="ghost" size="sm" icon={copied ? "check" : "copy"} onClick={copy}>
        {copied ? t("已复制") : t("复制授权链接")}
      </Button>
    </div>
  )
}

/** 自定义供应商的接口协议（D-11）：OpenAI 兼容用 Bearer，Anthropic 兼容用 x-api-key */
function ProtocolPicker({ value, onChange }: { value: ApiProtocol; onChange: (protocol: ApiProtocol) => void }) {
  const { t } = useI18n()
  const labelId = useId()
  return (
    <div className="flex flex-col gap-[7px]">
      <span id={labelId} className="text-xs font-medium text-jn-text">{t("协议 *")}</span>
      <div role="radiogroup" aria-labelledby={labelId} className="inline-flex items-center gap-0.5 rounded-full bg-jn-well p-[3px] h-[38px] w-full">
        {API_PROTOCOLS.map((item) => (
          <button
            key={item}
            type="button"
            role="radio"
            aria-checked={value === item}
            onClick={() => onChange(item)}
            className={cn(
              "jn-interactive inline-flex h-[30px] flex-1 items-center justify-center gap-1.5 rounded-full text-[13px] font-semibold",
              value === item ? "bg-jn-surface text-jn-text" : "text-jn-text-2 hover:text-jn-text",
            )}
          >
            {protocolLabel(item)}
          </button>
        ))}
      </div>
    </div>
  )
}

function Info({ label, value }: { label: string; value: string }) {
  return (
    <span className="flex min-w-0 flex-1 gap-2">
      <span className="shrink-0 text-jn-text-3">{label}</span>
      <span className="truncate font-medium text-jn-text">{value}</span>
    </span>
  )
}

/** 「更换平台」：列出全部供应商，待接入的不可选 */
function PlatformSwitcher({ current, onPick }: { current: ProviderId; onPick: (platform: ProviderId) => void }) {
  const { t } = useI18n()
  const glide = useGlidePill()
  // 必须是模态菜单：菜单挂在 body 上、在弹窗外，弹窗的滚动锁会吞掉弹窗外的滚轮事件；
  // 模态菜单自带一层滚动锁，并放行菜单自身的滚动（与 SelectField 相同）。
  return (
    <Menu.Root>
      <Menu.Trigger asChild>
        <Button kind="ghost" size="sm">{t("更换平台")}</Button>
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content ref={glide} align="end" sideOffset={6} collisionPadding={12} style={{ maxHeight: "var(--radix-dropdown-menu-content-available-height)" }} className="jn-popover jn-scroll z-[160] w-[220px] overflow-y-auto overscroll-contain rounded-[16px] border border-jn-line bg-jn-surface p-1.5 shadow-jn-surface">
          {PROVIDERS.map((item) => {
            const pending = item.subscription !== "ready" && item.apiKey !== "ready"
            return (
              <Menu.Item
                key={item.id}
                disabled={pending}
                onSelect={() => onPick(item.id)}
                className="flex h-8 cursor-pointer select-none items-center gap-2 rounded-[10px] px-2.5 text-xs text-jn-text outline-none data-[highlighted]:bg-jn-well data-[disabled]:opacity-45"
              >
                <PlatformLogo platform={item.id} />
                <span className="min-w-0 flex-1">{t(item.name)}</span>
                {pending ? <span className="text-[11px] text-jn-text-3">{t("待接入")}</span> : item.id === current && <Icon name="check" size="xs" className="text-jn-primary-ink" />}
              </Menu.Item>
            )
          })}
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  )
}

/** 模型下拉（画板 17）：可搜索，支持方向键与回车选择；空列表不自动选中 */
export function ModelPicker({ models, value, onChange }: { models: string[]; value: string; onChange: (model: string) => void }) {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState("")
  const [active, setActive] = useState(0)
  const rootRef = useRef<HTMLDivElement>(null)
  const listId = useId()
  const visible = filterModels(models, query)

  useEffect(() => {
    if (!open) return
    const onPointerDown = (event: PointerEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false)
    }
    document.addEventListener("pointerdown", onPointerDown)
    return () => document.removeEventListener("pointerdown", onPointerDown)
  }, [open])

  useEffect(() => { setActive(Math.max(0, visible.indexOf(value))) }, [query, open]) // eslint-disable-line react-hooks/exhaustive-deps

  const pick = (model: string) => {
    onChange(model)
    setOpen(false)
    setQuery("")
  }

  return (
    <div ref={rootRef} className="relative min-w-0 flex-1">
      <button
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={listId}
        disabled={!models.length}
        onClick={() => setOpen((v) => !v)}
        className={cn(
          "flex h-10 w-full items-center gap-2.5 rounded-lg border bg-jn-stage px-3 text-left text-[13px] outline-none focus-visible:border-jn-primary",
          open ? "border-jn-primary" : "border-jn-line",
          "disabled:cursor-not-allowed",
        )}
      >
        <span className={cn("min-w-0 flex-1 truncate", value ? "font-mono text-jn-text" : "text-jn-text-3")}>
          {value || (models.length ? t("选择模型") : t("请先获取模型"))}
        </span>
        <ChevronDown aria-hidden className={cn("size-4 shrink-0 text-jn-text-3 transition-transform", open && "rotate-180")} />
      </button>
      {open && (
        <div className="motion-popover absolute inset-x-0 top-full z-10 mt-1.5 flex flex-col gap-1.5 rounded-xl border border-jn-line bg-jn-surface p-1.5 shadow-popover">
          <label className="flex h-8 items-center gap-2 rounded-md bg-jn-surface px-2">
            <Search aria-hidden className="size-3.5 shrink-0 text-jn-text-3" />
            <input
              autoFocus
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "ArrowDown") { event.preventDefault(); setActive((i) => Math.min(i + 1, visible.length - 1)) }
                else if (event.key === "ArrowUp") { event.preventDefault(); setActive((i) => Math.max(i - 1, 0)) }
                else if (event.key === "Enter" && visible[active]) { event.preventDefault(); pick(visible[active]) }
                else if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); setOpen(false) }
              }}
              placeholder={t("搜索模型")}
              aria-label={t("搜索模型")}
              aria-activedescendant={visible[active] ? `${listId}-${active}` : undefined}
              className="min-w-0 flex-1 bg-transparent text-[12px] text-jn-text outline-none placeholder:text-jn-text-3"
            />
          </label>
          <ul id={listId} role="listbox" aria-label={t("模型")} className="max-h-[196px] overflow-y-auto">
            {visible.map((item, index) => (
              <li
                key={item}
                id={`${listId}-${index}`}
                role="option"
                aria-selected={item === value}
                onMouseEnter={() => setActive(index)}
                onClick={() => pick(item)}
                className={cn(
                  "flex min-h-[34px] cursor-default items-center gap-2 rounded-[7px] px-2 py-1.5 font-mono text-xs",
                  item === value ? "bg-jn-primary-wash text-jn-primary-ink" : index === active ? "bg-jn-surface text-jn-text" : "text-jn-text",
                )}
              >
                <span className="min-w-0 flex-1 truncate">{item}</span>
                {item === value && <Check aria-hidden className="size-[15px] shrink-0" />}
              </li>
            ))}
            {!visible.length && <li className="px-2 py-1.5 text-[12px] text-jn-text-3">{t("没有匹配的模型")}</li>}
          </ul>
        </div>
      )}
    </div>
  )
}

function Field({ label, hint, error, children }: { label: string; hint?: string; error?: string | null; children: (id: string) => ReactNode }) {
  const id = useId()
  return (
    <div className="flex flex-col gap-[7px]">
      <label htmlFor={id} className="text-xs font-medium text-jn-text">{label}</label>
      {children(id)}
      {error ? <span className="text-[12px] text-jn-danger">{error}</span> : hint && <span className="text-[12px] text-jn-text-3">{hint}</span>}
    </div>
  )
}

function TextInput({ id, value, onChange, onBlur, placeholder, type = "text", readOnly, disabled, mono, trailing }: {
  id: string
  value: string
  onChange: (value: string) => void
  onBlur?: () => void
  placeholder?: string
  type?: "text" | "password"
  readOnly?: boolean
  disabled?: boolean
  mono?: boolean
  trailing?: ReactNode
}) {
  return (
    <div className={cn(
      "flex h-10 items-center gap-2.5 rounded-lg border border-jn-line px-3 focus-within:border-jn-primary",
      readOnly ? "bg-jn-surface" : "bg-jn-stage",
    )}>
      <input
        id={id}
        type={type}
        value={value}
        readOnly={readOnly}
        disabled={disabled}
        onChange={(event) => onChange(event.target.value)}
        onBlur={onBlur}
        placeholder={placeholder}
        spellCheck={false}
        autoComplete="off"
        className={cn("min-w-0 flex-1 bg-transparent text-[13px] text-jn-text outline-none placeholder:text-jn-text-3", mono && "font-mono", readOnly && "text-jn-text-3")}
      />
      {trailing}
    </div>
  )
}
