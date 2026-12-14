import { providersApi } from "./providersApi"
import { invoke, type ProvenanceDto } from "./api"

/** 档位自选集合（wiring_store::TierModels）；null 档 = 跟随主模型 */
export interface TierModels { opus?: string | null; sonnet?: string | null; haiku?: string | null; fable?: string | null; autoMode?: string | null }
export interface WiringStatusDto {
  agent: string
  wired: boolean
  config_path: string | null
  notice: string | null
  reason: string | null
  state?: "idle" | "pending" | "wired" | null
  drift?: "pending" | "removed" | "changed" | "foreign" | "unreachable" | "model_changed" | "credential_outdated" | null
  codex_mode?: "oauth" | "provider" | null
  current_model?: string | null
  current_resolved?: string | null
  supports_direct?: boolean
  wiring_mode?: "relay" | "direct" | "direct_bridge" | null
  direct_connection_id?: string | null
  direct_connection_name?: string | null
  direct_kind?: "api" | "auth" | null
  is_relay_wired?: boolean
  is_direct_wired?: boolean
  is_native_direct?: boolean
  is_direct_bridge?: boolean
  direct_transport?: "native" | "bridge" | null
  direct_upstream_protocol?: string | null
  direct_caller_protocol?: string | null
}

/** 通用接入的自定义工具（与后端 `custom_agents::CustomAgentView` 一致；不含原值快照） */
export interface CustomAgentDto {
  id: string
  name: string
  slug: string
  config_path: string
  format: "json" | "toml" | "env"
  base_url_key: string
  auth_key: string
  model_key: string | null
  base_suffix: string
  installed: boolean
  wired: boolean
  drift: "changed" | "removed" | null
  model: string | null
}

export interface CustomAgentInputDto {
  name: string
  config_path: string
  format: "json" | "toml" | "env"
  base_url_key: string
  auth_key: string
  model_key: string | null
  base_suffix: string | null
}

/** 模型路由今日概览（画板 V5-3 四项指标） */
export interface DayOverviewDto {
  today: number
  yesterday: number
  /** 失败后换下一个成员的请求数 */
  reroutes: number
  /** 最后一次尝试仍失败、Agent 真正收到错误的请求数 */
  errors: number
  /** 今天各 agent 的请求数 */
  by_agent: Record<string, number>
  /** 流水保留范围可能不足以覆盖所选时间段 */
  partial: boolean
  /** 部分流水缺少可靠请求身份，无法确定是否属于同一次请求 */
  identity_incomplete: boolean
  last_error: RouteLogDto | null
  /** 来源元数据（网关流水、按请求计）；老后端缺失 */
  provenance?: ProvenanceDto | null
}

/** 接线改动预览的一行：+ 新增、- 删除、空格 = 未改动上下文、… = 折叠的未改动段 */
export interface WiringDiffLineDto {
  op: "+" | "-" | " " | "…"
  text: string
}

/** 一个配置文件的改动（密钥已在后端遮住） */
export interface WiringFileDiffDto {
  /** 展示路径，用户目录写成 ~ */
  path: string
  /** 对比前文件是否存在 */
  existed: boolean
  /** 改动的键数 */
  keys: number
  lines: WiringDiffLineDto[]
}

export interface WiringPreviewDto {
  /** wire = 接入前的写入预览；wired = 已接入时 Jolu 改了什么（断开时逐键还原） */
  mode: "wire" | "wired"
  files: WiringFileDiffDto[]
}

/** Agent 自动发现（A1/A2）：探测本机装了哪些 agent；state 为 installed / cli_missing / not_found */
export interface AgentDiscoveryDto {
  agent: string
  name: string
  installed: boolean
  state: "installed" | "cli_missing" | "not_found"
  /** 最强证据：config_file / config_dir / bin */
  evidence: "config_file" | "config_dir" | "bin" | null
  cli_found: boolean
  cli_path: string | null
}

export interface GatewayGroupDto {
  id: string
  name: string
  sort: number
  members: string[]
}

export interface GatewayGroupsDto {
  sources: GatewayGroupDto[]
  agents: GatewayGroupDto[]
}

export type GroupKind = "source" | "agent"

export interface CatalogModelDto {
  id: string
  source: string
  slug: string
  model: string
  kind: "auth" | "api" | string
  status: string
  /** models.dev 元数据（P4.2）：缺失表示目录里没有这个模型的资料 */
  context_window?: number
  max_output?: number
  label?: string
  /** 同厂商池内可承载该模型的通道数 */
  channel_count?: number
}

export interface VendorPoolChannelDto {
  connection_id: string
  name: string
  kind: "auth" | "api" | string
  masked: string
  account_email: string | null
  status: string
  rank: number
  cooldown_remaining_ms: number
  is_default: boolean
}

export interface VendorPoolModelDto {
  model: string
  label: string | null
  context_window: number | null
  enabled: boolean
  manual: boolean
  avg_duration_ms: number | null
  channel_count: number
}

export interface VendorPoolDto {
  pool_slug: string
  vendor_name: string
  platform: string
  kind: "auth" | "api" | string
  is_default: boolean
  channels: VendorPoolChannelDto[]
  models: VendorPoolModelDto[]
}

/** 命名客户端 Key 的列表条目（与后端 `ClientKeySummary` 一致，不含原文）。 */
export interface ClientKeySummaryDto {
  name: string
  masked: string
  tokens_per_day: number | null
  requests_per_day: number | null
  created_ms: number
  /** 过期时间（毫秒）；null = 永不过期 */
  expires_ms: number | null
  /** 模型白名单；null = 不限 */
  models: string[] | null
  /** 只读：只放行查询类请求 */
  read_only: boolean
  last_used_ms: number | null
  today_requests: number
  /** 同时请求数上限；null = 不限（超出的请求排队，不拒绝） */
  max_concurrency?: number | null
  /** Token 与费用（美元）上限；null = 不限 */
  budget?: KeyBudgetDto
  /** 只能用的连接 id；null = 不限 */
  accounts?: string[] | null
  /** 今日 / 本周 / 本月已花：[Token, 美元] */
  spend?: [number, number][]
}

export interface KeyBudgetDto {
  tokens_per_day?: number | null
  tokens_per_week?: number | null
  tokens_per_month?: number | null
  cost_per_day?: number | null
  cost_per_week?: number | null
  cost_per_month?: number | null
}

/** 路由分组成员（与后端 `GroupMember` 一致）：`paused_until_ms` 缺省 = 未暂停，保存时须原样带回。 */
export interface GroupMemberDto {
  slug: string
  model: string
  paused_until_ms?: number | null
  /** 「轮转」权重；缺省按 1 */
  weight?: number | null
  /** 「按意图」档位：light = 轻档；缺省 = 强档 */
  tier?: string | null
}

/** 「按意图」分组的判定配置（与后端 `IntentConfig` 一致） */
export interface IntentConfigDto {
  classifier: string
  timeout_ms?: number | null
}

/** Profile（与后端 `profiles::Profile` 一致）；extras 是 2.7 起保存的档位 / 子代理 / 默认来源 / 常用模型 */
export interface ProfileDto {
  name: string
  agents: Record<string, string>
  created_ms: number
  extras?: {
    agents?: Record<string, { subagent_model?: string | null; tiers?: TierModels | null }>
    default_connection?: string | null
    favorites?: string[]
  }
}

/** 网关中间件（与后端 `gateway::middleware::Middleware` 一致）。 */
export interface MiddlewareDto {
  name: string
  kind: string
  config: Record<string, unknown>
  enabled: boolean
  sort: number
}

/** 签发结果：`key` 是原文，仅此一次可见。 */
export interface IssuedClientKeyDto {
  name: string
  key: string
  tokens_per_day: number | null
  requests_per_day: number | null
  expires_ms: number | null
  models: string[] | null
  read_only: boolean
}

export interface RouteLogDto {
  /** 自增流水 id：分页的稳定行标识（旧版后端不返回） */
  id?: number
  ts: number
  agent: string | null
  requested_model: string
  source: string | null
  upstream_model: string | null
  status_code: number | null
  result: "ok" | "rejected" | "failed" | string
  duration_ms: number | null
  connection_id?: string | null
  session_platform?: string | null
  session_id?: string | null
  /** 同一次网关请求的编号：分组成员转移时各次尝试共享它（进程内递增，重启后从头计；旧行为 null） */
  request_id?: number | null
  request_uid?: number | null
  /** `bare`：请求用的是不带来源前缀的裸名（目录第一个来源或默认来源兜底） */
  resolved_from?: string | null
  /** 请求时生效的 Profile 名 */
  profile?: string | null
  /**
   * 路由决策的一句话解释（P2-4）：分组策略、选中成员、降级原因。
   * 只在经过分组或确有降级时有值；普通单来源请求为 null。
   */
  decision?: string | null
  /** 隐私脱敏实际遮蔽处数 */
  masked_count?: number
  /** 隐私脱敏仅提醒（warn）处数 */
  warned_count?: number
  /** 关联的进程内脱敏记录 ID（供路由流水点击徽章定位） */
  mask_record_id?: number | null
}

/** 路由流水的一页（与后端 `RouteLogPage` 一致）。 */
export interface RouteLogPageDto {
  rows: RouteLogDto[]
  page: number
  page_size: number
  /** 查询上界内、当前保留范围内的总行数 */
  total: number
  /** 没有数据时为 0 */
  page_count: number
  /** 本次浏览的查询上界；翻页时带回，刷新时传 null 重新建立 */
  upper_id: number | null
}

/** 在途请求（与后端 `LiveRequest` 一致）。 */
export interface LiveRequestDto {
  request_id: number
  ts: number
  agent: string | null
  requested_model: string
  source: string
  connection_id: string | null
  session_platform: string | null
  session_id: string | null
}

/** 会话经网关到某个连接的历史关联（保留范围内）。 */
export interface SessionLinkDto {
  session_platform: string
  session_id: string
  connection_id: string | null
  source: string | null
  requested_model: string
  upstream_model: string | null
  agent: string | null
  last_ts: number
  requests: number
}

export interface SessionTokensDto {
  fresh_input: number | null
  cache_read: number | null
  cache_write: number | null
  output: number | null
  /** 只有四个分项都可信时才有值 */
  total: number | null
  /** known：分项完整；partial：有分项缺失；missing：会话线程里还没有这条会话 */
  state: "known" | "partial" | "missing"
}

export interface GatewaySessionDto {
  platform: string
  session_id: string
  agent: string | null
  title: string | null
  cwd: string | null
  thread_last_ts: number | null
  gateway_last_ts: number | null
  /** 会话线程状态；还没采集到时为 null */
  thread_status: "running" | "done" | "failed" | "recent" | "usage_only" | string | null
  tokens: SessionTokensDto
  links: SessionLinkDto[]
}

export interface SessionsOverviewDto {
  /** 在途快照对应的事件序号：只应用序号更大的实时事件 */
  seq: number
  at: number
  in_flight: LiveRequestDto[]
  sessions: GatewaySessionDto[]
}

/* ── V10 Agent 上下文观察（后端 gateway/context/query.rs；未知一律为 null，不是 0）── */

export type ContextKind = "system" | "tools" | "skills" | "memory" | "files" | "results" | "chat" | "unknown"
export type ContextState = "analyzing" | "ready" | "unsupported" | "no_body" | "failed"

export interface ContextItemDto { name: string; tag: string; n?: number; tokens: number }
export interface ContextPartDto { kind: ContextKind; tokens: number; items: ContextItemDto[] }

/** 一条上下文快照的概要与链路 */
export interface ContextSnapshotSummaryDto {
  id: number
  session_platform: string
  session_id: string
  request_id: number | null
  ts: number
  state: ContextState | string
  protocol: string
  /** 上游实测的输入总量（含缓存读写） */
  input_tokens: number | null
  output_tokens: number | null
  cache_read: number | null
  window_tokens: number | null
  /** 本地估算总量（校准后仍保留，用来提示偏差） */
  estimated: number | null
  counted: boolean
  error: string | null
  agent: string | null
  requested_model: string | null
  upstream_model: string | null
  source: string | null
  route_result: string | null
  status_code: number | null
  duration_ms: number | null
  connection_id: string | null
  connection_name: string | null
  connection_platform: string | null
}

/** 会话列表一行：最近一次快照 + 最近一次 ready 的时间 + 保留条数 */
export interface ContextSessionRowDto extends ContextSnapshotSummaryDto {
  last_ready_ts: number | null
  snapshots: number
}

export interface ContextToolGroupDto { tool: string; count: number; tokens: number }

export interface ContextSnapshotDetailDto extends ContextSnapshotSummaryDto {
  parts: ContextPartDto[] | null
  tools: ContextToolGroupDto[]
}

export interface ContextItemRowDto { kind: ContextKind; name: string; tag: string; n: number | null; tokens: number; share: number | null }

export interface ContextToolResultDto {
  tool: string
  target: string | null
  kind: ContextKind
  tokens: number
  lines: number
  exit_code: number | null
  masked: boolean
  summary: string
  captured: boolean
}

/** 网关总览（与后端 `GatewayStatus` 一致；不含任何凭证）。 */
export interface GatewayStatusDto {
  mode: "observe" | "relay" | string
  enabled: boolean
  port: number
  circuit_threshold: number
  auto_escape: boolean
  default_connection: string | null
  bridge_active?: boolean
  bridge_port?: number | null
  bridge_agents?: string[]
  wiring: WiringStatusDto[]
}

export type GatewayMode = "observe" | "relay"

export interface SourceCapabilityDto {
  connection_id: string
  can_serve: boolean
  state: "ready" | "needs_auth" | "unsupported"
  reason: string
}

/** 批量加入 / 移出模型池的单项结果 */
export interface ServeBatchItemDto {
  connection_id: string
  ok: boolean
  error: string | null
}

/** 来源经网关的使用情况（路由流水保留范围内） */
export interface SourceUsageDto {
  connection_id: string
  last_ts: number
  requests: number
  failed: number
}

export interface GatewayPortOutcomeDto {
  port: number
  restored: string[]
  skipped: string[]
  failed: string[]
  stopped: boolean
}

/** 支持通过 `gateway_refresh_models` 向官方上游实时拉取模型清单的订阅平台。 */
export const LIVE_FETCH_AUTH_PLATFORMS = new Set(["codex", "zcode", "grok", "gemini", "qoder", "trae", "workbuddy", "croli", "mimo", "minimax", "codearts"])

export function canLiveFetchModels(platform: string, kind: string): boolean {
  return kind === "api" || LIVE_FETCH_AUTH_PLATFORMS.has(platform)
}

export const gatewayApi = {
  sourceCapabilities: () => invoke<SourceCapabilityDto[]>("gateway_source_capabilities"),
  accessKey: (refresh: boolean) => invoke<string>("gateway_access_key", { refresh }),
  copyKey: () => invoke<void>("gateway_copy_key"),
  status: () => invoke<GatewayStatusDto>("gateway_status"),
  /** Agent 自动发现（A1/A2，只读）：本机装了哪些 agent。`force`（「重新检测」）丢掉后端的命令查找缓存再找 */
  agentDiscovery: (force = false) => invoke<AgentDiscoveryDto[]>("agent_discover", { force }),
  /** 切换模式；切回 observe 时后端会先还原全部接线 */
  setMode: (mode: GatewayMode, defaultConnection: string | null) =>
    invoke<unknown>("gateway_set_mode", { mode, defaultConnection }),
  /** 推荐一个当前可绑定的空闲端口（避开已占用及 Windows 保留端口段） */
  suggestPort: () => invoke<number>("gateway_suggest_port"),
  /** 修改本机路由监听端口；已有工具接入时须传 restoreWired = true 先还原工具并停止中转 */
  setPort: (port: number, restoreWired = false) =>
    invoke<GatewayPortOutcomeDto>("gateway_set_port", { port, restoreWired }),
  /**
   * 设置 / 清除默认来源。无前缀模型名只能靠它兜底，否则会被网关拒绝（未带来源前缀）。
   * 只接受已在模型池中的连接。
   */
  setDefaultSource: (connectionId: string | null) => invoke<string | null>("gateway_set_default_source", { connectionId }),
  /** 实时拉取模型清单并落库，保留网关 API 兼容入口。 */ refreshModels: providersApi.refreshModels,
  /* ── 局域网共享与命名客户端 Key（P8.3 后端已就绪） ── */

  /** 局域网共享开关；绑定地址在网关下次启动监听时生效。 */
  setSharedLan: (on: boolean) => invoke<{ gateway_shared_lan?: boolean }>("gateway_shared_lan_set", { on }),
  /** 客户端 Key 列表：只有掩码与限额，原文不出后端。 */
  clientKeys: () => invoke<ClientKeySummaryDto[]>("gateway_client_keys_list"),
  /** 签发客户端 Key：同时加密保存在本机，后续可随时查看或一键复制。 */
  issueClientKey: (
    name: string,
    requestsPerDay?: number | null,
    tokensPerDay?: number | null,
    options?: { expiresMs?: number | null; models?: string[] | null; readOnly?: boolean },
  ) =>
    invoke<IssuedClientKeyDto>("gateway_client_key_issue", {
      name,
      requestsPerDay: requestsPerDay ?? null,
      tokensPerDay: tokensPerDay ?? null,
      expiresMs: options?.expiresMs ?? null,
      models: options?.models ?? null,
      readOnly: options?.readOnly ?? false,
    }),
  /** 客户端 Key：撤销、解密、复制与限额设置 */
  revokeClientKey: (name: string) => invoke<void>("gateway_client_key_revoke", { name }),
  revealClientKey: (name: string) => invoke<string>("gateway_client_key_reveal", { name }),
  copyClientKey: (name: string) => invoke<void>("gateway_client_key_copy", { name }),
  /** 命名 Key 的 Token / 费用上限与账号范围；字段留 null 即不限 */
  setClientKeyLimits: (name: string, budget: KeyBudgetDto, accounts: string[] | null) =>
    invoke<void>("gateway_client_key_limits_set", { name, budget, accounts }),
  /** 命名 Key 的同时请求数上限：null = 不限，1–1000 */
  setClientKeyConcurrency: (name: string, cap: number | null) => invoke<void>("gateway_client_key_concurrency_set", { name, cap }),

  /** 网关中间件：按 sort 顺序在选路前改写请求体；保存前后端会试跑配置。 */
  middlewares: () => invoke<MiddlewareDto[]>("gateway_middleware_list"),
  saveMiddleware: (row: MiddlewareDto) =>
    invoke<MiddlewareDto>("gateway_middleware_save", { name: row.name, kind: row.kind, config: row.config, enabled: row.enabled, sort: row.sort }),
  deleteMiddleware: (name: string) => invoke<void>("gateway_middleware_delete", { name }),

  /** Profile（配置一键切换）：保存当前已接线 agent 的主模型快照，应用时逐个重放接线。 */
  profilesList: () => invoke<ProfileDto[]>("gateway_profiles_list"),
  profilesSave: (name: string) => invoke<{ name: string; agents: Record<string, string>; created_ms: number }>("gateway_profiles_save", { name }),
  profilesDelete: (name: string) => invoke<boolean>("gateway_profiles_delete", { name }),
  profilesApply: (name: string) =>
    invoke<{ switched: string[]; skipped: string[]; message: string }>("gateway_profiles_apply", { name }),
  /** 路由分组（`group/<slug>`）：成员按策略分摊与转移。 */
  groupList: () => invoke<{ id: string; slug: string; name: string; strategy: string; members: GroupMemberDto[]; created_ms: number; intent?: IntentConfigDto | null; hide_members?: boolean }[]>("gateway_routing_group_list"),
  groupCreate: (slug: string, name: string, strategy: string, members: GroupMemberDto[], intent?: IntentConfigDto | null, hideMembers?: boolean) =>
    invoke<unknown>("gateway_routing_group_create", { slug, name, strategy, members, intent: intent ?? null, hideMembers: hideMembers ?? null }),
  groupUpdate: (slug: string, patch: { name?: string; strategy?: string; members?: GroupMemberDto[]; intent?: IntentConfigDto | null; hideMembers?: boolean }) =>
    invoke<unknown>("gateway_routing_group_update", { slug, ...patch }),
  groupSetHideMembers: (slug: string, hideMembers: boolean) =>
    invoke<void>("gateway_routing_group_set_hide_members", { slug, hideMembers }),
  groupDelete: (slug: string) => invoke<unknown>("gateway_routing_group_delete", { slug }),
  /** 厂商池列表与池内顺序 / 模型开关控制（S-01 / S-02） */
  pools: () => invoke<VendorPoolDto[]>("gateway_pools"),
  poolPrioritize: (connectionId: string) => invoke<void>("gateway_pool_prioritize", { connectionId }),
  poolRestoreCooldown: (connectionId: string) => invoke<void>("gateway_pool_restore_cooldown", { connectionId }),
  poolSetModelEnabled: (poolSlug: string, model: string, enabled: boolean) =>
    invoke<void>("gateway_pool_set_model_enabled", { poolSlug, model, enabled }),
  poolSetAllModels: (poolSlug: string, enabled: boolean) =>
    invoke<void>("gateway_pool_set_all_models", { poolSlug, enabled }),
  poolAddManualModel: (poolSlug: string, model: string) =>
    invoke<void>("gateway_pool_add_manual_model", { poolSlug, model }),
  /** 连接进出模型池 */
  setServe: (connectionId: string, enabled: boolean) =>
    invoke<void>("gateway_set_serve", { connectionId, enabled }),
  /** 批量进出模型池：逐项返回结果，单个失败不影响其他来源 */
  setServeMany: (connectionIds: string[], enabled: boolean) =>
    invoke<ServeBatchItemDto[]>("gateway_set_serve_many", { connectionIds, enabled }),
  /** 各来源最近使用时间与请求数 */
  sourceUsage: () => invoke<SourceUsageDto[]>("gateway_source_usage"),
  /** 接入 / 断开工具；`model` 只对 Claude Code 有意义（`<来源>/<模型>`），不传则不改模型映射。 */
  setWiring: (agent: string, wired: boolean, model?: string | null, subagentModel?: string | null, tiers?: TierModels) =>
    invoke<string>("gateway_wiring_set", { agent, wired, model: model ?? null, subagentModel: subagentModel ?? null, tiers: tiers ?? null }),
  /** 档位自选（`wiring_store::TierModels`）：`model[:effort]`，某档 null = 跟随主模型。 */
  setWiringTiers: (agent: string, tiers: TierModels | null) =>
    invoke<string>("gateway_wiring_set", { agent, wired: true, tiers }),
  /** 接线记录里实际写入的模型 / 档位 / 直连模式 */
  wiringApplied: (agent: string) =>
    invoke<{
      model: string | null; subagent_model: string | null; tiers: TierModels | null; wiring_mode?: string | null
      direct_connection_id?: string | null; direct_connection_name?: string | null; direct_kind?: string | null
    } | null>("gateway_wiring_applied", { agent }),
  /** 局域网共享的来源地址白名单（IP / CIDR）；空数组 = 不限；立即生效 */
  allowIpsSet: (list: string[]) => invoke<unknown>("gateway_allow_ips_set", { list }),
  /** 白名单是否被 JOLU_ALLOW_IPS 环境变量接管 */
  allowIpsFromEnv: () => invoke<boolean>("gateway_allow_ips_from_env"),
  /** 立即刷新 models.dev 模型元数据；返回 [模型数, 拉取时间] */
  modelsDevRefresh: () => invoke<[number, number]>("gateway_models_dev_refresh"),
  /** 模型元数据现状：[拉取时间（0 = 内置快照）, 模型数] */
  modelsDevStatus: () => invoke<[number, number]>("gateway_models_dev_status"),
  /** 改动预览（F6）：已接入且不传模型 / 档位时为「Jolu 改了什么」（mode = wired），否则为「将要写成什么」（mode = wire） */
  wiringPreview: (agent: string, model?: string | null, subagentModel?: string | null, tiers?: TierModels | null) =>
    invoke<WiringPreviewDto>("gateway_wiring_preview", { agent, model: model ?? null, subagentModel: subagentModel ?? null, tiers: tiers ?? null }),
  /** Claude Code 长对话压缩（B5）："" = 272K 时压缩，"full" = 完整窗口，其余为自定义大小（272k / 1M / 400000） */
  longContextSet: (value: string) => invoke<string>("gateway_long_context_set", { value }),
  /** Claude Code 新会话默认思考强度（effortLevel）："" = 默认不覆盖，或 low / medium / high / xhigh / max */
  effortLevelSet: (value: string) => invoke<string>("gateway_effort_level_set", { value }),
  /** 接线前的提醒（只读），如 Claude Code 同时设了顶层 model 与 env.ANTHROPIC_MODEL */
  wiringPreflight: (agent: string) => invoke<string[]>("gateway_wiring_preflight", { agent }),
  /** 接受漂移：只清接线记录，不改用户的配置文件 */
  acceptWiring: (agent: string) => invoke<void>("gateway_wiring_accept", { agent }),
  /** 逃生门：还原全部接线并停网关 */
  escape: () => invoke<string>("gateway_escape"),
  /** 来源分组 / Agent 分组（只影响排序） */
  groups: () => invoke<GatewayGroupsDto>("gateway_groups"),
  createGroup: (kind: GroupKind, name: string) => invoke<GatewayGroupDto>("gateway_group_create", { kind, name }),
  renameGroup: (kind: GroupKind, id: string, name: string) => invoke<void>("gateway_group_rename", { kind, id, name }),
  deleteGroup: (kind: GroupKind, id: string) => invoke<void>("gateway_group_delete", { kind, id }),
  moveToGroup: (kind: GroupKind, member: string, groupId: string | null) =>
    invoke<void>("gateway_group_move", { kind, member, groupId }),
  reorderGroups: (kind: GroupKind, ids: string[]) => invoke<void>("gateway_group_reorder", { kind, ids }),
  /** 改菜单 id；旧 id 之后请求会得到 404 说明 */
  setSlug: (connectionId: string, slug: string) => invoke<string>("gateway_set_slug", { connectionId, slug }),
  /** 模型清单（只读缓存，不打上游） */
  catalog: () => invoke<CatalogModelDto[]>("gateway_catalog"),
  /** 最近 20 条路由流水（灵动岛用） */
  routeLog: () => invoke<RouteLogDto[]>("gateway_route_log"),
  /** 路由流水分页；upperId 为 null 时以最新一条建立查询范围 */
  routeLogPage: (page: number, pageSize: number, upperId: number | null) =>
    invoke<RouteLogPageDto>("gateway_route_log_page", { page, pageSize, upperId }),
  /** 模型来源 → 最近会话：在途快照 + 经网关会话 + 权威 Token */
  sessionsOverview: () => invoke<SessionsOverviewDto>("gateway_sessions_overview"),
  /** 模型路由概览：按请求计；`range` 可为 today / yesterday / 7d / 30d。 */
  dayOverview: (range?: string) => invoke<DayOverviewDto>("gateway_day_overview", { range: range ?? null }),
  /* ── V10 上下文观察 ── */
  contextSessions: () => invoke<ContextSessionRowDto[]>("gateway_context_sessions"),
  contextSnapshot: (platform: string, sessionId: string, snapshotId: number | null = null) =>
    invoke<ContextSnapshotDetailDto | null>("gateway_context_snapshot", { platform, sessionId, snapshotId }),
  contextItems: (snapshotId: number, kind: ContextKind | null = null, search: string | null = null) =>
    invoke<ContextItemRowDto[] | null>("gateway_context_items", { snapshotId, kind, search }),
  contextToolItems: (snapshotId: number, tool: string | null = null) =>
    invoke<ContextToolResultDto[] | null>("gateway_context_tool_items", { snapshotId, tool }),
  contextHistory: (platform: string, sessionId: string) =>
    invoke<ContextSnapshotSummaryDto[]>("gateway_context_history", { platform, sessionId }),
  /* ── 通用接入（P1-1） ── */
  customAgents: () => invoke<CustomAgentDto[]>("custom_agents_list"),
  customAgentAdd: (input: CustomAgentInputDto) => invoke<CustomAgentDto>("custom_agents_add", { input }),
  customAgentRemove: (id: string) => invoke<void>("custom_agents_remove", { id }),
  customAgentWire: (id: string, model: string | null) => invoke<CustomAgentDto>("custom_agents_wire", { id, model }),
  customAgentUnwire: (id: string) => invoke<boolean>("custom_agents_unwire", { id }),
  customAgentPreview: (id: string, model: string | null) => invoke<WiringPreviewDto>("custom_agents_preview", { id, model }),
  /** 本机局域网地址（出口 IPv4）；没有网络时为 null */
  lanAddress: () => invoke<string | null>("gateway_lan_address"),
  /** `partial`：流水已滚动删除过今天的部分，计数只是下限（老后端缺失） */
  todayCounts: () => invoke<{ since: number; at: number; ok: number; rejected: number; failed: number; partial?: boolean }>("gateway_today_counts"),
}
