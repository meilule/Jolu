/**
 * 后端调用封装。
 *
 * 浏览器里（`pnpm dev` 预览）没有 Tauri，所有命令会被标记为不可用，
 * 调用方回落到 `mock/data.ts` 的设计示例——预览页因此仍然可用。
 */

import type { EventName, EventPayloads } from "@/lib/events"

export const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window

/**
 * 额度类查询的新鲜度：`true` 为用户显式刷新（跳过成功缓存）；`{ maxAgeMs }` 为定时刷新——
 * 后端缓存不超过这么久就复用，多个窗口同一周期只打一次上游，又不会把刷新间隔拖长。
 */
export type Freshness = boolean | { maxAgeMs: number }

export function freshnessArgs(value: Freshness): { force: boolean; maxAgeMs?: number } {
  return typeof value === "boolean" ? { force: value } : { force: false, maxAgeMs: Math.max(0, Math.round(value.maxAgeMs)) }
}

export const localCodexQuota = (force: Freshness = false) => invoke<QuotaStateDto>("local_codex_quota", freshnessArgs(force))

export const localGrokQuota = (force: Freshness = false) => invoke<QuotaStateDto>("local_grok_quota", freshnessArgs(force))
export const localZcodeQuota = (force: Freshness = false) => invoke<QuotaStateDto>("local_zcode_quota", freshnessArgs(force))

/** 各模块的 API 文件（如 lib/automationApi.ts）复用同一个桥接 */
export async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!isTauri) throw new Error("not-tauri")
  const { invoke } = await import("@tauri-apps/api/core")
  return invoke<T>(cmd, args)
}

export interface SourceMetrics {
  credits: number | null
  credit_requests: number
  context_ratio: number | null
  context_at_ms: number | null
  /** 区间思考 / 推理 Token 合计；来源不提供时为 null */
  reasoning: number | null
  /** 区间工具调用提示 Token 合计（Gemini tokens.tool）；来源不提供时为 null */
  tool: number | null
}

/**
 * 归因置信度。四档分开表达：
 * - `exact`：本应用请求路径（网关 / 本地代理）写入的连接，确证；
 * - `active_config`：实时采集入库时刻按本机确认生效的凭证指纹唯一匹配（2B），用青色虚线与网关确证区分；
 * - `mapped`：由 provider 端点地址或模型清单**唯一**推出；
 * - `platform`：归不出唯一一条（多命中、无匹配、缺数据），只说得出平台。
 */
export type AttributionConfidence = "exact" | "active_config" | "mapped" | "platform"

/** 本机磁盘配置当前生效的账号状态（3A；不含任何明文凭据） */
export interface LocalActiveAccountDto {
  platform: string
  kind: "auth" | "api"
  state: "matched" | "unregistered" | "gateway_wired" | "external_proxy"
  connection_id: string | null
  connection_name: string | null
  masked: string
  account_email: string | null
  base_url: string | null
  source_agent?: string | null
  updated_ms: number
}

/** 灵动岛未收录凭证「一键收录」入库结果 */
export interface EnrolledLocalAccountDto {
  connection_id: string
  platform: string
  kind: "auth" | "api"
  name: string
  models_fetched: number
  warning: string | null
}

/** 受控轻量级 Agent Hooks 状态回执（4B；不含提示词正文或密钥） */
export interface AgentHookAlertDto {
  platform: string
  kind: "waiting_approval" | "waiting_input" | "turn_complete" | "running" | "idle"
  session_id: string | null
  summary: string
  updated_ms: number
}

/** 跨平台实时活跃概览项（1A） */
export interface PlatformLiveBriefDto {
  platform: string
  running_count: number
  recent_count: number
  running_tokens: number | null
  today_tokens: number | null
  last_seen_ms: number | null
  attribution: AttributionDto
  sessions: ActiveSession[]
}

/** 请求归到的已存连接。`platform` 档不带连接——后端不给假 id，界面显示平台名。 */
export interface AttributionDto {
  connection_id: string | null
  /** 连接名（展示用，不含凭据）；`platform` 档为 null */
  name: string | null
  confidence: AttributionConfidence
}

export interface ActiveSession {
  session_id: string
  title: string
  delta_tokens: number
  last_seen_ms: number
  started_at_ms?: number | null
  running_tokens?: number | null
  state: "running" | "done" | "failed" | "recent"
  /** 这条会话最近一条请求归到的连接（旧后端不返回该字段） */
  attribution?: AttributionDto
}

/** 今日按连接分解（与后端 `usage_stats::SourceBreakdown` 一致） */
export interface SourceBreakdownDto {
  rows: { connection_id: string; name: string | null; requests: number; tokens: number | null }[]
  total_requests: number
  unattributed_requests: number
}

export interface LiveUsageDto {
  platform: string
  cursor: number
  delta_tokens: number
  delta_sessions: ActiveSession[]
  active_sessions: ActiveSession[]
  running_tokens?: number | null
  active_window_seconds: number
  today_tokens: number | null
  /**
   * `today_tokens` 的覆盖情况（共享契约 `data_contract::Coverage`）。
   * `today_tokens` 为 null 时靠它区分「今天没有记录」（known=unknown=0，真零）
   * 与「有记录但都没给 Token」（known=0、unknown>0，未知）。老后端不返回该字段。
   */
  today_token_coverage?: { total: number | null; known: number; unknown: number }
  /** 今日 Token 的来源元数据（后端 `data_contract::Provenance`）；老后端缺失 */
  today_provenance?: ProvenanceDto
  realtime_delta: boolean
  initial: boolean
  /** 本平台统计自上次推送后有变化；仅续期运行中会话的心跳为 false，统计视图据此跳过重查 */
  data_changed?: boolean
  /** 本平台正在跑的那条已存连接；`platform` 档或旧后端不返回时按平台名展示 */
  attribution?: AttributionDto
}

/** 接入方式只有官方订阅（Auth）与 API Key 两种 */
export interface ConnectionInfo {
  kind: "auth" | "api" | null
  label: string | null
}

/** 连接（§6.3）。**后端刻意不返回凭证原值**，只有 masked */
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
  protocol: "openai" | "anthropic" | null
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

export type QuotaExtrasInput =
  | { kind: "clear" }
  | { kind: "volcengine"; access_key_id: string; secret_access_key: string }
  | { kind: "tencent"; secret_id: string; secret_key: string }
  | { kind: "stepfun"; paste: string }

export interface QuotaExtrasResultDto {
  has_quota_extras: boolean
  quota_extras_hint?: string | null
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

/** 本机自动发现的连接候选，用于「+ 添加连接」预填 */
/** 「检测本机登录」结果：账号与套餐未返回时为 null，界面显示「未获取」 */
export interface LoginDetectionDto {
  found: boolean
  masked: string | null
  account: string | null
  plan: string | null
  sources: string[]
  message: string | null
}

export interface Candidate {
  base_url?: string | null
  platform: string
  kind: "auth" | "api"
  suggested_name: string
  masked: string
}

/** 自定义时间范围（§2.3）。end 为 null 表示跟随当前时刻 */
export interface CustomRange {
  start: number
  end: number | null
}

export interface ScanResult {
  files_scanned: number
  records_inserted: number
  claude_found: boolean
  codex_found: boolean
  errors: string[]
}

/** 本机导入扫描草稿（P4.3 + Magpie 一/二期）：键不出后端，keyMasked 只是掩码 */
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

export interface ImportApplyFailureDto {
  reference: string
  name: string
  reason: string
}

export interface ImportApplyResultDto {
  created: string[]
  failed: ImportApplyFailureDto[]
}

/** 单来源读取失败不拖垮其它：错误条目只有 source 与 error，不可勾选 */
export interface ImportSourceErrorDto {
  source: string
  error: string
}

/** 暂不支持直接迁移的条目（如订阅号、插件号、无 Key 云端鉴权） */
export interface ImportSkippedDto {
  source: string
  name: string
  reason: string
}

export interface ImportScanDto {
  drafts: (ImportDraftDto | ImportSourceErrorDto)[]
  skipped?: ImportSkippedDto[]
}

export interface MagpieCustomScanDto {
  drafts: ImportDraftDto[]
  skipped: ImportSkippedDto[]
  needsPassphrase: boolean
  fromLabel: string
}

export interface CollectionStatusDto {
  ok: boolean
  errors: string[]
  last_success_ms: number | null
  /** 出错文件所属的平台（claude / codex）：采集异常按平台定界，不跨平台污染会话状态 */
  failed_sources: string[]
  /** 连续失败轮数；单次瞬时错误（下一轮心跳自愈）不置异常 */
  consecutive_failures: number
}

export interface DataInfo {
  path: string
  size_bytes: number
}

export type MainIntentDto =
  | { kind: "providers"; connection_id: string }
  | { kind: "overview"; settings: AppSettings }
  | { kind: "settings"; section: string }
  | { kind: "about"; version: string }
  | { kind: "automation"; task_id: number }
  | { kind: "automation_new"; platform: string | null; session_id: string | null }
  | { kind: "sessions"; platform: string; session_id: string }
  | { kind: "usage"; platform: string | null; connection_id: string | null }

/** 在系统默认浏览器打开链接。桌面端走 opener 插件，浏览器预览用新标签 */
export async function openUrl(url: string): Promise<void> {
  if (!isTauri) {
    window.open(url, "_blank", "noopener,noreferrer")
    return
  }
  const { openUrl: open } = await import("@tauri-apps/plugin-opener")
  await open(url)
}

/** 一个额度窗口。usedPercent 为 null 时**不画进度条**（§7.4） */
export interface QuotaWindowDto {
  key: string
  window_name: string
  used_percent: number | null
  amount_text: string | null
  remaining_text?: string | null
  resets_at: string | null
}

/**
 * 额度查询状态（§2.5）。五种失败态各带原因，界面显示「—」+ 原因，
 * 绝不渲染为 0% 或满格。
 */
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

/** 后端的限流头观测状态（`QuotaState::Observed`）；进前端时由 `normalizeQuota` 换成 ok + derived */
export interface ObservedQuotaDto {
  state: "observed"
  windows: QuotaWindowDto[]
  observed_at_ms: number
  reason: string
}

/** 观测值按 ok 渲染但带上 `confidence: "derived"`，现有额度界面无需改动就能显示（窗口名已标明是观测） */
export function normalizeQuota(state: QuotaStateDto | ObservedQuotaDto): QuotaStateDto {
  if (state.state !== "observed") return state
  return { state: "ok", windows: state.windows, plan: null, confidence: "derived", observed_at_ms: state.observed_at_ms, reason: state.reason }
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

/** 余额查询状态。真实余额为零显示 0.00，查不到才显示「—」 */
export type BalanceStateDto =
  | { state: "ok"; balance: number; currency: string; used: number | null }
  | { state: "unsupported"; reason: string }
  | { state: "forbidden"; reason: string }
  | { state: "unauthorized"; reason: string }
  | { state: "rate_limited"; reason: string }
  | { state: "failed"; reason: string }

/** 直连 API Key 的官方组织用量。普通 Key 无管理权限时返回 forbidden。 */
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

/** 估算费用（§2.4）。estimated 恒为 true —— 本地记录不含账单 */
export interface CostEstimateDto {
  amount: number
  estimated: boolean
  /** 价目表未覆盖模型的 Token 数；不为零时界面需说明 */
  uncovered_tokens: number
  complete: boolean
}

/** 停靠边缘（§2.1.3） */
export type DockEdgeDto = "top" | "bottom" | "left" | "right"

/** 灵动岛分身（画布 22）：本体仍用 AppSettings 的 island_* 与 dock 字段 */
export interface IslandCloneDto {
  id: string
  platform: string
  kind: "auth" | "api"
  connection_id: string | null
  connection_name: string | null
  source_id: string | null
  dock: { edge: DockEdgeDto | null; offset: number; monitor: string | null }
  /** 自由态左上角物理像素；null 表示尚未记录 */
  position: [number, number] | null
}

/** 胶囊舞台窗口上报给后端的可见圆角矩形轮廓（窗口内逻辑像素，island-rendering-tech.md §3） */
export interface IslandHitRectDto {
  x: number
  y: number
  width: number
  height: number
  /** `[top-left, top-right, bottom-right, bottom-left]` 圆角半径 */
  radii: [number, number, number, number]
}

export interface BotOrbStateDto {
  active: boolean
  owner_island: string | null
  approaching?: boolean
}

export interface BotOrbStageInfoDto {
  work_area: { x: number; y: number; width: number; height: number }
  window_pos: { x: number; y: number }
  stage_size: number
  owner_center: { x: number; y: number } | null
  fullscreen_busy: boolean
}

/** 停靠事件带岛 id（本体为 null），各岛只处理自己的 */
export interface DockChangedEvent {
  island: string | null
  dock: { edge: DockEdgeDto | null; offset: number; monitor: string | null }
}

export interface DockHintEvent {
  island: string | null
  hint: { edge: DockEdgeDto; offset: number; centered: boolean } | null
}

/** 右键菜单的来源：托盘或某个灵动岛（clone 为分身 id，本体为 null；active 表示当前已由 open 激活） */
export interface MenuSourceEvent {
  island: boolean
  clone: string | null
  active?: boolean
}

/** 浮动灵动岛样式：经典卡片（模块 A2）/ 胶囊（模块 A3） */
export type IslandStyle = "classic" | "capsule"

/** 持久化设置（§2.6 / §7.3）。托盘与设置界面共享同一份值 */
/** 灵动岛联动与趣味开关（后端 `settings::IslandLinkage`，R2-I-04） */
export interface IslandLinkageDto {
  /** 严格模式：「正在写」只认确证，推测显示「不知道」 */
  strict_writing: boolean
  /** 阈值 / 事件短时动效；免打扰或减少动效时只改颜色 */
  signals: boolean
  /** 跟随主窗口：主窗口在看某个连接时本体岛临时显示它并转头看向主窗口 */
  follow_main: boolean
  /** 1A + 3A：本体岛动态跟随当前活跃 Agent 与本机切换的账号 */
  follow_active?: boolean
  /** 4B：受控轻量级后台等待确认提醒（Claude Hooks / Codex Notify，默认关闭） */
  agent_hooks?: boolean
  /** 旧版筛选值，仅为兼容既有设置保留。 */
  zcode_provider: string | null
  /** 按最近活跃自动选主：分身所在平台明显更活跃时自动与本体互换 */
  auto_focus: boolean
  /** 实时路由：胶囊里画出工具 → 分组 → 来源；关闭后只显示 Token 增量 */
  show_route_flow?: boolean
  /** 实时路由：上游拒绝、改道成功、全部失败时变形 1.5 秒 */
  route_feedback?: boolean
  /** 实时路由：多工具同时在写时叠放最多 3 个工具图标 */
  multi_tool_stack?: boolean
  /** 额度预警阈值（60–95%，默认 80） */
  quota_warn_percent?: number
  /** 额度预警时给出同分组有余量的接替来源 */
  quota_suggest_fallback?: boolean
  /** 联动：同分组的岛显示流量去向 */
  peer_flow?: boolean
  /** 联动：有自动化任务在等额度时显示分离气泡 */
  automation_bubble?: boolean
  /** 趣味：签到、额度重置、上下文吃撑、长任务、深夜咖啡等 bot 道具与小剧场 */
  props_theater?: boolean
  /** 趣味：今日 Token 越过 1M、10M 时各撒一次彩带 */
  milestone_confetti?: boolean
  /** 趣味：单击 bot 眨眼 / 连戳 3 次挤眼；告警表情期间不响应 */
  poke_reaction?: boolean
  /** 趣味：傍晚第一次空闲时弹出今日回顾卡与成就 */
  daily_recap?: boolean
  /** 独立 Bot 圆球：总开关（关闭时禁用拖出并自动召回） */
  bot_orb_enabled?: boolean
  /** 独立 Bot 圆球：拔出、回巢、摸头与番茄钟交互音效 */
  bot_orb_sound?: boolean
  /** 独立 Bot 圆球：摸头杀、摇晕、连戳翻滚等桌宠触摸彩蛋 */
  bot_orb_touch_play?: boolean
  /** 独立 Bot 圆球：贴边半隐与全屏游戏/视频自动避让 */
  bot_orb_auto_hide?: boolean
}

export const DEFAULT_ISLAND_LINKAGE: Required<IslandLinkageDto> = {
  strict_writing: false,
  signals: true,
  follow_main: false,
  follow_active: true,
  agent_hooks: false,
  zcode_provider: null,
  auto_focus: false,
  show_route_flow: true,
  route_feedback: true,
  multi_tool_stack: true,
  quota_warn_percent: 80,
  quota_suggest_fallback: true,
  peer_flow: true,
  automation_bubble: true,
  props_theater: true,
  milestone_confetti: true,
  poke_reaction: true,
  daily_recap: true,
  bot_orb_enabled: true,
  bot_orb_sound: true,
  bot_orb_touch_play: true,
  bot_orb_auto_hide: true,
}

export function resolveIslandLinkage(raw?: IslandLinkageDto | null): Required<IslandLinkageDto> {
  return { ...DEFAULT_ISLAND_LINKAGE, ...(raw ?? {}) }
}

export interface AppSettings {
  /** 后端每次保存成功加一；`get_settings` 与 `settings-changed` 都带。乱序到达时丢弃更小的 */
  revision?: number
  silent_startup: boolean
  /** Claude Code 长对话压缩（B5）："" = 272K 时压缩，"full" = 完整窗口，其余为自定义大小 */
  claude_long_context?: string
  auto_check_updates: boolean
  /** 自动检查更新的间隔（分钟，5–1440） */
  update_interval_minutes?: number
  /** 费用估算的显示币种：USD（基准）或 CNY（按当日汇率换算展示） */
  cost_currency?: "USD" | "CNY" | string
  island_platform: string
  island_kind: "auth" | "api"
  island_connection_id: string | null
  island_connection_name: string | null
  island_source_id: string | null
  always_on_top: boolean
  theme: "light" | "dark" | "system"
  /** 界面语言：zh-CN 简体中文、en 英文、system 跟随系统 */
  language?: "system" | "zh-CN" | "en" | string
  island_opacity: number
  island_scale: number
  island_shrink_scale: number
  /** 浮动灵动岛样式：classic 经典卡片 / capsule 胶囊；旧版设置缺省为 classic */
  island_style?: IslandStyle | string
  refresh_minutes: number
  balance_alert_threshold: number | null
  balance_alert_currency: string
  dock_enabled: boolean
  /** 胶囊样式贴顶 / 贴底停靠时保持完整胶囊常显；false 时与左右一致收起为小图标，悬停探出 */
  island_horizontal_dock_full?: boolean
  retention_days: number | null
  dock: { edge: DockEdgeDto | null; offset: number; monitor: string | null }
  /** 免打扰：只暂停提示与动效，不停止采集与统计 */
  dnd: boolean
  island_visible: boolean
  /** 分身列表；旧版设置缺少此字段时为空数组 */
  island_clones: IslandCloneDto[]
  /** 灵动岛联动（4.2b；无画板，待确认）。旧版设置没有这个字段时按默认值 */
  island_linkage?: IslandLinkageDto
  /** 本地代理：默认关闭，不开启时应用保持纯只读采集行为 */
  proxy_enabled: boolean
  proxy_port: number
  proxy_fallback_direct: boolean
  /** 接管时保存的真实上游（网关地址，非凭证） */
  proxy_claude_upstream: string | null
  proxy_codex_upstream: string | null
  /** 默认打开页面：last = 上次访问的页面，否则为主窗口页面 id */
  default_page: string
  /** 上次访问的主窗口页面；从未记录时为 null */
  last_page: string | null
  /** 主窗口界面缩放百分比（80/90/100/110/125/150），灵动岛不受影响 */
  main_zoom: number
  /** 列表密度：comfortable = 舒适，compact = 紧凑 */
  list_density: string
  /** 减少动效开关；系统开启「减少动画」时同样生效 */
  reduce_motion: boolean
  /** 应用联网方式：system 跟随系统、direct 直连、manual 手动代理 */
  network_mode: string
  /** 手动代理地址；切到其他方式时保留 */
  network_proxy_url: string | null
  /** 任务提醒：额度恢复后在原会话继续时通知 */
  notify_task_resumed: boolean
  /** 任务提醒：完成与失败（含需要处理、等待超时）时通知 */
  notify_task_finished: boolean
  /** 额度主动提醒（P2-2，待确认）：将尽 / 登录失效 / 连续查询失败 */
  notify_quota_alerts?: boolean
  /** 隐私脱敏总激活状态（与 secrets / personal / words 同步；旧版设置缺省为关） */
  privacy_masking?: boolean
  /** 脱敏密钥（API Key / 私钥 / 令牌 / 密码 / 凭证 / 自定义规则） */
  privacy_secrets?: boolean
  /** 保留密钥格式（保形假密钥，仅对密钥类生效） */
  privacy_shape?: boolean
  /** 脱敏个人信息（邮箱 / 手机号 / 身份证 / 银行卡 + 10 项细分） */
  privacy_personal?: boolean
  /** 10 项个人数据子项开关覆盖 */
  privacy_kinds?: Record<string, boolean>
  /** 自定义脱敏词（TERM；支持日期自动变体） */
  privacy_words?: string[]
  /** 自定义脱敏词不区分大小写 */
  privacy_words_any_case?: boolean
  /** 自定义脱敏词仅整词匹配 */
  privacy_words_whole?: boolean
  /** 自定义前缀/正则脱敏规则（最多 32 条） */
  privacy_rules?: Array<{ kind: string; prefix: string; regex: string }>
  /** 隐私脱敏各种类的处理方式，只含非默认项（warn 只记录 / block 拦下）；缺省为全部遮住 */
  privacy_actions?: Record<string, string>
  /** 从不脱敏的值（整段匹配、不分大小写） */
  privacy_allow?: string[]
  /** ZCode 通道顺序：true = 先试免费 Start Plan，再落 Coding Plan；旧版设置缺省为关 */
  zcode_free_first?: boolean
  /** 网关路由计价模型基准：upstream（优先实际路由/上游返回模型）或 request（优先客户端请求模型） */
  pricing_model_source?: "upstream" | "request" | string
  /** 是否自动在后台同步 models.dev 目录与价格 */
  models_dev_auto_sync?: boolean
  /** 汇率来源：auto（每日同步）或 fixed（自定义固定汇率） */
  fx_mode?: "auto" | "fixed" | string
  fx_fixed_usd_cny?: number | null
  /** 全局实付 API 预算设置 */
  global_budget_enabled?: boolean
  global_budget_daily_usd?: number | null
  global_budget_monthly_usd?: number | null
  global_budget_warn_percent?: number
  /** 局域网共享允许连入的来源地址（IP / CIDR）；空 = 不限 */
  gateway_allow_ips?: string[]
  /** 联网搜索后端；Key 一律是掩码（后端序列化默认掩码） */
  search_apis?: import("./searchSettings").SearchApiDto[]
  /** 保持系统唤醒（批次 G）：运行期间不进入睡眠；只在 Windows 生效 */
  keep_awake?: boolean
  /** 每日 warm-up（批次 G）：每天定时发一条最小请求保活；默认关，会消耗额度 */
  warmup_enabled?: boolean
  /** warm-up 触发的本地小时（0–23），默认 9 */
  warmup_hour?: number
  /** 上次完成 warm-up 的本地日期 YYYY-MM-DD；没有记录为 null */
  warmup_last_date?: string | null
  /** OTLP 用量导出端点；为空表示不导出 */
  otlp_endpoint?: string | null
  /** 自动签到全局开关（启动补签 + 每日 00:05 / 10:05 双档巡检） */
  auto_checkin_enabled?: boolean
}

export interface ProxyStatusDto {
  running: boolean
  port: number
  fallback_reason: string | null
  last_error: string | null
  claude_upstream: string | null
  codex_upstream: string | null
  claude_taken_over: boolean
  codex_taken_over: boolean
}

export interface CleanupPreviewDto {
  cutoff_ms: number
  requests: number
  usage_events: number
  sessions: number
}

export interface ImportSummaryDto {
  /** 新导入的请求条数；重复项不再合并更新 */
  requests_changed: number
  sessions_changed: number
  /** 跳过的条数：重复项 + 无效项 */
  skipped: number
}

/** 导入前预览（画板 100 · 05）；token 10 分钟内有效，确认导入时传回 */
export interface ImportPreviewDto {
  token: string
  file_name: string
  valid: number
  duplicate: number
  invalid: number
  /** 无效项原因，最多 20 条 */
  invalid_reasons: string[]
}

export interface UpdateCheckDto {
  available: boolean
  current_version: string
  available_version: string
  /** Release notes 摘要；发布未提供时为 null */
  notes: string | null
  pub_date: string | null
}

/** download_app_update 期间由后端 emit 的下载进度（事件名 update-download-progress） */
export interface UpdateProgressDto {
  downloaded: number
  total: number | null
}

/**
 * 事件订阅：名字只能是 `lib/events.ts` 里登记的，载荷类型按名字推断。返回取消订阅函数。
 * 用法：`listenEvent(EVENTS.CONNECTIONS_CHANGED, reload)`。
 */
export async function listenEvent<K extends EventName>(
  name: K,
  handler: (payload: EventPayloads[K]) => void,
): Promise<() => void> {
  if (!isTauri) return () => {}
  const { listen } = await import("@tauri-apps/api/event")
  return listen<EventPayloads[K]>(name, (e) => handler(e.payload))
}

/**
 * 订阅后端推送的实时用量。Rust 侧监听 jsonl 写入，写入即推送，
 * 因此这里不做任何定时轮询。返回取消订阅函数。
 */
export async function listenLiveUsage(
  handler: (u: LiveUsageDto) => void,
): Promise<() => void> {
  return listenEvent("live-usage", handler)
}

export const api = {
  sourceMetrics: (platform: string, period: string, custom: CustomRange | null, model: string | null, queryEndMs: number) => invoke<SourceMetrics>("source_metrics", { platform, period, custom, model, queryEndMs }),
  mainPanelReady: () => invoke<void>("main_panel_ready"),
  takeMainIntent: () => invoke<MainIntentDto | null>("take_main_intent"),
  takeAppNotices: () => invoke<unknown[]>("take_app_notices"),
  menuAction: (id: string) => invoke<void>("menu_action", { id }),
  menuFit: (rootHeight: number) => invoke<{ root_x: number; root_y: number; root_width: number; sub_width: number; side: "left" | "right"; max_root_height?: number }>("menu_fit", { rootHeight }),
  menuShow: () => invoke<void>("menu_show"),
  menuClose: () => invoke<void>("menu_close"),
  menuRefreshing: () => invoke<boolean>("menu_refreshing"),
  menuSource: () => invoke<MenuSourceEvent>("menu_source"),
  islandMenu: (refreshing: boolean) => invoke<void>("island_menu", { refreshing }),
  islandDrag: () => invoke<void>("island_drag"),
  /** 胶囊舞台窗口上报可见轮廓与强制交互态（如下拉展开时），供后端精确控制鼠标穿透 */
  setIslandHitRegion: (rects: IslandHitRectDto[], interactive = false) =>
    invoke<void>("set_island_hit_region", { rects, interactive }),
  /** 胶囊形态通知后端展开 / 收起（替代原窗口高度 > 150px 判断首次安装引导） */
  islandSetExpanded: (expanded: boolean) => invoke<void>("island_set_expanded", { expanded }),
  /** 拔出 / 放出独立 Bot 圆球（传桌面逻辑坐标以无感对齐鼠标） */
  botOrbDetach: (centerX?: number | null, centerY?: number | null) =>
    invoke<BotOrbStateDto>("bot_orb_detach", { centerX: centerX ?? null, centerY: centerY ?? null }),
  /** 召回独立 Bot 圆球并进入 120s 热缓存 */
  botOrbRecall: () => invoke<BotOrbStateDto>("bot_orb_recall"),
  /** 查询当前独立 Bot 圆球是否处于离巢态 */
  botOrbState: () => invoke<BotOrbStateDto>("bot_orb_state"),
  /** 通知主胶囊独立圆球是否进入靠近预扩展区（仅状态翻转时调用） */
  botOrbSetApproaching: (approaching: boolean) =>
    invoke<BotOrbStateDto>("bot_orb_set_approaching", { approaching }),
  /** 非阻塞移动独立 Bot 圆球舞台逻辑坐标（用于 60fps 抛投弹跳与任务栏栖息） */
  botOrbMove: (x: number, y: number) => invoke<void>("bot_orb_move", { x, y }),
  /** 读取独立 Bot 圆球所在显示器工作区、当前位置、主岛磁吸点与全屏防打扰状态 */
  botOrbStageInfo: () => invoke<BotOrbStageInfoDto>("bot_orb_stage_info"),
  mainDrag: () => invoke<void>("main_drag"),
  islandTopmost: (on: boolean) => invoke<AppSettings>("island_topmost", { on }),
  setDockEnabled: (on: boolean) => invoke<AppSettings>("set_dock_enabled", { on }),
  setIslandHorizontalDockFull: (on: boolean) => invoke<AppSettings>("set_island_horizontal_dock_full", { on }),
  /** 显示 / 隐藏本体与全部分身，与托盘同一个值 */
  setIslandVisibility: (visible: boolean) => invoke<AppSettings>("set_island_visibility", { visible }),
  /** 显示位置：edge 为 null 表示自由移动；island 为 null 表示本体 */
  islandPosition: (edge: DockEdgeDto | null, island: string | null) => invoke<void>("island_position", { edge, island }),
  /** 灵动岛页操作：开启分身时 island 为来源窗口，销毁 / 设为主时为目标窗口 */
  islandAction: (id: "refresh" | "reset_layout" | "clone_create" | "clone_destroy" | "clone_promote", island: string | null = null) =>
    invoke<void>("island_action", { id, island }),
  setTheme: (theme: "light" | "dark" | "system") => invoke<AppSettings>("set_theme", { theme }),
  setLanguage: (language: "system" | "zh-CN" | "en") => invoke<AppSettings>("set_language", { language }),
  setBalanceAlert: (threshold: number | null, currency: string) => invoke<AppSettings>("set_balance_alert", { threshold, currency }),
  setDisplayPreferences: (opacity: number, scale: number, shrinkScale: number, refreshMinutes: number) => invoke<AppSettings>("set_display_preferences", { opacity, scale, shrinkScale, refreshMinutes }),
  setIslandStyle: (style: IslandStyle) => invoke<AppSettings>("set_island_style", { style }),
  setIslandLinkage: (linkage: IslandLinkageDto) => invoke<AppSettings>("set_island_linkage", { linkage }),
  islandActiveAccounts: () => invoke<LocalActiveAccountDto[]>("island_active_accounts"),
  islandAgentHooksState: () => invoke<AgentHookAlertDto[]>("island_agent_hooks_state"),
  islandLiveOverview: () => invoke<PlatformLiveBriefDto[]>("island_live_overview"),
  islandEnrollLocalAccount: (platform: string, sourceAgent: string | null = null) =>
    invoke<EnrolledLocalAccountDto>("island_enroll_local_account", { platform, sourceAgent }),
  /** 主窗口报告当前在看哪个连接（4.2b「跟随主窗口」；离开时传 null） */
  setMainContext: (page: string, connectionId: string | null) => invoke<void>("set_main_context", { page, connectionId }),
  mainContext: () => invoke<{ page: string; connection_id: string | null } | null>("main_context"),
  /** 从灵动岛打开主窗口的指定页面（模型入口 / 灵动岛 / 供应商） */
  openMainSection: (section: "gateway" | "island" | "connections" | "checkin" | "sessions" | "automation") =>
    invoke<void>("open_main_section", { section }),
  openMainAutomationNew: (platform: string | null = null, sessionId: string | null = null) =>
    invoke<void>("open_main_automation_new", { platform, sessionId }),
  /** 灵动岛点会话：主窗口打开会话线程并定位 */
  openMainSession: (platform: string, sessionId: string) => invoke<void>("open_main_session", { platform, sessionId }),
  /** 灵动岛「查看用量」：主窗口打开用量统计，按今天与平台 / 连接预筛 */
  openMainUsage: (platform: string | null, connectionId: string | null) => invoke<void>("open_main_usage", { platform, connectionId }),
  setRetentionDays: (days: number | null) => invoke<AppSettings>("set_retention_days", { days }),
  cleanupPreview: (days: number) => invoke<CleanupPreviewDto>("cleanup_preview", { days }),
  cleanupHistory: (days: number) => invoke<CleanupPreviewDto>("cleanup_history", { days }),
  readLocalConnections: (platform: string, kind: "auth" | "api", name?: string | null, edition?: string, serve?: boolean) => invoke<{ added: number; existing: number; warnings?: string[] }>("read_local_connections", { platform, kind, name: name ?? null, edition: edition ?? null, serve: serve ?? null }),
  /** 选择备份文件并预览；用户取消选择时为 null */
  previewImportFile: () => invoke<ImportPreviewDto | null>("preview_import_file"),
  confirmImport: (token: string) => invoke<ImportSummaryDto>("confirm_import", { token }),
  /** 取消 / 关闭预览：释放后端暂存的备份 */
  discardImport: (token: string) => invoke<void>("discard_import", { token }),
  /** 日期为 [startMs, endMs) 毫秒区间，都传 null 表示全部日期 */
  exportDataFile: (platform: string | null, startMs: number | null, endMs: number | null) =>
    invoke<string | null>("export_data_file", { platform, startMs, endMs }),
  scanLocalSessions: () => invoke<ScanResult>("scan_local_sessions"),
  collectionStatus: () => invoke<CollectionStatusDto>("collection_status"),
  dataInfo: () => invoke<DataInfo>("data_info"),
  openDataDirectory: () => invoke<void>("open_data_directory"),
  autostartStatus: () => invoke<boolean>("autostart_status"),
  setAutostart: (on: boolean) => invoke<boolean>("set_autostart", { on }),
  /** 只查询是否有新版本，不下载（§更新：启动 1 秒后与设置页手动检查共用） */
  setAutoCheckUpdates: (on: boolean) => invoke<AppSettings>("set_auto_check_updates", { on }),
  setUpdateInterval: (minutes: number) => invoke<AppSettings>("set_update_interval", { minutes }),
  setCostCurrency: (currency: "USD" | "CNY") => invoke<AppSettings>("set_cost_currency", { currency }),
  /** 费用汇率：USD 为基准币种（rate=1）；CNY 支持当日在线汇率或自定义固定汇率 */
  fxRate: (currency: "USD" | "CNY") =>
    invoke<{
      currency: string
      rate: number
      as_of: string
      fallback: boolean
      fixed?: boolean
      live_rate?: number | null
      live_as_of?: string | null
    }>("fx_rate", { currency }),
  checkAppUpdate: () => invoke<UpdateCheckDto>("check_app_update_available"),
  /** 下载并验证签名，返回本次下载的版本 */
  downloadAppUpdate: () => invoke<UpdateCheckDto>("download_app_update"),
  cancelAppUpdateDownload: () => invoke<void>("cancel_app_update_download"),
  /** 安装已下载的安装包；Windows 上安装器接管并自动重启 */
  installDownloadedUpdate: () => invoke<void>("install_downloaded_update_and_restart"),
  setSilentStartup: (on: boolean) => invoke<AppSettings>("set_silent_startup", { on }),
  connectionQuota: (id: string, force: Freshness = false) =>
    invoke<QuotaStateDto | ObservedQuotaDto>("connection_quota", { id, ...freshnessArgs(force) }).then(normalizeQuota),
  connectionApiUsage: (id: string, force: Freshness = false) => invoke<ApiUsageStateDto>("connection_api_usage", { id, ...freshnessArgs(force) }),
  connectionBalance: (id: string, force: Freshness = false) => invoke<BalanceStateDto>("connection_balance", { id, ...freshnessArgs(force) }),
  costEstimate: (
    platform: string,
    period: string,
    custom: CustomRange | null,
    model: string | null,
    queryEndMs: number,
    connection: string | null = null,
  ) => invoke<CostEstimateDto>("cost_estimate", { platform, period, custom, model, queryEndMs, connection }),
  dockUndock: () => invoke<void>("dock_undock"),
  getSettings: () => invoke<AppSettings>("get_settings"),
  setIslandPlatform: (platform: string) =>
    invoke<AppSettings>("set_island_platform", { platform }),
  /** island 为目标灵动岛的分身 id；null 为本体 */
  /** 锁定 ZCode 连接的订阅通道（账号卡「订阅通道」切换）：auto = 自动双通道失败转移 */
  setZcodeChannel: (id: string, channel: "auto" | "start-plan" | "coding-plan") =>
    invoke<void>("zcode_set_channel", { connectionId: id, channel }),
  setIslandConnection: (id: string | null, island: string | null = null) =>
    invoke<AppSettings>("set_island_connection", { id, island }),
  setIslandSource: (id: string | null) =>
    invoke<AppSettings>("set_island_source", { id }),
  setDnd: (on: boolean) => invoke<AppSettings>("set_dnd", { on }),
  proxyStatus: () => invoke<ProxyStatusDto>("proxy_status"),
  /** 开关切换即执行 CLI 配置接管（或还原直连）并启动（或停止）监听；失败原因直接抛出 */
  setProxy: (port: number, enabled: boolean, fallbackDirect: boolean) =>
    invoke<AppSettings>("set_proxy", { port, enabled, fallbackDirect }),
  listConnections: () => invoke<ConnectionDto[]>("list_connections"),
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
    /** 自定义供应商必填：openai / anthropic */
    protocol?: "openai" | "anthropic" | null
    /** 多版本平台的版本标识（如 cn / global / bigmodel / zai） */
    edition?: string | null
    /** 保存后直接加入模型池并入同厂商自动轮替 */
    serve?: boolean
    /** 新建时已拉取的模型清单，直接随保存落库 */
    models?: string[] | null
  }) => invoke<string>("add_connection", { input }),
  /** 「获取模型」：用用户填写的地址与 Key 拉取网关模型列表（画布 18）。Tauri 参数走 camelCase；protocol 只对自定义供应商有意义 */
  fetchRemoteModels: (platform: string, base_url: string, secret: string, protocol: "openai" | "anthropic" | null = null) =>
    invoke<string[]>("fetch_remote_models", { platform, baseUrl: base_url, secret, protocol }),
  /** 「验证模型」：自定义供应商手填模型 ID 时发送一次最小请求，可能产生少量 API 用量，须用户确认后调用 */
  verifyCustomModel: (base_url: string, secret: string, protocol: "openai" | "anthropic", model: string) =>
    invoke<void>("verify_custom_model", { baseUrl: base_url, secret, protocol, model }),
  setConnectionPaused: (id: string, paused: boolean) => invoke<void>("set_connection_paused", { id, paused }),
  /** 启用连接：把凭证与地址写入对应 CLI 的配置文件（cc-switch 式切换），返回说明文案 */
  enableConnection: (id: string) => invoke<string>("enable_connection", { id }),
  /** 统一编辑连接：完整快照式更新；secret 空串表示不换 Key，地址或 Key 变化时后端先验证 */
  updateConnection: (input: {
    id: string
    name: string
    base_url?: string | null
    secret?: string | null
    model?: string | null
    effort?: string | null
    context_1m?: boolean | null
  }) => invoke<void>("update_connection", {
    id: input.id,
    name: input.name,
    baseUrl: input.base_url ?? null,
    secret: input.secret ?? null,
    model: input.model ?? null,
    effort: input.effort ?? null,
    context1m: input.context_1m ?? null,
  }),
  removeConnection: (id: string) => invoke<void>("remove_connection", { id }),
  /** 本机导入（P4.3 + Magpie）：扫描 Magpie / CC Switch / Claude Code / Codex 的现有上游为草稿 */
  providersImportScan: () => invoke<ImportScanDto>("providers_import_scan"),
  /** 选择 Magpie 便携目录或 .magpie-backup / providers.json 文件 */
  providersImportPickMagpie: (mode: "folder" | "backup") =>
    invoke<string | null>("providers_import_pick_magpie", { mode }),
  /** 扫描用户手动选择的 Magpie 目录或解密 .magpie-backup 文件 */
  providersImportScanMagpie: (path: string, passphrase?: string | null) =>
    invoke<MagpieCustomScanDto>("providers_import_scan_magpie", { path, passphrase: passphrase ?? null }),
  /** 按引用落库为自定义或订阅连接；键与令牌均由后端重读或暂存接管，返回成功列表与失败明细 */
  providersImportApply: (references: string[], serve = true) => invoke<ImportApplyResultDto>("providers_import_apply", { references, serve }),
  fetchCredentials: (id: string) => invoke<FetchResult>("fetch_credentials", { id }),
  replaceApiKey: (id: string, secret: string) => invoke<void>("replace_api_key", { id, secret }),
  renameConnection: (id: string, name: string) => invoke<void>("rename_connection", { id, name }),
  discoverConnections: () => invoke<Candidate[]>("discover_connections"),
  /** 只读检测本机官方客户端登录，不入库；保存走 readLocalConnections */
  detectLocalLogin: (platform: string, edition?: string) => invoke<LoginDetectionDto>("detect_local_login", { platform, edition:edition ?? null }),
  startBrowserAuthorization: (platform: string, edition: string) => invoke<string>("start_browser_authorization", { platform, edition }),
  browserAuthorizationStatus: (id: string) => invoke<{state: "waiting" | "ready" | "failed" | "saved"; detection: LoginDetectionDto | null; message: string | null; login_url: string | null}>("browser_authorization_status", { id }),
  cancelBrowserAuthorization: (id: string) => invoke<void>("cancel_browser_authorization", { id }),
  saveBrowserConnection: (id: string, name: string, serve = true) => invoke<string>("save_browser_connection", { id, name, serve }),
  /** 本机 CLI 当前在用的连接 id（每个平台至多一条） */
  currentConnections: () => invoke<string[]>("current_connections"),
  connectionKind: (platform: string) =>
    invoke<ConnectionInfo>("connection_kind", { platform }),
  liveUsage: (platform: string, since: number | null) =>
    invoke<LiveUsageDto>("live_usage", { platform, since }),
  /** 用量统计（模块 C）：概览与用量分析 */
  statsOverview: (filter: StatsFilterDto) => invoke<StatsOverviewDto>("stats_overview", { filter }),
  /** 今日按已存连接分解（灵动岛展开卡片）；没有归属的记录单独计数 */
  islandSourceBreakdown: (platform: string | null) => invoke<SourceBreakdownDto>("island_source_breakdown", { platform }),
  /** 全年活跃日历：只按供应商与账号筛选 */
  statsActivity: (platform: string | null, connections: string[], nowMs: number) =>
    invoke<StatsActivityDto>("stats_activity", { platform, connections, nowMs }),
  statsCalls: (filter: StatsFilterDto, page: number) => invoke<StatsCallPageDto>("stats_calls", { filter, page }),
  pricingCatalog: () => invoke<PricingCatalogViewDto>("pricing_catalog"),
  pricingModelsDevCatalog: () => invoke<ModelsDevPriceDto[]>("pricing_models_dev_catalog"),
  pricingUpsertOverride: (item: PricingOverrideDto) => invoke<PricingOverrideDto>("pricing_upsert_override", { item }),
  pricingDeleteOverride: (scope: string, modelId: string) => invoke<void>("pricing_delete_override", { scope, modelId }),
  pricingDisableOverride: (scope: string, modelId: string) => invoke<void>("pricing_disable_override", { scope, modelId }),
  pricingUpsertAlias: (scope: string, aliasModel: string, targetModel: string) =>
    invoke<PricingAliasDto>("pricing_upsert_alias", { scope, aliasModel, targetModel }),
  pricingDeleteAlias: (scope: string, aliasModel: string) => invoke<void>("pricing_delete_alias", { scope, aliasModel }),
  pricingSetRules: (
    pricingModelSource: "upstream" | "request" | null,
    modelsDevAutoSync: boolean | null,
    fxMode?: "auto" | "fixed" | null,
    fxFixedUsdCny?: number | null | undefined,
  ) =>
    invoke<AppSettings>("pricing_set_rules", {
      pricingModelSource,
      modelsDevAutoSync,
      ...(fxMode !== undefined ? { fxMode } : {}),
      ...(fxFixedUsdCny !== undefined ? { fxFixedUsdCny } : {}),
    }),
  pricingRefreshModelsDev: () => invoke<[number, number]>("pricing_refresh_models_dev"),
  pricingBudgetStatus: () => invoke<BudgetStatusDto>("pricing_budget_status"),
  pricingSaveBudgets: (input: SaveBudgetsInputDto) => invoke<BudgetStatusDto>("pricing_save_budgets", { input }),
  connectionUpdateBilling: (id: string, billingMode: "auto" | "api" | "subscription" | "free", priceMultiplier: number) =>
    invoke<void>("connection_update_billing", { id, billingMode, priceMultiplier }),
  connectionUnredactedSet: (id: string, unredacted: boolean) =>
    invoke<void>("connection_unredacted_set", { id, unredacted }),
  setConnectionQuotaExtras: (id: string, input: QuotaExtrasInput) =>
    invoke<QuotaExtrasResultDto>("connection_set_quota_extras", { id, input }),
  stepfunPlanBookmarklet: () => invoke<string>("stepfun_plan_bookmarklet"),
  connectionSyncUpstreamPricing: (id: string, group?: string | null, discountMultiplier?: number | null) =>
    invoke<UpstreamPricingSyncResultDto>("connection_sync_upstream_pricing", {
      id,
      group: group ?? null,
      discountMultiplier: discountMultiplier ?? null,
    }),
  /** 按当前筛选导出 CSV；取消保存返回 null */
  exportCallsCsv: (filter: StatsFilterDto) => invoke<{ path: string; count: number } | null>("export_calls_csv", { filter }),
  /** 会话线程（模块 D） */
  sessionsList: (filter: SessionFilterDto) => invoke<SessionListDto>("sessions_list", { filter }),
  sessionMessages: (platform: string, sessionId: string, before: number | null) =>
    invoke<MessagePageDto>("session_messages", { platform, sessionId, before }),
  sessionContinueCheck: (platform: string, sessionId: string) =>
    invoke<ContinueCheckDto>("session_continue_check", { platform, sessionId }),
  sessionContinue: (platform: string, sessionId: string) => invoke<void>("session_continue", { platform, sessionId }),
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

export interface SessionFilterDto {
  platform: string | null
  /** 连接 id 或 "__unattributed__" */
  connection: string | null
  /** 项目目录原值；"" 表示未识别项目 */
  project: string | null
  since: number | null
  search: string | null
}

export type SessionStatus = "running" | "done" | "failed" | "recent" | "usage_only"

export interface SessionItemDto {
  platform: string
  session_id: string
  title: string | null
  cwd: string | null
  first_ts: number
  last_ts: number
  requests: number
  fresh_input: number | null
  cache_read: number | null
  cache_write: number | null
  output: number | null
  connection_id: string | null
  status: SessionStatus
  has_source: boolean
}

export interface SessionListDto {
  sessions: SessionItemDto[]
  files: number
}

export interface ToolCallDto {
  name: string
  summary: string
  output: string | null
}

export interface MessageDto {
  role: "user" | "assistant"
  ts: number | null
  text: string
  tools: ToolCallDto[]
  /** 库型来源（ZCode）记录的推理片段；源文件来源没有 */
  reasoning?: string | null
  /** 库型来源记录的模型与来源标识（modelId / providerId）；源文件来源没有 */
  model?: string | null
  provider?: string | null
}

export interface MessagePageDto {
  available: boolean
  total: number
  offset: number
  messages: MessageDto[]
  models: string[]
  cost: number
  priced_requests: number
  requests: number
  /** 正文不完整时的说明（单会话记录过多被截断 / 有坏记录被跳过）；完整时为 null */
  note?: string | null
}

export interface ContinueCheckDto {
  supported: boolean
  tool_found: boolean
  cwd: string | null
  cwd_accessible: boolean
}

/** 用量统计筛选。区间为 [start, end) 的 UTC 毫秒；connections 为空表示全部账号 */
export interface StatsFilterDto {
  start: number
  end: number
  platform: string | null
  connections: string[]
  model?: string | null
  /** 三档互斥：success 不含失败与取消，error 只认失败，cancelled 只认取消 */
  status?: "success" | "error" | "cancelled" | "unknown" | null
  search?: string | null
  /** 计费口径：all / api / subscription */
  billing_scope?: "all" | "api" | "subscription" | null
}

/** Token 分项；null 表示区间内有请求缺该字段，界面显示「—」 */
export interface TokenSplitDto {
  fresh_input: number | null
  output: number | null
  cache_read: number | null
  cache_write: number | null
  total: number | null
  /** 分项为 null 时的已知部分小计；界面据此显示「已知 X（N 条未提供）」 */
  fresh_input_known?: number | null
  fresh_input_unknown?: number
  output_known?: number | null
  output_unknown?: number
  cache_read_known?: number | null
  cache_read_unknown?: number
  cache_write_known?: number | null
  cache_write_unknown?: number
}

export interface CostSummaryDto {
  amount: number
  api_amount?: number
  subscription_amount?: number
  free_requests?: number
  priced_requests: number
  credits?: number
  credited_requests?: number
  official_cost_usd?: number | null
  official_synced_ms?: number | null
  subscription_ref_amount?: number | null
  subscription_ref_credits?: number | null
  /** 未计价的模型（platform:model 形式），说明这些模型没有收录价目 */
  unpriced_no_price?: string[]
  /** 未计价且没有可用 token 用量的请求数 */
  unpriced_no_usage?: number
  /** 已有用量但分项不足以计价的请求数 */
  unpriced_partial?: number
  requests: number
}

export interface StatsTrendBucketDto extends TokenSplitDto {
  start: number
  end: number
  label: string
  requests: number
  unknown_requests?: number
  cache_hit_rate?: number | null
  cost: number
}

export interface StatsModelRowDto {
  platform: string
  model: string | null
  requests: number
  /** 组内全部请求都有 Token 时的合计；任何一条未知就是 null（未知不当零） */
  tokens: number | null
  /** 已知部分的合计：即使 tokens 为 null 也有值。取消/失败的请求常没有 Token，
   *  一条未知就让整行变成破折号会把真实用量藏起来。
   *  全部未知时为 0，须配合 known_requests 判断，不能直接当 0 显示。 */
  known_tokens?: number
  /** 有 Token 的请求数（known_tokens 覆盖了多少条） */
  known_requests?: number
  cache_hit_rate: number | null
  avg_duration_ms: number | null
  /** 已知可计价部分的估算小计 */
  cost: number | null
  /** 该模型已计价请求条数 */
  priced_requests?: number
  /** 价目出处与核对日期；未收录价目时为 null */
  price_source?: string | null
  price_checked?: string | null
  /** 统一命中的非 1.0 连接倍率（如中转 0.2×） */
  multiplier_hint?: number | null
}

export interface StatsConnectionCostRowDto {
  connection_id: string | null
  name: string
  platform: string
  billing_mode: "api" | "subscription" | "free" | string
  price_multiplier: number
  requests: number
  priced_requests: number
  known_tokens: number
  cost: number
  credits: number
  official_cost_usd?: number | null
  official_synced_ms?: number | null
  budget_daily_usd?: number | null
  budget_monthly_usd?: number | null
}

export interface StatsProviderRowDto {
  platform: string
  requests: number
  /** 组内**全部**记录都有 Token 时才有的合计；任意一条未知就是 null（未知不当零） */
  tokens: number | null
  /** 已知部分的合计：`tokens` 为 null 时这里仍有值，供界面显示已知小计。
      全部未知时为 0，必须配合 `known_requests` 判断——0 条有 Token 才是真未知，不能直接显示成 0 */
  known_tokens: number
  /** 有 Token 的请求数，即 `known_tokens` 覆盖了多少条；等于 `requests` 表示全覆盖 */
  known_requests: number
  cost: CostSummaryDto
}

export interface StatsSessionRowDto {
  platform: string
  session_id: string
  title: string | null
  tokens: number
  /** 没有提供 Token 的记录数；大于 0 时 tokens 只是已知部分（老后端缺失） */
  unknown_requests?: number
  /** 项目目录；来源文件缺失或没写 cwd 时为 null，界面只显示供应商 */
  cwd: string | null
}

export interface StatsOverviewDto {
  tokens: TokenSplitDto
  token_coverage: { known_total: number | null; known_requests: number; cache_hit_rate: number | null; cache_requests: number }
  /** 来源元数据（后端 `data_contract::Provenance`）；老后端缺失 */
  provenance?: ProvenanceDto
  requests: number
  /** 上游错误数；**不含取消** */
  failed: number
  /** 原生来源明确标记的取消数；与 failed 互斥，也不算进成功率。可选：旧后端不返回 */
  cancelled?: number
  unknown?: number
  cache_hit_rate: number | null
  cost: CostSummaryDto
  previous_total: number | null
  trend: { bucket: "1h" | "2h" | "day" | "week"; points: StatsTrendBucketDto[] }
  models: StatsModelRowDto[]
  providers: StatsProviderRowDto[]
  connections?: StatsConnectionCostRowDto[]
  attributed: number
  sessions: StatsSessionRowDto[]
}

export interface StatsActivityDto {
  first_date: string
  last_date: string
  days: { date: string; tokens: number; requests: number; cost?: number; unpriced_requests?: number }[]
  today_active_minutes: number
  week_active_days: number
  month_active_days: number
}

/** 某次请求命中的单价快照（每百万 token，USD），仅用于界面展示费用拆解 */
export interface PriceSnapshotDto {
  input: number
  cached_input: number
  output: number
  cache_write: number | null
  cache_write_1h?: number | null
  source: string
  source_kind?: string
  pricing_model?: string
  alias_from?: string | null
  multiplier?: number
  billing_mode?: string
  /** 是否命中长上下文加价 */
  long_context: boolean
  /** 是否命中谷时折价 */
  off_peak: boolean
  /** 思考 Token 是否另按输出价计入了金额（只有 output 不含思考的 Gemini 原生口径）；旧后端不返回 */
  reasoning_billed?: boolean
  /** 工具调用提示 Token 是否按输入价计入了金额（Gemini 价目）；旧后端不返回 */
  tool_billed?: boolean
}

export interface StatsCallRowDto {
  /** 无价目时为 null */
  price: PriceSnapshotDto | null
  id: number
  call_id: string
  source?: string
  ts: number
  platform: string
  model: string | null
  upstream_model?: string | null
  served_model?: string | null
  session_id: string | null
  fresh_input: number | null
  cache_read: number | null
  cache_write: number | null
  cache_write_1h?: number
  reasoning?: number | null
  tool?: number | null
  output: number | null
  total: number | null
  cost: number | null
  billing_mode?: string
  unpriced_reason?: "no_price" | "no_usage" | "partial_usage" | "no_model" | string | null
  effort: string | null
  duration_ms: number | null
  first_token_ms: number | null
  status_code: number | null
  /** 上游错误或原生 failed；**不含取消** */
  failed: boolean
  /** 原生来源明确标记的取消；与 failed 互斥。可选：旧后端不返回 */
  cancelled?: boolean
  unknown?: boolean
  /** 这条调用归到的已存连接（可选字段：旧后端不返回） */
  attribution?: AttributionDto
}

export interface PricingOverrideDto {
  scope: string
  model_id: string
  display_name: string
  input: number
  output: number
  cache_read: number
  cache_write: number | null
  cache_write_1h: number | null
  long_ctx_threshold: number | null
  long_ctx_input: number | null
  long_ctx_output: number | null
  long_ctx_cache_read: number | null
  long_ctx_cache_write: number | null
  disabled?: boolean
  updated_ms?: number
}

export interface PricingAliasDto {
  scope: string
  alias_model: string
  target_model: string
  updated_ms?: number
}

export interface PricingEntryDto {
  model_id: string
  display_name: string
  vendor: string
  source_kind: "user_custom" | "builtin" | "models_dev" | "unpriced" | string
  source: string
  input: number | null
  output: number | null
  cache_read: number | null
  cache_write: number | null
  cache_write_1h: number | null
  long_ctx_threshold: number | null
  long_ctx_input: number | null
  long_ctx_output: number | null
  long_ctx_cache_read: number | null
  long_ctx_cache_write: number | null
  has_override: boolean
  disabled: boolean
  recent_requests: number
}

export interface ModelsDevPriceDto {
  model_id: string
  display_name: string
  vendor: string
  input: number
  output: number
  cache_read: number
  cache_write: number | null
  cache_write_1h: number | null
  long_ctx_threshold: number | null
  long_ctx_input: number | null
  long_ctx_output: number | null
  long_ctx_cache_read: number | null
  long_ctx_cache_write: number | null
}

export interface PricingCatalogViewDto {
  entries: PricingEntryDto[]
  connection_overrides: PricingOverrideDto[]
  aliases: PricingAliasDto[]
  models_dev_fetched_ms: number
  models_dev_count: number
  models_dev_auto_sync: boolean
  pricing_model_source: "upstream" | "request" | string
  fx_mode?: "auto" | "fixed" | string
  fx_fixed_usd_cny?: number | null
}

export interface ConnectionBudgetRowDto {
  connection_id: string
  name: string
  platform: string
  kind: "auth" | "api" | string
  billing_mode: "api" | "subscription" | "free" | string
  price_multiplier: number
  serve_enabled: boolean
  daily_limit: number | null
  monthly_limit: number | null
  action: "alert" | "block" | string
  today_spend: number
  month_spend: number
  warned: boolean
  exceeded: boolean
}

export interface BudgetStatusDto {
  global_enabled: boolean
  global_daily_limit: number | null
  global_monthly_limit: number | null
  warn_percent: number
  global_today_spend: number
  global_month_spend: number
  projected_month_spend: number | null
  global_warned: boolean
  global_exceeded: boolean
  exceeded_connections: number
  has_any_budget: boolean
  connections: ConnectionBudgetRowDto[]
}

export interface SaveBudgetsInputDto {
  global_enabled: boolean
  global_daily_limit: number | null
  global_monthly_limit: number | null
  warn_percent: number
  connections: {
    connection_id: string
    daily_limit: number | null
    monthly_limit: number | null
    action: "alert" | "block"
  }[]
}

export interface StatsCallPageDto {
  rows: StatsCallRowDto[]
  total_count: number
  unpriced_count: number
  page: number
  page_size: number
  page_count: number
  models: string[]
}

/** 紧凑格式：K / M / B，保留 Token 单位或所属统计标题（§3） */
export function compactTokens(n: number): string {
  if (n >= 1_000_000_000) return `${(n / 1_000_000_000).toFixed(2)}B`
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`
  return String(n)
}

/**
 * 一份统计的来源元数据（后端 `data_contract::Provenance`，P1-4）。
 * 时间均为 UTC 毫秒；`data_at` 为 null 表示范围内没有记录（不是「刚刚」）。
 */
export interface ProvenanceDto {
  /** official = 官方接口；local_record = 本机采集；gateway_log = 网关流水；mixed = 本机与网关记录共存 */
  origin: "official" | "local_record" | "gateway_log" | "mixed"
  unit: "tokens" | "requests" | "percent"
  /** Jolu 生成这份统计的时刻 */
  collected_at: number
  /** 范围内最后一条记录的时间 */
  data_at: number | null
  window_start: number
  window_end: number
  /** 现存最早一条可用记录的时间 */
  earliest_available: number | null
  /** full = 能证明完整；partial = 已知有缺口；as_recorded = 只代表已采到的部分 */
  completeness: "full" | "partial" | "as_recorded"
}
