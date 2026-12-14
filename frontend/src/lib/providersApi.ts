import { invokeCommand } from "./invokeCommand.ts"
import { type ApiProtocol, type Freshness, freshnessArgs, normalizeQuota, type QuotaExtrasInput } from "./providerContracts.ts"
export * from "./providerContracts.ts"

export const localCodexQuota = (force: Freshness = false) => invokeCommand("local_codex_quota", freshnessArgs(force))
export const localGrokQuota = (force: Freshness = false) => invokeCommand("local_grok_quota", freshnessArgs(force))
export const localZcodeQuota = (force: Freshness = false) => invokeCommand("local_zcode_quota", freshnessArgs(force))

export const providersApi = {
  refreshModels: (connectionId: string) => invokeCommand("gateway_refresh_models", { connectionId }),
  stepfunPlanBookmarklet: () => invokeCommand("stepfun_plan_bookmarklet"),
  readLocalConnections: (platform: string, kind: "auth" | "api", name?: string | null, edition?: string, serve?: boolean) => invokeCommand("read_local_connections", { platform, kind, name: name ?? null, edition: edition ?? null, serve: serve ?? null }),
  connectionQuota: (id: string, force: Freshness = false) =>
    invokeCommand("connection_quota", { id, ...freshnessArgs(force) }).then(normalizeQuota),
  connectionApiUsage: (id: string, force: Freshness = false) => invokeCommand("connection_api_usage", { id, ...freshnessArgs(force) }),
  connectionBalance: (id: string, force: Freshness = false) => invokeCommand("connection_balance", { id, ...freshnessArgs(force) }),
  setZcodeChannel: (id: string, channel: "auto" | "start-plan" | "coding-plan") =>
    invokeCommand("zcode_set_channel", { connectionId: id, channel }),
  listConnections: () => invokeCommand("list_connections"),
  addConnection: (input: {
    service?: string | null
    platform: string
    kind: "auth" | "api"
    name: string
    secret?: string | null
    base_url?: string | null
    model?: string | null
    effort?: string | null
    context_1m?: boolean | null
    /** 自定义供应商必填：openai / openai_responses / anthropic / gemini */
    protocol?: ApiProtocol | null
    /** 支持的多协议列表 */
    supported_protocols?: ApiProtocol[] | null
    /** 分协议端点覆盖 */
    protocol_urls?: Partial<Record<ApiProtocol, string>> | null
    /** 多版本平台的版本标识（如 cn / global / bigmodel / zai） */
    edition?: string | null
    /** 保存后直接加入模型池并入同厂商自动轮替 */
    serve?: boolean
    /** 新建时已拉取的模型清单，直接随保存落库 */
    models?: string[] | null
  }) => invokeCommand("add_connection", { input }),
  fetchRemoteModels: (platform: string, base_url: string, secret: string, protocol: ApiProtocol | null = null) =>
    invokeCommand("fetch_remote_models", { platform, baseUrl: base_url, secret, protocol }),
  verifyCustomModel: (base_url: string, secret: string, protocol: ApiProtocol, model: string) =>
    invokeCommand("verify_custom_model", { baseUrl: base_url, secret, protocol, model }),
  setConnectionPaused: (id: string, paused: boolean) => invokeCommand("set_connection_paused", { id, paused }),
  enableConnection: (id: string) => invokeCommand("enable_connection", { id }),
  updateConnection: (input: {
    id: string
    name: string
    base_url?: string | null
    secret?: string | null
    model?: string | null
    effort?: string | null
    context_1m?: boolean | null
    protocol?: ApiProtocol | null
    supported_protocols?: ApiProtocol[] | null
    protocol_urls?: Partial<Record<ApiProtocol, string>> | null
    models?: string[] | null
    sync_direct?: boolean | null
  }) => invokeCommand("update_connection", {
    id: input.id,
    name: input.name,
    baseUrl: input.base_url ?? null,
    secret: input.secret ?? null,
    model: input.model ?? null,
    effort: input.effort ?? null,
    context1m: input.context_1m ?? null,
    ...(input.protocol !== undefined ? { protocol: input.protocol } : {}),
    ...(input.supported_protocols !== undefined ? { supportedProtocols: input.supported_protocols } : {}),
    ...(input.protocol_urls !== undefined ? { protocolUrls: input.protocol_urls } : {}),
    ...(input.models !== undefined ? { models: input.models } : {}),
    syncDirect: input.sync_direct ?? null,
  }),
  removeConnection: (id: string) => invokeCommand("remove_connection", { id }),
  providersImportScan: () => invokeCommand("providers_import_scan"),
  providersImportPickMagpie: (mode: "folder" | "backup") =>
    invokeCommand("providers_import_pick_magpie", { mode }),
  providersImportScanMagpie: (path: string, passphrase?: string | null) =>
    invokeCommand("providers_import_scan_magpie", { path, passphrase: passphrase ?? null }),
  providersImportApply: (references: string[], serve = true) => invokeCommand("providers_import_apply", { references, serve }),
  fetchCredentials: (id: string) => invokeCommand("fetch_credentials", { id }),
  replaceApiKey: (id: string, secret: string, syncDirect?: boolean | null) =>
    invokeCommand("replace_api_key", { id, secret, syncDirect: syncDirect ?? null }),
  renameConnection: (id: string, name: string) => invokeCommand("rename_connection", { id, name }),
  discoverConnections: () => invokeCommand("discover_connections"),
  detectLocalLogin: (platform: string, edition?: string) => invokeCommand("detect_local_login", { platform, edition: edition ?? null }),
  startBrowserAuthorization: (platform: string, edition: string) => invokeCommand("start_browser_authorization", { platform, edition }),
  browserAuthorizationStatus: (id: string) => invokeCommand("browser_authorization_status", { id }),
  cancelBrowserAuthorization: (id: string) => invokeCommand("cancel_browser_authorization", { id }),
  saveBrowserConnection: (id: string, name: string, serve = true) => invokeCommand("save_browser_connection", { id, name, serve }),
  currentConnections: () => invokeCommand("current_connections"),
  connectionKind: (platform: string) =>
    invokeCommand("connection_kind", { platform }),
  connectionUpdateBilling: (id: string, billingMode: "auto" | "api" | "subscription" | "free", priceMultiplier: number) =>
    invokeCommand("connection_update_billing", { id, billingMode, priceMultiplier }),
  connectionUnredactedSet: (id: string, unredacted: boolean) =>
    invokeCommand("connection_unredacted_set", { id, unredacted }),
  setConnectionQuotaExtras: (id: string, input: QuotaExtrasInput) =>
    invokeCommand("connection_set_quota_extras", { id, input }),
  connectionSyncUpstreamPricing: (id: string, group?: string | null, discountMultiplier?: number | null) =>
    invokeCommand("connection_sync_upstream_pricing", {
      id,
      group: group ?? null,
      discountMultiplier: discountMultiplier ?? null,
    })
}
