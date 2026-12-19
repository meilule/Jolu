import type { PlatformId } from "@/types"
import { i18nKey,t } from "../i18n/core.ts"
import { customPresetProviderId } from "./connectionIdentity.ts"
export {
connectionDisplayIdentity,
connectionDisplayLabel,
connectionLogoId,
connectionOptionTitle,
customPresetProviderId,
type ConnectionDisplayIdentity,
type ConnectionLabelInput
} from "./connectionIdentity.ts"
export * from "./providerDirectory.ts"

import { PLATFORM_NAMES,providerEntry,PROVIDERS,type ApiProtocol,type BaseUrlChoice,type ProviderConnection,type ProviderEntry,type ProviderId,type QuotaExtrasKind,type QuotaSupportKind } from "./providerDirectory.ts"

const NATIVE_EDITIONS: Readonly<Record<string, string>> = {
  "monitor:native:qoder:cn": "cn", "monitor:native:qoder:global": "global",
  "monitor:native:workbuddy:main": "cn", "monitor:native:workbuddy:ai": "ai",
  "monitor:native:trae:cn": "cn", "monitor:native:trae:ide": "global",
}

function urlHost(baseUrl?: string | null): string | null {
  const raw = baseUrl?.trim()
  if (!raw) return null
  try {
    return new URL(raw).hostname.toLowerCase()
  } catch {
    return null
  }
}

/** 平台族用于统计，供应商版本仅用于连接展示；未知区域不能默认归到任一版本。 */
export function connectionProviderId(connection: ProviderConnection): ProviderId | null {
  const { platformId, id } = connection
  const host = urlHost(connection.baseUrl)
  if (platformId === "custom") {
    return customPresetProviderId(connection.baseUrl)
  }
  if (platformId === "zcode") {
    if (connection.edition) {
      if (connection.edition === "main") return "zcode-bigmodel"
      return PROVIDERS.find((entry) => entry.platformId === "zcode" && entry.edition === connection.edition)?.id ?? null
    }
    if (host === "api.z.ai") return "zcode"
    if (host === "open.bigmodel.cn" || host === "bigmodel.cn") return "zcode-bigmodel"
    return "zcode-bigmodel"
  }
  if (platformId === "minimax") {
    if (connection.edition) {
      return PROVIDERS.find((entry) => entry.platformId === "minimax" && entry.edition === connection.edition)?.id ?? null
    }
    if (host === "api.minimax.io") return "minimax-global"
    if (host === "api.minimaxi.com" || host === "api.minimax.cn" || host === "api.minimax.chat") return "minimax"
    return null
  }
  if (platformId === "codearts") {
    if (connection.edition) {
      return PROVIDERS.find((entry) => entry.platformId === "codearts" && entry.edition === connection.edition)?.id ?? null
    }
    if (host && host.startsWith("api-") && host.endsWith(".modelarts-maas.com")) return "codearts-global"
    if (connection.baseUrl?.trim()) return "codearts"
    return null
  }
  if (!["qoder", "workbuddy", "trae"].includes(platformId)) {
    return PROVIDERS.find(entry => entry.platformId === platformId)?.id ?? null
  }
  const edition = connection.edition ?? (id?.startsWith(`monitor:native:${platformId}:`) ? NATIVE_EDITIONS[id] : undefined)
  return PROVIDERS.find(entry => entry.platformId === platformId && entry.edition === edition)?.id ?? null
}

export function connectionProviderEntry(connection: ProviderConnection): ProviderEntry {
  const id = connectionProviderId(connection)
  if (id) {
    const entry = providerEntry(id)
    return { ...entry, name: t(entry.name) }
  }
  const entry = providerEntry(connection.platformId as PlatformId)
  return { ...entry, name: t("{name} · 区域未知", { name: t(entry.name) }) }
}

function normalizeBaseUrl(url: string): string {
  return url.trim().replace(/\/+$/, "").toLowerCase()
}

/** 仅按已实现的档位元数据派生目录卡片的附加能力标签，不凭名称或图标推断。 */
export function entryCapabilityTags(entry: ProviderEntry): string[] {
  const choices = entry.baseUrlChoices
  if (!choices?.length) return []
  const tags: string[] = []
  if (choices.some((c) => c.quotaSupport === "key-plan" || c.quotaSupport === "extras-aksk" || c.quotaSupport === "extras-session")) {
    tags.push(t("套餐额度"))
  } else if (choices.some((c) => c.quotaSupport === "console-only" || (c.presetModels && c.presetModels.length > 0))) {
    tags.push("Token Plan")
  }
  if (choices.some((c) => c.quotaSupport === "balance")) {
    tags.push(t("余额查询"))
  }
  return tags
}

/** 在当前厂商预设的档位选项中按归一化 Base URL 匹配对应项。 */
export function findBaseUrlChoice(entry: ProviderEntry, baseUrl: string): BaseUrlChoice | undefined {
  const target = normalizeBaseUrl(baseUrl)
  if (!target || !entry.baseUrlChoices?.length) return undefined
  return entry.baseUrlChoices.find((choice) => normalizeBaseUrl(choice.value) === target)
}

/** 该厂商 + 当前 Base URL 对应的官方预载模型列表；无内置清单返回空数组。 */
export function presetModelsFor(entry: ProviderEntry, baseUrl: string): string[] {
  const list = findBaseUrlChoice(entry, baseUrl)?.presetModels
  return list?.length ? [...list] : []
}

/** 当前档位是否本身不提供独立 /models 枚举（例如火山方舟 Coding / Agent Plan）。 */
export function choiceSkipsRemoteFetch(entry: ProviderEntry, baseUrl: string): boolean {
  return Boolean(findBaseUrlChoice(entry, baseUrl)?.noRemoteModels)
}

/** 该档位支持的额度/余额查询模式（用于连接弹窗诚实说明能力）。 */
export function quotaSupportFor(entry: ProviderEntry, baseUrl: string): QuotaSupportKind | null {
  return findBaseUrlChoice(entry, baseUrl)?.quotaSupport ?? null
}

/** 按服务地址判断该连接是否支持在编辑弹窗配置「套餐额度凭据」（与后端 `plan_extras::kind_for_base` 对齐）。 */
export function quotaExtrasKindForUrl(baseUrl?: string | null): QuotaExtrasKind | null {
  const raw = baseUrl?.trim()
  if (!raw) return null
  try {
    const parsed = new URL(raw)
    if (parsed.protocol !== "https:") return null
    const host = parsed.hostname.toLowerCase()
    const path = parsed.pathname.replace(/\/+$/, "")
    const under = (prefix: string) => path === prefix || path.startsWith(`${prefix}/`)
    if (host.startsWith("ark.") && host.endsWith(".volces.com") && (under("/api/coding") || under("/api/plan"))) {
      return "volcengine"
    }
    if ((host === "tokenhub.tencentmaas.com" || host === "tokenhub-intl.tencentmaas.com" || host === "tokenhub-intl.tencentcloudmaas.com") && under("/plan")) {
      return "tencent"
    }
    if ((host === "api.stepfun.com" || host === "api.stepfun.ai") && under("/step_plan")) {
      return "stepfun"
    }
    return null
  } catch {
    return null
  }
}

/** 至少一种方式已实现，卡片上的「连接」按钮才可用 */
export function canConnect(entry: ProviderEntry): boolean {
  return entry.subscription === "ready" || entry.apiKey === "ready"
}

/** 两种方式都已实现才显示方式页签；只有一种时直接显示该方式（画板 29） */
export function showsModeTabs(entry: ProviderEntry): boolean {
  return entry.subscription === "ready" && entry.apiKey === "ready"
}

export type ConnectMode = "subscription" | "apiKey"

export function defaultMode(entry: ProviderEntry): ConnectMode {
  return entry.subscription === "ready" ? "subscription" : "apiKey"
}

/** 切换同平台的不同版本（国内版 ↔ 国际版）时保留当前连接方式，跨平台才切回目标默认方式 */
export function modeAfterPlatformSwitch(
  current: ProviderEntry,
  next: ProviderEntry,
  currentMode: ConnectMode,
): ConnectMode {
  if (next.id === "opencode") return "apiKey"
  const sameFamily = current.platformId !== "custom" && current.platformId === next.platformId
  if (sameFamily) {
    if (currentMode === "apiKey" && next.apiKey === "ready") return "apiKey"
    if (currentMode === "subscription" && next.subscription === "ready") return "subscription"
  }
  return defaultMode(next)
}

/** 只提供一种方式时，向用户解释另一种为什么不在（画板 13「条件说明」） */
export function singleModeReason(entry: ProviderEntry): string | null {
  const name = t(entry.name)
  if (entry.platformId === "qoder" || entry.platformId === "workbuddy") return t("{name} 的自定义模型在 {name} 客户端内配置，Jolu 不代管密钥。", { name })
  if (showsModeTabs(entry)) return null
  if (entry.apiKey === "pending") return t("API Key 连接待接入；当前只提供订阅连接。")
  if (entry.apiKey === "none") return t("{name} 暂不支持 API Key；当前只提供订阅连接。", { name })
  if (entry.subscription === "pending") return t("订阅连接待接入；当前只提供 API Key 连接。")
  return null
}

/** 自定义供应商的接口协议（D-11）：决定获取模型时的鉴权头 */

export const API_PROTOCOLS: readonly ApiProtocol[] = ["openai", "openai_responses", "anthropic", "gemini"]

export function protocolLabel(protocol: ApiProtocol | null): string {
  if (protocol === "openai") return t("OpenAI 兼容")
  if (protocol === "openai_responses") return "OpenAI Responses"
  if (protocol === "anthropic") return t("Anthropic 兼容")
  if (protocol === "gemini") return t("Gemini 兼容")
  return t("未记录协议")
}

/** Base URL 输入框示例 */
export function protocolBaseUrlHint(protocol: ApiProtocol): string {
  if (protocol === "gemini") return "https://generativelanguage.googleapis.com/v1beta"
  if (protocol === "anthropic") return "https://api.example.com"
  return "https://api.example.com/v1"
}

/**
 * 自定义供应商获取模型失败后是否改为手填模型 ID（画板 29A 状态 A「模型接口不可用」）。
 * 401 / 403 说明密钥或权限被拒，手填模型也无法使用，保留错误让用户检查 Key（画板 27「获取失败 · 401」）。
 */
export function fallsBackToManualModel(error: string): boolean {
  return !/HTTP 40[13]\b/.test(error)
}

/** 获取模型失败后是否提供「手动填写模型」入口：自定义供应商的密钥被拒（401 / 403）时不提供 */
export function canEnterManualModel(platformId: PlatformId, error: string): boolean {
  return platformId !== "custom" || fallsBackToManualModel(error)
}

/**
 * 请求闸门：每次发起请求取一个序号，返回时只有最新序号的结果有效。
 * 地址、密钥变化或组件卸载时调用 invalidate，让进行中的获取 / 验证结果全部作废。
 */
export function requestGate() {
  let current = 0
  return {
    begin: () => ++current,
    isCurrent: (token: number) => token === current,
    invalidate: () => { current++ },
  }
}

/**
 * 编辑弹窗模型区的忙碌状态：获取与验证共用一个请求闸门，所以同一时刻只有一种进行中状态。
 * 新请求开始即替换旧状态；结束时只有闸门里仍是最新的请求才回到空闲，过期请求结束不改状态。
 */
export type ModelBusy = "idle" | "fetching" | "verifying"

export function modelBusyAfter(
  busy: ModelBusy,
  event: { type: "start"; kind: "fetching" | "verifying" } | { type: "end"; current: boolean },
): ModelBusy {
  if (event.type === "start") return event.kind
  return event.current ? "idle" : busy
}

/** 获取或验证进行中时不能开始验证（「验证模型」「继续验证」都禁用） */
export function canStartVerify(busy: ModelBusy): boolean {
  return busy === "idle"
}

/** 获取模型失败的提示文案：后端原因已带前缀时不重复 */
export function modelFetchErrorText(error: string): string {
  return error.startsWith(/* i18n-ignore */ "获取模型失败") ? error : t("获取模型失败：{error}", { error })
}

/** 编辑已保存连接的草稿（画板 27「编辑已保存的连接」） */
export interface EditDraft {
  platformId: PlatformId
  kind: "auth" | "api"
  nameChanged: boolean
  nameValid: boolean
  /** 新填写的 API Key；空串表示不更换 */
  newSecret: string
  model: string
  /** 模型是用新密钥获取到的，或手填后已「验证模型」通过 */
  modelReady: boolean
}

/**
 * 编辑保存规则（画板 27）：留空不覆盖已保存密钥；更换后重新获取模型；仅改名称无需重新验证。
 * 自定义供应商的后端校验只看「有模型」（D-11），所以「更换密钥后必须重新获取或验证模型」由前端把关；
 * 其他平台更换密钥时由后端照常验证。
 */
export function editSaveState(draft: EditDraft): { canSave: boolean; needsModel: boolean; reason: string | null } {
  const replacing = draft.newSecret.trim() !== ""
  const needsModel = draft.platformId === "custom" && draft.kind === "api" && replacing
  if (!draft.nameValid) return { canSave: false, needsModel, reason: null }
  if (!draft.nameChanged && !replacing) return { canSave: false, needsModel, reason: null }
  if (needsModel && !(draft.modelReady && draft.model.trim())) {
    return { canSave: false, needsModel, reason: t("更换密钥后请重新获取模型；模型接口不可用时手填模型 ID 并验证模型。") }
  }
  return { canSave: true, needsModel, reason: null }
}

/** 卡片右上角数量徽标 */
export function connectionBadge(count: number): string {
  return count > 0 ? t("{count} 个账号", { count }) : t("尚未连接")
}

/** 名称去首尾空白；同平台同方式重名时提示修改（画板 29「输入与模型」） */
export function validateConnectionName(
  name: string,
  existing: readonly (ProviderConnection & { kind: string; baseName: string })[],
  platform: string,
  kind: "auth" | "api",
): string | null {
  const trimmed = name.trim()
  if (!trimmed) return t("请填写连接名称")
  if (trimmed.length > 80) return t("连接名称最多 80 个字符")
  if (existing.some((c) => connectionProviderId(c) === platform && c.kind === kind && c.baseName.trim() === trimmed)) {
    return t("同一平台已有同名连接，请修改名称")
  }
  return null
}

/** 模型搜索：不区分大小写的子串匹配，保留原顺序 */
export function filterModels(models: readonly string[], query: string): string[] {
  const q = query.trim().toLowerCase()
  return q ? models.filter((model) => model.toLowerCase().includes(q)) : [...models]
}

export const OPENCODE_SERVICES = [
  {id:"opencode-go",label:"OpenCode Go",mode:"apiKey",baseUrl:"https://opencode.ai/zen/go/v1",locked:true},
  {id:"openai",label:i18nKey("OpenAI 订阅"),mode:"subscription",baseUrl:"",locked:true},
  {id:"openai-compatible",label:i18nKey("自定义 OpenAI 兼容服务"),mode:"apiKey",baseUrl:"",locked:false},
] as const

const CHECKIN_PLATFORMS = new Set<PlatformId>(["codearts", "croli", "minimax", "qoder", "trae", "workbuddy", "zcode"])
const LOCAL_PROVIDER_IDS = new Set<ProviderId>(["ollama", "lmstudio"])

const EDITION_SHORT_LABELS: Readonly<Partial<Record<ProviderId, string>>> = {
  "zcode-bigmodel": i18nKey("国内版"),
  zcode: i18nKey("国际版"),
  minimax: i18nKey("国内版"),
  "minimax-global": i18nKey("国际版"),
  codearts: i18nKey("国内版"),
  "codearts-global": i18nKey("国际版"),
  "qoder-cn": i18nKey("国内版"),
  qoder: i18nKey("国际版"),
  "trae-cn": i18nKey("国内版"),
  trae: i18nKey("国际版"),
  workbuddy: i18nKey("国内版"),
  "workbuddy-ai": i18nKey("AI 版"),
}

const DIRECTORY_ORDER: readonly string[] = [
  "claude",
  "codex",
  "volcengine",
  "xiaomi",
  "minimax",
  "kimi",
  "deepseek",
  "qwen",
  "tencent-cloud",
  "baidu-qianfan",
  "codearts",
  "stepfun",
  "zcode",
  "gemini",
  "antigravity",
  "qoder",
  "ollama",
  "trae",
  "workbuddy",
  "siliconflow",
  "modelscope",
  "opencode",
  "grok",
  "croli",
  "openrouter",
  "together",
  "fireworks",
  "groq",
  "lmstudio",
  "custom",
]

export interface EditionSibling {
  id: ProviderId
  label: string
  entry: ProviderEntry
}

export function providerEditionSiblings(id: ProviderId): EditionSibling[] {
  const entry = providerEntry(id)
  if (entry.platformId === "custom" || !entry.edition) return []
  const group = PROVIDERS.filter((item) => item.platformId === entry.platformId && Boolean(item.edition))
  if (group.length <= 1) return []
  return group.map((item) => ({
    id: item.id,
    label: t(EDITION_SHORT_LABELS[item.id] ?? item.name),
    entry: item,
  }))
}

export interface ProviderDirectoryCard {
  key: string
  name: string
  logoId: ProviderId
  defaultProviderId: ProviderId
  entryIds: readonly ProviderId[]
  entries: readonly ProviderEntry[]
  editionLabels: readonly string[]
  summary: string
  supportsSubscription: boolean
  supportsApiKey: boolean
  supportsPlan: boolean
  supportsCheckin: boolean
  isLocal: boolean
  capabilityTags: readonly string[]
  canConnect: boolean
}

function directoryCardKey(entry: ProviderEntry): string {
  return entry.platformId !== "custom" && entry.edition ? entry.platformId : entry.id
}

function summarizeDirectoryCard(entries: readonly ProviderEntry[], editionLabels: readonly string[]): string {
  const first = entries[0]
  if (first.id === "custom") return t("任意 OpenAI / Anthropic / Gemini 兼容中转或自建网关")
  if (entries.length > 1) {
    const caps: string[] = []
    if (entries.some((e) => e.subscription === "ready")) caps.push(t("账号登录"))
    const extraTags = entries.flatMap(entryCapabilityTags)
    if (extraTags.includes(t("套餐额度"))) caps.push("Coding Plan")
    else if (entries.some((e) => e.apiKey === "ready")) caps.push("API Key")
    return `${editionLabels.join(" / ")}${caps.length ? ` · ${caps.join(" / ")}` : ""}`
  }
  if (first.access !== /* i18n-ignore */ "名称 / Base URL / API Key") return t(first.access)
  return first.baseUrl?.value ? first.baseUrl.value.replace(/^https?:\/\//, "") : t(first.access)
}

export function providerDirectoryCards(options?: { includeCustom?: boolean }): ProviderDirectoryCard[] {
  const includeCustom = options?.includeCustom ?? false
  const grouped = new Map<string, ProviderEntry[]>()
  for (const entry of PROVIDERS) {
    if (entry.id === "custom" && !includeCustom) continue
    const key = directoryCardKey(entry)
    const list = grouped.get(key)
    if (list) list.push(entry)
    else grouped.set(key, [entry])
  }

  const cards: ProviderDirectoryCard[] = []
  for (const [key, entries] of grouped) {
    const first = entries[0]
    const editionLabels = entries.length > 1 ? entries.map((e) => t(EDITION_SHORT_LABELS[e.id] ?? e.name)) : []
    const capabilityTags = [...new Set(entries.flatMap(entryCapabilityTags))]
    const supportsSubscription = entries.some((e) => e.subscription === "ready")
    const supportsApiKey = entries.some((e) => e.apiKey === "ready")
    const supportsPlan =
      supportsSubscription || capabilityTags.includes(t("套餐额度")) || capabilityTags.includes("Token Plan")
    cards.push({
      key,
      name: entries.length > 1 ? t(PLATFORM_NAMES[first.platformId] ?? first.name) : t(first.name),
      logoId: first.id,
      defaultProviderId: first.id,
      entryIds: entries.map((e) => e.id),
      entries,
      editionLabels,
      summary: summarizeDirectoryCard(entries, editionLabels),
      supportsSubscription,
      supportsApiKey,
      supportsPlan,
      supportsCheckin: CHECKIN_PLATFORMS.has(first.platformId),
      isLocal: entries.some((e) => LOCAL_PROVIDER_IDS.has(e.id)),
      capabilityTags,
      canConnect: entries.some(canConnect),
    })
  }

  const rank = (key: string) => {
    const idx = DIRECTORY_ORDER.indexOf(key)
    return idx === -1 ? DIRECTORY_ORDER.length : idx
  }
  return cards.sort((a, b) => rank(a.key) - rank(b.key))
}

export function matchesDirectoryQuery(card: ProviderDirectoryCard, rawQuery: string): boolean {
  const q = rawQuery.trim().toLowerCase()
  if (!q) return true
  if (card.name.toLowerCase().includes(q) || card.summary.toLowerCase().includes(q)) return true
  if (card.editionLabels.some((label) => label.toLowerCase().includes(q))) return true
  if (card.capabilityTags.some((tag) => tag.toLowerCase().includes(q))) return true
  if (card.key === "custom" && [/* i18n-ignore */ "自定义", /* i18n-ignore */ "中转", /* i18n-ignore */ "网关", "custom", "relay", "proxy", "gateway"].some((kw) => kw.includes(q) || q.includes(kw))) {
    return true
  }
  return card.entries.some(
    (entry) =>
      entry.name.toLowerCase().includes(q) ||
      t(entry.name).toLowerCase().includes(q) ||
      entry.id.toLowerCase().includes(q) ||
      entry.access.toLowerCase().includes(q) ||
      t(entry.access).toLowerCase().includes(q) ||
      (entry.baseUrl?.value.toLowerCase().includes(q) ?? false) ||
      (entry.keywords?.some((kw) => kw.toLowerCase().includes(q)) ?? false) ||
      (entry.baseUrlChoices?.some((c) => c.label.toLowerCase().includes(q) || t(c.label).toLowerCase().includes(q) || c.value.toLowerCase().includes(q)) ?? false),
  )
}

