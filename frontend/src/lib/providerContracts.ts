export type Freshness = boolean | { maxAgeMs: number }

export function freshnessArgs(value: Freshness): { force: boolean; maxAgeMs?: number } {
  return typeof value === "boolean" ? { force: value } : { force: false, maxAgeMs: Math.max(0, Math.round(value.maxAgeMs)) }
}

export function normalizeQuota(state: QuotaStateDto | ObservedQuotaDto): QuotaStateDto {
  if (state.state !== "observed") return state
  return { state: "ok", windows: state.windows, plan: null, confidence: "derived", observed_at_ms: state.observed_at_ms, reason: state.reason }
}

export type QuotaStateDto =
  | {
      state: "ok"; windows: QuotaWindowDto[]; plan: string | null; account?: AccountQuotaMetadata | null
      /**
       * 运行时置信度（4.3）：缺省 / official = 官方接口；derived = 网关转发时读到的限流头观测
       * （窗口名已写「上次请求观测 HH:MM」），此时 `observed_at_ms` 与 `reason`（为什么没有官方值）一并给出
       */
      confidence?: "official" | "derived"
      observed_at_ms?: number
      reason?: string
    }
  | { state: "unsupported"; reason: string }
  | { state: "forbidden"; reason: string }
  | { state: "unauthorized"; reason: string }
  | { state: "rate_limited"; reason: string }
  | { state: "failed"; reason: string }

export interface QuotaWindowDto {
  key: string
  window_name: string
  used_percent: number | null
  amount_text: string | null
  remaining_text?: string | null
  resets_at: string | null
}

export interface AccountQuotaMetadata {
  /** 官方明确提供的逐范围绝对数；缺失项不可从旧汇总文本反推。 */
  amount_ranges?: { key: string; name: string; total: number | null; remaining: number | null; unit: string; used?: number | null; calculated_remaining?: number | null; unlimited?: boolean
    /** 本项截止时间；cycle = 本计费周期结束，validity = 该权益包自身有效期结束。缺失表示来源没给 */
    ends_at?: string | null; ends_kind?: "cycle" | "validity" | null }[] | null
  subscription_status: "active" | "expired" | "inactive" | "unknown"
  expires_at: string | null
  subscription_source: "live" | "local_snapshot" | "unavailable"
  observed_at: string | null
  reset_credits: { available_count: number | null; applicable_available_count: number | null } | null
  /** 来源返回或本机客户端记录的账号邮箱 / 用户名；连接本身没有邮箱时用于展示 */
  email?: string | null
  /** 来源账单里最近几条入账 / 消耗记录；amount 为正是入账、为负是消耗，at 为来源原样的时间 */
  recent_activity?: { label: string; amount: number; unit: string; at: string }[] | null
}

export interface ObservedQuotaDto {
  state: "observed"
  windows: QuotaWindowDto[]
  observed_at_ms: number
  reason: string
}

export type ApiUsageStateDto =
  | {
      state: "ok"
      input_tokens: number
      output_tokens: number
      cache_read_tokens: number
      cache_write_tokens: number
      total_tokens: number
      cost_usd: number | null
      cost_reason: string | null
      source: string
    }
  | { state: "unsupported"; reason: string }
  | { state: "forbidden"; reason: string }
  | { state: "unauthorized"; reason: string }
  | { state: "rate_limited"; reason: string }
  | { state: "failed"; reason: string }

export type BalanceStateDto =
  | { state: "ok"; balance: number; currency: string; used: number | null }
  | { state: "unsupported"; reason: string }
  | { state: "forbidden"; reason: string }
  | { state: "unauthorized"; reason: string }
  | { state: "rate_limited"; reason: string }
  | { state: "failed"; reason: string }

export type ApiProtocol = "openai" | "openai_responses" | "anthropic" | "gemini"

export interface ConnectionDto {
  edition?: string | null
  account_email?: string | null

  service?: "opencode-go" | "openai" | "openai-compatible" | null
  id: string
  platform: string
  kind: "auth" | "api"
  name: string
  label: string
  masked: string
  status: "connected" | "expired" | "invalid" | "offline" | "paused"
  last_sync_text: string | null
  /** sub2api 等自建网关地址；地址不是凭证，可回显 */
  base_url: string | null
  /** 手动添加时保存的默认参数；本机读取与历史连接为 null */
  model: string | null
  effort: string | null
  context_1m: boolean | null
  /** 自定义供应商的接口协议；其他平台为 null */
  protocol: ApiProtocol | null
  /** 连接显式支持的多协议列表（至少 1 项；旧连接回退单协议） */
  supported_protocols?: ApiProtocol[]
  /** 可选分协议端点覆盖（协议 -> Base URL） */
  protocol_urls?: Partial<Record<ApiProtocol, string>>
  /** 账号汇聚网关：是否进入模型池对外服务（后端默认 false） */
  serve_enabled?: boolean
  /** 模型入口的持久化菜单 id 前缀（`<slug>/<model>`）；改名不变 */
  slug?: string | null
  /** 同厂商自动归并的厂商池标识 */
  pool_slug?: string | null
  /** 厂商池内先后顺位（越小越优先） */
  pool_rank?: number
  /** 单账号自动签到开关 */
  auto_checkin?: boolean
  /** 本机/局域网 API 连接免脱敏开关（默认 false；公网与订阅永远不生效） */
  unredacted?: boolean
  /** ZCode 订阅通道手动锁定（待确认，无画板）：start-plan / coding-plan；null = 自动双通道 */
  start_channel?: "start-plan" | "coding-plan" | null
  billing_mode?: "auto" | "api" | "subscription" | "free"
  price_multiplier?: number
  budget_daily_usd?: number | null
  budget_monthly_usd?: number | null
  budget_action?: "alert" | "block"
  has_quota_extras?: boolean
  quota_extras_hint?: string | null
}

export interface ImportScanDto {
  drafts: (ImportDraftDto | ImportSourceErrorDto)[]
  skipped?: ImportSkippedDto[]
}

export interface ImportDraftDto {
  /** 稳定引用，apply 原样回传给后端 */
  reference: string
  /** 来源应用：magpie / cc-switch / claude-code / codex */
  source: string
  /** 来源里的位置（settings.json env / config.toml / Magpie 目录 / …） */
  from: string
  name: string
  baseUrl: string
  protocol: "openai" | "anthropic"
  keyMasked: string
  /** 后端按 secret + baseUrl 或账号身份比对是否已在 Jolu 存在，前端默认不勾选防重复 */
  alreadyExists?: boolean
  /** API Key（"api"）或订阅/会话接管（"auth"）；订阅接管默认不勾选且提示双开风险 */
  kind?: "api" | "auth"
  platform?: string
  edition?: string | null
  account?: string | null
  handoverWarning?: string | null
}

export interface ImportSourceErrorDto {
  source: string
  error: string
}

export interface ImportSkippedDto {
  source: string
  name: string
  reason: string
}

export interface MagpieCustomScanDto {
  drafts: ImportDraftDto[]
  skipped: ImportSkippedDto[]
  needsPassphrase: boolean
  fromLabel: string
}

export interface ImportApplyResultDto {
  created: string[]
  failed: ImportApplyFailureDto[]
}

export interface ImportApplyFailureDto {
  reference: string
  name: string
  reason: string
}

export interface FetchResult {
  ok: boolean
  masked: string | null
  message: string
  /** 扫描过的路径与环境变量，界面需说明读取范围 */
  scanned: string[]
  /** 本次是否真的写入了变更；按钮据此区分「已更新」与「已是最新」 */
  changed: boolean
}

export interface Candidate {
  base_url?: string | null
  platform: string
  kind: "auth" | "api"
  suggested_name: string
  masked: string
}

export interface LoginDetectionDto {
  found: boolean
  masked: string | null
  account: string | null
  plan: string | null
  sources: string[]
  message: string | null
}

export interface ConnectionInfo {
  kind: "auth" | "api" | null
  label: string | null
}

export type QuotaExtrasInput =
  | { kind: "clear" }
  | { kind: "volcengine"; access_key_id: string; secret_access_key: string }
  | { kind: "tencent"; secret_id: string; secret_key: string }
  | { kind: "stepfun"; paste: string }

export interface QuotaExtrasResultDto {
  has_quota_extras: boolean
  quota_extras_hint?: string | null
}

export interface UpstreamPricingSyncResultDto {
  source: string
  group_used: string | null
  group_ratio: number | null
  available_groups: { name: string; ratio: number }[]
  synced: number
  skipped_per_call: number
  discount_applied: number
  note: string
}

export interface CommandMap {
  gateway_refresh_models: { args: { connectionId: string }; result: string[] }
  stepfun_plan_bookmarklet: { args: Record<never, never>; result: string }
  read_local_connections: { args: { platform: string; kind: "auth" | "api"; name: string | null; edition: string | null; serve: boolean | null; }; result: { added: number; existing: number; warnings?: string[] } }
  connection_quota: { args: { force: boolean; maxAgeMs?: number; id: string; }; result: QuotaStateDto | ObservedQuotaDto }
  connection_api_usage: { args: { force: boolean; maxAgeMs?: number; id: string; }; result: ApiUsageStateDto }
  connection_balance: { args: { force: boolean; maxAgeMs?: number; id: string; }; result: BalanceStateDto }
  zcode_set_channel: { args: { connectionId: string; channel: "auto" | "start-plan" | "coding-plan"; }; result: void }
  list_connections: { args: Record<never, never>; result: ConnectionDto[] }
  add_connection: { args: { input: { service?: string | null; platform: string; kind: "auth" | "api"; name: string; secret?: string | null; base_url?: string | null; model?: string | null; effort?: string | null; context_1m?: boolean | null; protocol?: ApiProtocol | null; supported_protocols?: ApiProtocol[] | null; protocol_urls?: Partial<Record<ApiProtocol, string>> | null; edition?: string | null; serve?: boolean; models?: string[] | null; }; }; result: string }
  fetch_remote_models: { args: { platform: string; baseUrl: string; secret: string; protocol: ApiProtocol | null; }; result: string[] }
  verify_custom_model: { args: { baseUrl: string; secret: string; protocol: ApiProtocol; model: string; }; result: void }
  set_connection_paused: { args: { id: string; paused: boolean; }; result: void }
  enable_connection: { args: { id: string; }; result: string }
  update_connection: { args: { id: string; name: string; baseUrl: string | null; secret: string | null; model: string | null; effort: string | null; context1m: boolean | null; protocol?: ApiProtocol | null; supportedProtocols?: ApiProtocol[] | null; protocolUrls?: Partial<Record<ApiProtocol, string>> | null; models?: string[] | null; syncDirect?: boolean | null; }; result: string[] }
  remove_connection: { args: { id: string; }; result: void }
  providers_import_scan: { args: Record<never, never>; result: ImportScanDto }
  providers_import_pick_magpie: { args: { mode: "folder" | "backup"; }; result: string | null }
  providers_import_scan_magpie: { args: { path: string; passphrase: string | null; }; result: MagpieCustomScanDto }
  providers_import_apply: { args: { references: string[]; serve: boolean; }; result: ImportApplyResultDto }
  fetch_credentials: { args: { id: string; }; result: FetchResult }
  replace_api_key: { args: { id: string; secret: string; syncDirect?: boolean | null; }; result: string[] }
  rename_connection: { args: { id: string; name: string; }; result: void }
  discover_connections: { args: Record<never, never>; result: Candidate[] }
  detect_local_login: { args: { platform: string; edition: string | null; }; result: LoginDetectionDto }
  start_browser_authorization: { args: { platform: string; edition: string; }; result: string }
  browser_authorization_status: { args: { id: string; }; result: {state: "waiting" | "ready" | "failed" | "saved"; detection: LoginDetectionDto | null; message: string | null; login_url: string | null} }
  cancel_browser_authorization: { args: { id: string; }; result: void }
  save_browser_connection: { args: { id: string; name: string; serve: boolean; }; result: string }
  current_connections: { args: Record<never, never>; result: string[] }
  connection_kind: { args: { platform: string; }; result: ConnectionInfo }
  connection_update_billing: { args: { id: string; billingMode: "api" | "auto" | "subscription" | "free"; priceMultiplier: number; }; result: void }
  connection_unredacted_set: { args: { id: string; unredacted: boolean; }; result: void }
  connection_set_quota_extras: { args: { id: string; input: QuotaExtrasInput; }; result: QuotaExtrasResultDto }
  connection_sync_upstream_pricing: { args: { id: string; group: string | null; discountMultiplier: number | null; }; result: UpstreamPricingSyncResultDto }
  local_codex_quota: { args: { force: boolean; maxAgeMs?: number; }; result: QuotaStateDto }
  local_grok_quota: { args: { force: boolean; maxAgeMs?: number; }; result: QuotaStateDto }
  local_zcode_quota: { args: { force: boolean; maxAgeMs?: number; }; result: QuotaStateDto }
}
