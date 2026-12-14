import { useToast } from "@/components/ui/Toast"
import { useBrowserAuthorization } from "@/hooks/useBrowserAuthorization"
import { useI18n } from "@/i18n"
import { isTauri, type LoginDetectionDto } from "@/lib/api"
import { canLiveFetchModels, gatewayApi } from "@/lib/gatewayApi"
import {
  defaultMode,
  fallsBackToManualModel,
  modeAfterPlatformSwitch,
  presetModelsFor,
  providerEditionSiblings,
  providerEntry,
  quotaExtrasKindForUrl,
  showsModeTabs,
  singleModeReason,
  validateConnectionName,
  type ApiProtocol,
  type ConnectMode,
  type ProviderId
} from "@/lib/providerCatalog"
import { providersApi } from "@/lib/providersApi"
import type { Connection } from "@/types"
import { useEffect, useRef, useState } from "react"
import { emptyQuotaExtrasDraft, toQuotaExtrasPayload, type QuotaExtrasDraft } from "./QuotaExtrasSection"

export interface ConnectActions {
  connections: readonly Connection[]
  readLocal: (platform: string, kind: "auth" | "api", name?: string, edition?: string, serve?: boolean) => Promise<{ added: number; existing: number; warnings?: string[] }>
  add: (input: { platform: string; kind: "auth" | "api"; name: string; secret?: string | null; base_url?: string | null; model?: string | null; service?: string | null; protocol?: ApiProtocol | null; supported_protocols?: ApiProtocol[] | null; protocol_urls?: Partial<Record<ApiProtocol, string>> | null; edition?: string | null; serve?: boolean; models?: string[] | null }) => Promise<void>
}

export function cleanProtocolUrls(
  urls: Partial<Record<ApiProtocol, string>>,
  selected: readonly ApiProtocol[],
): Partial<Record<ApiProtocol, string>> | null {
  const out: Partial<Record<ApiProtocol, string>> = {}
  let count = 0
  for (const proto of selected) {
    const val = urls[proto]?.trim()
    if (val) {
      out[proto] = val
      count++
    }
  }
  return count > 0 ? out : null
}

export function useConnectionDraft({ platform: initialPlatform, actions, onClose, onSaved }: {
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
  const initialProto: ApiProtocol = entry.baseUrlChoices?.[0].protocol ?? "openai"
  const [protocol, setProtocol] = useState<ApiProtocol>(initialProto)
  const [supportedProtocols, setSupportedProtocols] = useState<ApiProtocol[]>([initialProto])
  const [protocolUrls, setProtocolUrls] = useState<Partial<Record<ApiProtocol, string>>>({})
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
    const nextProto: ApiProtocol = nextEntry.baseUrlChoices?.[0].protocol ?? "openai"
    setProtocol(nextProto)
    setSupportedProtocols([nextProto])
    setProtocolUrls({})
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
      const result = await providersApi.detectLocalLogin(platform, entry.edition)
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

  const effectiveUrl = (protocolUrls[protocol]?.trim() || baseUrl.trim())

  const fetchModels = async () => {
    const request = ++modelRequest.current
    resetVerification()
    setFetching(true)
    setModelError(null)
    try {
      const list = await providersApi.fetchRemoteModels(platform, effectiveUrl, secret.trim(), multiProtoApi ? protocol : null)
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
    if (verifyingRef.current || fetching || !model.trim() || !secret.trim() || !effectiveUrl) return
    const request = ++modelRequest.current
    verifyingRef.current = true
    setVerifying(true)
    setAskVerify(false)
    setVerifyResult(null)
    try {
      await providersApi.verifyCustomModel(effectiveUrl, secret.trim(), protocol, model.trim())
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
  const protocolUrlError = supportedProtocols.some((p) => {
    const val = protocolUrls[p]?.trim()
    return Boolean(val) && !/^https?:\/\/[^\s/]+/i.test(val!)
  })
  const canSave = !saving && !nameError && (mode === "subscription"
    ? Boolean(actualDetection?.found) && !browser.pending && !detecting
    : Boolean(baseUrl.trim() && !urlError && !protocolUrlError && secret.trim() && model.trim())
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
          supported_protocols: multiProtoApi ? supportedProtocols : null,
          protocol_urls: multiProtoApi ? cleanProtocolUrls(protocolUrls, supportedProtocols) : null,
          edition: entry.edition ?? null,
          serve: shouldServe,
          models: savedModels,
        })
        let extrasWarning: string | null = null
        if (extrasPayload && isTauri) {
          try {
            const after = await providersApi.listConnections()
            const created = after.find((c) => !existingIds.has(c.id) && c.kind === "api" && c.name === name.trim())
            if (created) {
              await providersApi.setConnectionQuotaExtras(created.id, extrasPayload)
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

  return {
    t,
    provider,
    entry,
    platform,
    service,
    setService,
    mode,
    setMode,
    name,
    setName,
    error,
    setError,
    saving,
    savingRef,
    detecting,
    detection,
    setDetection,
    loginRequest,
    browser,
    actualDetection,
    baseUrl,
    setBaseUrl,
    secret,
    setSecret,
    secretVisible,
    setSecretVisible,
    models,
    model,
    setModel,
    protocol,
    setProtocol,
    supportedProtocols,
    setSupportedProtocols,
    protocolUrls,
    setProtocolUrls,
    fetching,
    modelRequest,
    pendingPlatform,
    setPendingPlatform,
    manualModel,
    setManualModel,
    modelError,
    askVerify,
    setAskVerify,
    verifying,
    verifyResult,
    confirmDiscard,
    setConfirmDiscard,
    autoServe,
    setAutoServe,
    extrasDraft,
    setExtrasDraft,
    resetVerification,
    custom,
    presetApi,
    siblings,
    tabs,
    reason,
    kind,
    hasDraft,
    switchPlatform,
    detect,
    invalidateModels,
    cancelFetch,
    fetchModels,
    verifyModel,
    nameError,
    urlError,
    canSave,
    canPool,
    peerCount,
    save,
  }
}
