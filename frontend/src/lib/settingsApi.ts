import { invoke, isTauri, type AppSettings } from "./api"
import type { FileOutcomeDto, LibrarySharedStateDto, SubagentDto } from "./librarySharedView"
import type { WslWiringStateDto } from "./wslWiring"
import type { TuneAgentDto } from "./tuneAdvice"
import type { DefaultPage, MainPage } from "./mainNavigation"
import type { WarmupOutcomeDto } from "./events"
import type { Density } from "./appearance"
import type { NetworkDiagnosisDto, NetworkMode } from "./networkSettings"
import type { LibraryAgentDto, SearchApiDto, SearchHitDto, SearchVendorDto } from "./searchSettings"
import type { MaskRecordDto } from "@/components/settings/privacyMasking"

/** 设置 · 数据与存储（画板 92）：请求记录与会话索引的条数 */
export interface StorageCountsDto {
  requests: number
  sessions: number
}

export const settingsApi = {
  storageCounts: () => invoke<StorageCountsDto>("storage_counts"),
  /** 当前应用版本；浏览器预览没有桌面运行时，返回 null 由界面显示「—」 */
  appVersion: async (): Promise<string | null> => {
    if (!isTauri) return null
    const { getVersion } = await import("@tauri-apps/api/app")
    return getVersion()
  },
  /** 设置 · 常规（画板 86）：默认打开页面 */
  setDefaultPage: (page: DefaultPage) => invoke<AppSettings>("set_default_page", { page }),
  /** 只写入上次访问的页面，不广播设置变更 */
  rememberPage: (page: MainPage) => invoke<void>("remember_page", { page }),
  /** 设置 · 外观（画板 88）：界面缩放、列表密度、减少动效；缩放由后端应用到主窗口 */
  setAppearancePreferences: (zoom: number, density: Density, reduceMotion: boolean) =>
    invoke<AppSettings>("set_appearance_preferences", { zoom, density, reduceMotion }),
  /** 将主窗口恢复为与启动画面一致的标准尺寸（1280 × 720，小屏自适应）并居中 */
  resetMainWindowSize: () => invoke<[number, number]>("reset_main_window_size"),
  /** 设置 · 网络与代理（画板 90 / 102）：保存应用联网方式；非手动代理传 null 保留上次的代理地址 */
  setNetwork: (mode: NetworkMode, proxyUrl: string | null) => invoke<AppSettings>("set_network", { mode, proxyUrl }),
  /** 用草稿参数做连接诊断，不保存设置；不发模型请求、不带凭证 */
  diagnoseNetwork: (mode: NetworkMode, proxyUrl: string | null) => invoke<NetworkDiagnosisDto>("diagnose_network", { mode, proxyUrl }),
  /** 设置 · 通知（画板 94）：任务提醒的两个开关，传 null 的保持不变 */
  setTaskNotify: (resumed: boolean | null, finished: boolean | null, quota: boolean | null = null) => invoke<AppSettings>("set_task_notify", { resumed, finished, quota }),
  /** 设置 · 隐私脱敏：快捷总开关 */
  privacyMaskingSet: (on: boolean) => invoke<AppSettings>("privacy_masking_set", { on }),
  /** 设置 · 隐私脱敏：保存完整配置（双开关 / 保形 / 10 项细分 / 自定义词与规则 / 动作 / 白名单） */
  privacyConfigSet: (config: import("@/components/settings/privacyMasking").PrivacyConfigInput) =>
    invoke<AppSettings>("privacy_config_set", { config }),
  /** 设置 · 隐私脱敏：无副作用试跑预览（Try it） */
  privacyPreview: (text: string, config?: import("@/components/settings/privacyMasking").PrivacyConfigInput) =>
    invoke<import("@/components/settings/privacyMasking").PrivacyPreviewDto>("privacy_preview", { text, config: config ?? null }),
  /** 隐私脱敏的处理方式与豁免清单（兼容旧入口）：保存即生效 */
  privacyPolicySet: (actions: Record<string, string>, allow: string[]) => invoke<AppSettings>("privacy_policy_set", { actions, allow }),
  /** 最近的脱敏记录（只在内存、不含原值；新的在前） */
  privacyRecords: () => invoke<MaskRecordDto[]>("privacy_records"),
  privacyRecordsClear: () => invoke<void>("privacy_records_clear"),
  /** ZCode 通道顺序（画板待确认）：开 = 先试免费 Start Plan；立即生效，不用重启网关 */
  zcodeFreeFirstSet: (on: boolean) => invoke<AppSettings>("zcode_free_first_set", { on }),
  /** 联网搜索（画板待确认）：可选后端清单 */
  searchVendors: () => invoke<SearchVendorDto[]>("search_vendors"),
  /** 联网搜索：整体保存；Key 传掩码表示保留原 Key、传原文表示新填。返回的设置里 Key 仍是掩码 */
  searchApisSet: (apis: SearchApiDto[]) => invoke<AppSettings>("search_apis_set", { apis }),
  /** 联网搜索：用已保存的配置试搜（依次尝试启用的后端） */
  searchTry: (query: string) => invoke<SearchHitDto[]>("search_try", { query }),
  /** 搜索插件（MCP）：各 agent 的安装状态 */
  libraryList: () => invoke<LibraryAgentDto[]>("library_list"),
  /** 搜索插件：装到某个 agent（只写 Jolu 自己的条目，同名第三方条目拒绝覆盖） */
  libraryInstall: (agent: string) => invoke<{ agent: string; name: string; created: boolean }>("library_install", { agent }),
  /** 搜索插件：从某个 agent 移除（只删 Jolu 装的） */
  libraryRemove: (agent: string, name: string) => invoke<boolean>("library_remove", { agent, name }),
  /** Library 5.1：共享指令与子代理的定义和各工具的写入现状（无画板，待确认） */
  librarySharedState: () => invoke<LibrarySharedStateDto>("library_shared_state"),
  /** 保存共享指令并写进勾选的工具；没勾选但写过的移除区块 */
  libraryInstructionsSave: (text: string, agents: string[]) => invoke<FileOutcomeDto[]>("library_instructions_save", { text, agents }),
  /** 保存子代理并按各工具格式写文件；取消勾选的删掉 Jolu 写的文件 */
  librarySubagentSave: (def: SubagentDto) => invoke<FileOutcomeDto[]>("library_subagent_save", { def }),
  /** 删除子代理：删掉 Jolu 写的、没被改过的文件 */
  librarySubagentRemove: (name: string) => invoke<FileOutcomeDto[]>("library_subagent_remove", { name }),
  /** 批次 G：保持系统唤醒；不支持的系统上打开会报错，不假装成功 */
  setKeepAwake: (on: boolean) => invoke<AppSettings>("set_keep_awake", { on }),
  /** 批次 G：每日 warm-up 开关与触发小时（后端按 0–23 截断） */
  setWarmup: (enabled: boolean, hour: number) => invoke<AppSettings>("set_warmup", { enabled, hour }),
  /** 最近一次 warm-up 的结果；本次启动后还没跑过为 null */
  warmupLastOutcome: () => invoke<WarmupOutcomeDto | null>("warmup_last_outcome"),
  /** 批次 G：OTLP 导出端点；传 null 关闭导出，保存前后端会校验协议并补 /v1/metrics */
  setOtlpEndpoint: (endpoint: string | null) => invoke<AppSettings>("set_otlp_endpoint", { endpoint }),
  /** 批次 G：按天导出聚合用量到 OTLP 端点（不含会话与凭据） */
  otlpExportUsage: (endpoint: string, days: number, authorization: string | null) =>
    invoke<OtlpExportResultDto>("otlp_export_usage", { endpoint, days, authorization }),
  /** 批次 G：各 agent CLI 的版本、官方最新版本对比与更新方式 */
  agentVersions: (options?: { checkLatest?: boolean; force?: boolean }) =>
    invoke<AgentVersionRow[]>("agent_versions", {
      checkLatest: options?.checkLatest ?? true,
      force: options?.force ?? false,
    }),
  /** 在 Jolu 内执行对应 Agent CLI 的官方升级命令 */
  agentUpdate: (agent: string) => invoke<AgentUpdateResultDto>("agent_update", { agent }),
  /** 批次 G：探测 WSL 与其中 agent 的安装情况（只读） */
  wslProbeAgents: () => invoke<WslProbeDto>("wsl_probe_agents"),
  /** 5.6：某个发行版的网络情况与已接的工具（无画板，待确认） */
  wslWiringState: (distro: string) => invoke<WslWiringStateDto>("wsl_wiring_state", { distro }),
  /** 5.6：接入 WSL 里的一个工具；NAT 下只在已开局域网共享时接，并签专用 Key */
  wslWire: (distro: string, agent: string) => invoke<string>("wsl_wire", { distro, agent }),
  /** 5.6：断开并还原 WSL 里的一个工具，撤销专用 Key */
  wslUnwire: (distro: string, agent: string) => invoke<string>("wsl_unwire", { distro, agent }),
  /** 5.10：按最近 days 天的调用回放，给压缩窗口与缓存时长建议（只读） */
  tuneAdvice: (days: number) => invoke<TuneAgentDto[]>("tune_advice", { days }),
}

/** OTLP 导出结果：成功时带上实际请求的地址与数据点数 */
export interface OtlpExportResultDto {
  endpoint: string
  points: number
  status: number | null
  response: string | null
}

/** 一个 agent 的版本检测结果（与后端 `agent_version::AgentVersion` 一致） */
export interface AgentVersionRow {
  agent: string
  name: string
  found: boolean
  version: string | null
  raw: string | null
  latest_version?: string | null
  has_update?: boolean
  install_via?: string | null
  can_update?: boolean
  update_command: string | null
  update_note: string
  binary_path?: string | null
  check_error?: string | null
  pending?: boolean
}

/** Jolu 内执行 Agent CLI 升级后的结果（与后端 `agent_update::AgentUpdateResult` 一致） */
export interface AgentUpdateResultDto {
  agent: string
  name: string
  before_version: string | null
  after_version: string | null
  latest_version: string | null
  updated: boolean
  via: string
  command: string
  output: string
}

export interface WslAgentRow {
  agent: string
  found: boolean
  path: string | null
  config_path: string
  config_exists: boolean
}

export interface WslProbeDto {
  available: boolean
  reason: string | null
  distros: string[]
  default_distro: string | null
  agents: WslAgentRow[]
}
