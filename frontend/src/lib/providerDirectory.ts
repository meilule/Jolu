import type { PlatformId } from "@/types"
import { i18nKey,t } from "../i18n/core.ts"

/**
 * 供应商页的平台目录（Jolu.pen 模块 B 画板 05 / 29）。
 *
 * 名称与「接入方式」文案取自画板 05；两种连接方式的状态按画板 29 与当前实现共同决定：
 *   ready   已实现，可以连接
 *   pending 设计已确认、程序尚未接入：入口显示「待接入」，不假装能连
 *   none    平台不提供该方式，不展示入口
 */
export type ApiProtocol = "openai" | "openai_responses" | "anthropic" | "gemini"

export type ModeState = "ready" | "pending" | "none"
export type QuotaSupportKind = "key-plan" | "extras-aksk" | "extras-session" | "balance" | "console-only"
export type QuotaExtrasKind = "volcengine" | "tencent" | "stepfun"
export type ProviderId = PlatformId | "workbuddy-ai" | "trae-cn" | "qoder-cn" | "zcode-bigmodel" | "minimax-global" | "codearts-global" | "volcengine" | "xiaomi" | "baidu-qianfan" | "tencent-cloud" | "huaweicloud" | "modelscope" | "deepseek" | "kimi" | "minimax" | "stepfun" | "qwen" | "openrouter" | "together" | "fireworks" | "siliconflow" | "groq" | "ollama" | "lmstudio"

export interface BaseUrlChoice {
  label: string
  value: string
  protocol: ApiProtocol
  /** 套餐端点无 /models 接口或返回非套餐全量时，提供官方预载模型列表 */
  presetModels?: readonly string[]
  /** true 表示该套餐端点本身不支持独立的 /models 枚举（如火山 Coding / Agent Plan） */
  noRemoteModels?: boolean
  /** 该档位是否支持套餐额度 / 余额 / 辅助凭据查询（用于界面诚实提示） */
  quotaSupport?: QuotaSupportKind
}

export interface ProviderEntry {
  id: ProviderId
  platformId: PlatformId
  edition?: string
  name: string
  access: string
  subscription: ModeState
  apiKey: ModeState
  /** 搜索别名（如 doubao / ark / mimo / bailian） */
  keywords?: readonly string[]
  /** 地域/子域通配域名（如 `ark.*.volces.com`），供自定义连接自动反查品牌图标 */
  hostPatterns?: readonly string[]
  /** 历史兼容旧域名（如 `api.minimax.chat`），供旧配置自动反查品牌图标 */
  legacyHosts?: readonly string[]
  /** API Key 方式的 Base URL：预填值；locked 表示服务限定地址，不开放编辑 */
  baseUrl?: { value: string; locked: boolean }
  baseUrlChoices?: readonly BaseUrlChoice[]
}

/** 火山方舟 Coding Plan / Agent Plan 内置模型清单（对照 Magpie / models.dev 2026-12-19） */
export const VOLCENGINE_PLAN_MODELS: readonly string[] = [
  "ark-code-latest",
  "doubao-seed-evolving",
  "doubao-seed-2.1-pro",
  "doubao-seed-2.1-lite",
  "doubao-seed-2.0-mini",
  "glm-5.4",
  "glm-5.3-flash",
  "glm-5.3",
  "deepseek-v4.1-flash-1214",
  "deepseek-v4.1-flash",
  "deepseek-v4.1-flash-economy",
  "deepseek-v4-flash",
  "deepseek-v4-pro",
  "kimi-k3.1-pro",
  "kimi-k3",
  "kimi-k2.8-preview",
]

/** 阿里百炼 / 千问 AI 平台 / Qwen Cloud Token Plan 兜底文本模型清单（对照 Magpie / models.dev 2026-12-19） */
export const ALIBABA_PLAN_MODELS: readonly string[] = [
  "auto",
  "qwen4-max",
  "qwen4-max-preview",
  "qwen3.8-max",
  "qwen3.8-flash",
  "qwen3.7-max",
  "qwen3.7-plus",
  "qwen3.6-flash",
  "deepseek-v4.1-flash-1214",
  "deepseek-v4.1-flash",
  "deepseek-v4.1-flash-1017",
  "deepseek-v4-pro",
  "deepseek-v4-pro-0813",
  "deepseek-v4-flash-0731",
  "glm-5.4",
  "glm-5.3",
  "glm-5.2",
  "kimi-k3.1-pro",
]

/** 百度千帆个人 / 企业 Token Plan 内置模型清单（对照 Magpie presets.go） */
export const QIANFAN_PLAN_MODELS: readonly string[] = [
  "qianfan-code-latest",
  "deepseek-v4.1-flash",
  "deepseek-v4-pro",
  "deepseek-v4-pro-0813",
  "deepseek-v4-flash",
  "deepseek-v4-flash-0731",
  "deepseek-v3.2",
  "glm-5.3",
  "glm-5.3-flash",
  "glm-5.2",
  "glm-5.1",
  "glm-5",
]

/** 腾讯云 Token Plan 国内站（个人与企业已统一迁至 tokenhub.tencentmaas.com/plan/*，对照 Magpie / models.dev 2026-12-19） */
export const TENCENT_CHINA_PLAN_MODELS: readonly string[] = [
  "tc-code-latest",
  "auto",
  "hy4",
  "hy4-flash",
  "hy3",
  "glm-5.4",
  "glm-5.3",
  "glm-5.3-flash",
  "glm-5.3-flashx",
  "glm-5.2",
  "kimi-k3.1-pro",
  "kimi-k3.1-pro-highspeed",
  "kimi-k3",
  "kimi-k2.8-preview",
  "kimi-k2.7-code",
  "kimi-k2.7-code-highspeed",
  "kimi-k2.6",
  "deepseek-v4.1-flash-1214",
  "deepseek-v4.1-flash-1017",
  "deepseek-v4.1-flash",
  "deepseek-v4-pro",
  "deepseek-v4-pro-0813",
  "deepseek-v4-pro-202606",
  "minimax-m4",
  "minimax-m4-highspeed",
  "minimax-m3.1-flash",
  "minimax-m3",
  "mimo-v2.6-pro",
  "mimo-v2.6-flash",
  "step-5",
]
export const TENCENT_PERSONAL_PLAN_MODELS: readonly string[] = TENCENT_CHINA_PLAN_MODELS
export const TENCENT_ENTERPRISE_PLAN_MODELS: readonly string[] = TENCENT_CHINA_PLAN_MODELS

/** 腾讯云企业 Token Plan 国际站内置模型清单（对照 Magpie / models.dev 2026-12-19） */
export const TENCENT_ENTERPRISE_INTL_PLAN_MODELS: readonly string[] = [
  "auto",
  "hy4",
  "hy4-flash",
  "glm-5.4",
  "glm-5.3",
  "glm-5.3-flash",
  "glm-5.3-flashx",
  "glm-5.2",
  "kimi-k3.1-pro",
  "kimi-k3.1-pro-highspeed",
  "kimi-k3",
  "kimi-k2.8-preview",
  "kimi-k2.7-code",
  "kimi-k2.7-code-highspeed",
  "deepseek-v4.1-flash-1214",
  "deepseek-v4.1-flash-1017",
  "deepseek-v4.1-flash",
  "deepseek-v4-pro",
  "deepseek-v4-pro-0813",
  "deepseek-v4-pro-202606",
  "minimax-m4",
  "minimax-m4-highspeed",
  "minimax-m3.1-flash",
  "minimax-m3",
  "mimo-v2.6-pro",
  "mimo-v2.6-flash",
  "step-5",
]

/** 华为云 MaaS Token Plan 兜底模型清单（对照 Magpie / models.dev 2026-12-19） */
export const HUAWEICLOUD_PLAN_MODELS: readonly string[] = [
  "openpangu-2.0-pro",
  "openpangu-2.0-flash",
  "glm-5.3",
  "glm-5.2",
  "glm-5.1",
  "kimi-k2.6",
  "deepseek-v4.1-flash-1017",
  "deepseek-v4.1-flash",
  "deepseek-v4-flash",
]

const HUAWEICLOUD_BASE_URL_CHOICES: readonly BaseUrlChoice[] = [
  { label: i18nKey("Token Plan · OpenAI 兼容"), value: "https://api.modelarts-maas.com/plan/v2", protocol: "openai", presetModels: HUAWEICLOUD_PLAN_MODELS, quotaSupport: "console-only" },
  { label: i18nKey("Token Plan · Anthropic 兼容"), value: "https://api.modelarts-maas.com/plan/anthropic", protocol: "anthropic", presetModels: HUAWEICLOUD_PLAN_MODELS, quotaSupport: "console-only" },
  { label: i18nKey("按量付费 · OpenAI 兼容"), value: "https://api.modelarts-maas.com/openai/v1", protocol: "openai" },
  { label: i18nKey("按量付费 · Anthropic 兼容"), value: "https://api.modelarts-maas.com/anthropic", protocol: "anthropic" },
]

/** 华为云国际站 ModelArts MaaS（ap-southeast-1）官方推理端点（support.huaweicloud.com） */
const HUAWEICLOUD_GLOBAL_BASE_URL_CHOICES: readonly BaseUrlChoice[] = [
  { label: i18nKey("国际站（ap-southeast-1）· OpenAI 兼容（v2）"), value: "https://api-ap-southeast-1.modelarts-maas.com/v2", protocol: "openai" },
  { label: i18nKey("国际站（ap-southeast-1）· OpenAI 兼容（v1）"), value: "https://api-ap-southeast-1.modelarts-maas.com/openai/v1", protocol: "openai" },
  { label: i18nKey("国际站（ap-southeast-1）· Anthropic 兼容"), value: "https://api-ap-southeast-1.modelarts-maas.com/anthropic", protocol: "anthropic" },
]

export const PROVIDERS: readonly ProviderEntry[] = [
  // 自定义供应商（D-11）：只有 API Key 方式，协议与地址由用户填写，不预填 Base URL
  { id: "custom", platformId: "custom", name: i18nKey("自定义供应商"), access: i18nKey("名称 / Base URL / API Key"), subscription: "none", apiKey: "ready" },
  { id: "claude", platformId: "claude", name: "Claude Code", access: i18nKey("订阅账号 / API Key"), subscription: "ready", apiKey: "ready", baseUrl: { value: "https://api.anthropic.com", locked: false } },
  { id: "codex", platformId: "codex", name: "Codex", access: i18nKey("订阅账号 / API Key"), subscription: "ready", apiKey: "ready", baseUrl: { value: "https://api.openai.com/v1", locked: false } },
  { id: "gemini", platformId: "gemini", name: "Gemini", access: i18nKey("账号授权 / API Key"), subscription: "ready", apiKey: "ready", baseUrl: { value: "https://generativelanguage.googleapis.com/v1beta/openai", locked: true } },
  /*
   * 画板 05 没有这张卡（待确认）。Antigravity 的额度由本机 agy 自己向 Google 查询并续期，
   * Jolu 只驱动它、不读取也不保存令牌，所以只有「本机登录」一条接入方式，没有 API Key。
   */
  { id: "antigravity", platformId: "antigravity", name: "Antigravity", access: i18nKey("本机登录 / 由 agy 查询额度"), subscription: "ready", apiKey: "none" },
  { id: "grok", platformId: "grok", name: "Grok", access: i18nKey("按可用接入方式连接"), subscription: "ready", apiKey: "ready", baseUrl: { value: "https://api.x.ai/v1", locked: true } },
  { id: "opencode", platformId: "opencode", name: "OpenCode", access: i18nKey("先选择模型服务"), subscription: "ready", apiKey: "ready", baseUrl:{value:"https://opencode.ai/zen/go/v1",locked:true} },
  /*
   * ZCode 有两个账号家族，登录与转发都走各自的上游，必须分开建条目：
   * - `bigmodel`（智谱中国版）：open.bigmodel.cn
   * - `zai`（国际版 z.ai）：api.z.ai
   * 以前只有一条、没有 edition，登录时统一传 "default"，后端只认 BigModel，
   * 导致 z.ai 账号授权后拿不到凭据（连接 secret 为空，网关报「缺少完整授权」）。
   */
  { id: "zcode-bigmodel", platformId: "zcode", edition: "bigmodel", name: i18nKey("ZCode 国内版"), access: i18nKey("BigModel 账号登录 / API Key"), subscription: "ready", apiKey: "ready", baseUrl:{value:"https://open.bigmodel.cn/api/anthropic",locked:true}, baseUrlChoices:[
    {label:i18nKey("国内 Coding Plan · Anthropic"),value:"https://open.bigmodel.cn/api/anthropic",protocol:"anthropic"},
    {label:i18nKey("国内 Coding Plan · OpenAI"),value:"https://open.bigmodel.cn/api/coding/paas/v4",protocol:"openai"},
    {label:i18nKey("国内按量 · OpenAI"),value:"https://open.bigmodel.cn/api/paas/v4",protocol:"openai"},
  ] },
  { id: "zcode", platformId: "zcode", edition: "zai", name: i18nKey("ZCode 国际版"), access: i18nKey("Z.ai 账号登录 / API Key"), subscription: "ready", apiKey: "ready", baseUrl:{value:"https://api.z.ai/api/anthropic",locked:true}, baseUrlChoices:[
    {label:i18nKey("国际 Coding Plan · Anthropic"),value:"https://api.z.ai/api/anthropic",protocol:"anthropic"},
    {label:i18nKey("国际 Coding Plan · OpenAI"),value:"https://api.z.ai/api/coding/paas/v4",protocol:"openai"},
    {label:i18nKey("国际按量 · OpenAI"),value:"https://api.z.ai/api/paas/v4",protocol:"openai"},
  ] },
  { id: "qoder-cn", platformId: "qoder", edition: "cn", name: "Qoder CN", access: i18nKey("账号登录 / 可用模型服务"), subscription: "ready", apiKey: "none" },
  { id: "qoder", platformId: "qoder", edition: "global", name: "Qoder", access: i18nKey("账号登录 / 可用模型服务"), subscription: "ready", apiKey: "none" },
  { id: "workbuddy", platformId: "workbuddy", edition: "cn", name: "WorkBuddy", access: i18nKey("账号登录 / 原工具配置模型"), subscription: "ready", apiKey: "none" },
  { id: "workbuddy-ai", platformId: "workbuddy", edition: "ai", name: "WorkBuddy AI", access: i18nKey("账号登录 / 原工具配置模型"), subscription: "ready", apiKey: "none" },
  /*
   * 预设库（P4.1 + P0，对齐 magpie 的 provider presets）：OpenAI / Anthropic 兼容的常见厂商。
   * 都映射到 platformId "custom"（自定义连接），只预填名称、档位 Base URL、协议与套餐兜底模型，
   * 用户粘贴 Key 即可；不做任何厂商特化逻辑——按 AGENTS.md，不能凭 UI 推断能力。
   */
  { id: "volcengine", platformId: "custom", name: i18nKey("豆包（火山方舟）"), access: i18nKey("Coding / Agent Plan / 按量 API Key"), subscription: "none", apiKey: "ready",
    /* i18n-ignore */ keywords: ["doubao", "ark", "volces", "字节", "火山引擎"],
    hostPatterns: ["ark.*.volces.com"],
    baseUrl: { value: "https://ark.cn-beijing.volces.com/api/coding/v3", locked: false },
    baseUrlChoices: [
      { label: i18nKey("Coding Plan · OpenAI 兼容"), value: "https://ark.cn-beijing.volces.com/api/coding/v3", protocol: "openai", presetModels: VOLCENGINE_PLAN_MODELS, noRemoteModels: true, quotaSupport: "extras-aksk" },
      { label: i18nKey("Coding Plan · Anthropic 兼容"), value: "https://ark.cn-beijing.volces.com/api/coding", protocol: "anthropic", presetModels: VOLCENGINE_PLAN_MODELS, noRemoteModels: true, quotaSupport: "extras-aksk" },
      { label: i18nKey("Agent Plan · OpenAI 兼容"), value: "https://ark.cn-beijing.volces.com/api/plan/v3", protocol: "openai", presetModels: VOLCENGINE_PLAN_MODELS, noRemoteModels: true, quotaSupport: "extras-aksk" },
      { label: i18nKey("Agent Plan · Anthropic 兼容"), value: "https://ark.cn-beijing.volces.com/api/plan", protocol: "anthropic", presetModels: VOLCENGINE_PLAN_MODELS, noRemoteModels: true, quotaSupport: "extras-aksk" },
      { label: i18nKey("按量付费 · OpenAI 兼容"), value: "https://ark.cn-beijing.volces.com/api/v3", protocol: "openai" },
    ] },
  { id: "xiaomi", platformId: "mimo", name: i18nKey("小米 MiMo"), access: i18nKey("小米账号登录 / Token Plan / 按量"), subscription: "ready", apiKey: "ready",
    /* i18n-ignore */ keywords: ["mimo", "xiaomimimo", "token-plan", "小米账号"],
    hostPatterns: ["*.xiaomimimo.com"],
    baseUrl: { value: "https://token-plan-cn.xiaomimimo.com/v1", locked: false },
    baseUrlChoices: [
      { label: i18nKey("Token Plan 国内 · OpenAI 兼容"), value: "https://token-plan-cn.xiaomimimo.com/v1", protocol: "openai", quotaSupport: "key-plan" },
      { label: i18nKey("Token Plan 国内 · Anthropic 兼容"), value: "https://token-plan-cn.xiaomimimo.com/anthropic", protocol: "anthropic", quotaSupport: "key-plan" },
      { label: i18nKey("Token Plan 新加坡 · OpenAI 兼容"), value: "https://token-plan-sgp.xiaomimimo.com/v1", protocol: "openai", quotaSupport: "key-plan" },
      { label: i18nKey("Token Plan 欧洲 · OpenAI 兼容"), value: "https://token-plan-ams.xiaomimimo.com/v1", protocol: "openai", quotaSupport: "key-plan" },
      { label: i18nKey("按量付费 · OpenAI 兼容"), value: "https://api.xiaomimimo.com/v1", protocol: "openai", quotaSupport: "balance" },
      { label: i18nKey("按量付费 · Anthropic 兼容"), value: "https://api.xiaomimimo.com/anthropic", protocol: "anthropic", quotaSupport: "balance" },
    ] },
  { id: "baidu-qianfan", platformId: "custom", name: i18nKey("百度千帆"), access: i18nKey("Token Plan / 按量 API Key"), subscription: "none", apiKey: "ready",
    /* i18n-ignore */ keywords: ["baidu", "qianfan", "ernie", "baidubce", "文心"],
    baseUrl: { value: "https://qianfan.baidubce.com/v2/tokenplan/personal", locked: false },
    baseUrlChoices: [
      { label: i18nKey("Token Plan 个人版 · OpenAI 兼容"), value: "https://qianfan.baidubce.com/v2/tokenplan/personal", protocol: "openai", presetModels: QIANFAN_PLAN_MODELS, noRemoteModels: true, quotaSupport: "console-only" },
      { label: i18nKey("Token Plan 个人版 · Anthropic 兼容"), value: "https://qianfan.baidubce.com/anthropic/tokenplan/personal", protocol: "anthropic", presetModels: QIANFAN_PLAN_MODELS, noRemoteModels: true, quotaSupport: "console-only" },
      { label: i18nKey("Token Plan 企业版 · OpenAI 兼容"), value: "https://qianfan.baidubce.com/v2/tokenplan/team", protocol: "openai", presetModels: QIANFAN_PLAN_MODELS, noRemoteModels: true, quotaSupport: "console-only" },
      { label: i18nKey("Token Plan 企业版 · Anthropic 兼容"), value: "https://qianfan.baidubce.com/anthropic/tokenplan/team", protocol: "anthropic", presetModels: QIANFAN_PLAN_MODELS, noRemoteModels: true, quotaSupport: "console-only" },
      { label: i18nKey("按量付费 · OpenAI 兼容"), value: "https://qianfan.baidubce.com/v2", protocol: "openai" },
      { label: i18nKey("按量付费 · Anthropic 兼容"), value: "https://qianfan.baidubce.com/anthropic", protocol: "anthropic" },
    ] },
  { id: "tencent-cloud", platformId: "custom", name: i18nKey("腾讯云混元 / TokenHub"), access: i18nKey("Token Plan / TokenHub 按量"), subscription: "none", apiKey: "ready",
    /* i18n-ignore */ keywords: ["tencent", "hunyuan", "tokenhub", "lkeap", "混元"],
    hostPatterns: ["tokenhub-intl.tencentcloudmaas.com"],
    legacyHosts: ["api.lkeap.cloud.tencent.com"],
    baseUrl: { value: "https://tokenhub.tencentmaas.com/plan/v3", locked: false },
    baseUrlChoices: [
      { label: i18nKey("Token Plan 国内（个人/企业）· OpenAI 兼容"), value: "https://tokenhub.tencentmaas.com/plan/v3", protocol: "openai", presetModels: TENCENT_CHINA_PLAN_MODELS, quotaSupport: "extras-aksk" },
      { label: i18nKey("Token Plan 国内（个人/企业）· Anthropic 兼容"), value: "https://tokenhub.tencentmaas.com/plan/anthropic", protocol: "anthropic", presetModels: TENCENT_CHINA_PLAN_MODELS, quotaSupport: "extras-aksk" },
      { label: i18nKey("TokenHub 国内按量 · OpenAI 兼容"), value: "https://tokenhub.tencentmaas.com/v1", protocol: "openai" },
      { label: i18nKey("TokenHub 国内按量 · Anthropic 兼容"), value: "https://tokenhub.tencentmaas.com", protocol: "anthropic" },
      { label: i18nKey("TokenHub 国际按量 · OpenAI 兼容"), value: "https://tokenhub-intl.tencentmaas.com/v1", protocol: "openai" },
      { label: i18nKey("TokenHub 国际按量 · Anthropic 兼容"), value: "https://tokenhub-intl.tencentmaas.com", protocol: "anthropic" },
      { label: i18nKey("企业套餐 国际 · OpenAI 兼容"), value: "https://tokenhub-intl.tencentmaas.com/plan/v3", protocol: "openai", presetModels: TENCENT_ENTERPRISE_INTL_PLAN_MODELS, quotaSupport: "extras-aksk" },
      { label: i18nKey("企业套餐 国际 · Anthropic 兼容"), value: "https://tokenhub-intl.tencentmaas.com/plan/anthropic", protocol: "anthropic", presetModels: TENCENT_ENTERPRISE_INTL_PLAN_MODELS, quotaSupport: "extras-aksk" },
    ] },
  { id: "codearts", platformId: "codearts", edition: "cn", name: i18nKey("华为云码道 国内版"), access: i18nKey("华为云 OAuth / MaaS API Key"), subscription: "ready", apiKey: "ready",
    /* i18n-ignore */ keywords: ["huawei", "huaweicloud", "modelarts", "maas", "贵阳", "codearts", "码道", "华为", "agent", "pangu", "盘古", "签到"],
    baseUrl: { value: "https://api.modelarts-maas.com/plan/v2", locked: false },
    baseUrlChoices: HUAWEICLOUD_BASE_URL_CHOICES },
  { id: "codearts-global", platformId: "codearts", edition: "global", name: i18nKey("华为云码道 国际版"), access: i18nKey("华为云国际站 OAuth / MaaS API Key"), subscription: "ready", apiKey: "ready",
    /* i18n-ignore */ keywords: ["huawei", "huaweicloud", "modelarts", "maas", "codearts", "码道", "华为", "agent", "international", "global", "ap-southeast-1"],
    hostPatterns: ["api-*.modelarts-maas.com"],
    baseUrl: { value: "https://api-ap-southeast-1.modelarts-maas.com/v2", locked: false },
    baseUrlChoices: HUAWEICLOUD_GLOBAL_BASE_URL_CHOICES },
  { id: "modelscope", platformId: "custom", name: i18nKey("魔搭（ModelScope）"), access: "API-Inference Token", subscription: "none", apiKey: "ready",
    /* i18n-ignore */ keywords: ["modelscope", "魔搭", "moda"],
    baseUrl: { value: "https://api-inference.modelscope.cn/v1", locked: false } },
  { id: "deepseek", platformId: "custom", name: "DeepSeek", access: i18nKey("名称 / Base URL / API Key"), subscription: "none", apiKey: "ready",
    baseUrl: { value: "https://api.deepseek.com/v1", locked: false },
    baseUrlChoices: [
      { label: i18nKey("OpenAI 兼容"), value: "https://api.deepseek.com/v1", protocol: "openai", quotaSupport: "balance" },
      { label: i18nKey("Anthropic 兼容"), value: "https://api.deepseek.com/anthropic", protocol: "anthropic", quotaSupport: "balance" },
    ] },
  { id: "kimi", platformId: "custom", name: i18nKey("Kimi（月之暗面）"), access: i18nKey("Kimi Code 套餐 / 按量 API Key"), subscription: "none", apiKey: "ready",
    keywords: ["moonshot", "kimi-code"],
    baseUrl: { value: "https://api.moonshot.cn/v1", locked: false },
    baseUrlChoices: [
      { label: i18nKey("按量 国内 · OpenAI 兼容"), value: "https://api.moonshot.cn/v1", protocol: "openai", quotaSupport: "balance" },
      { label: i18nKey("按量 国内 · Anthropic 兼容"), value: "https://api.moonshot.cn/anthropic", protocol: "anthropic", quotaSupport: "balance" },
      { label: i18nKey("Kimi Code 国内 · OpenAI 兼容"), value: "https://api.kimi.com/coding/v1", protocol: "openai", quotaSupport: "key-plan" },
      { label: i18nKey("Kimi Code 国内 · Anthropic 兼容"), value: "https://api.kimi.com/coding", protocol: "anthropic", quotaSupport: "key-plan" },
      { label: i18nKey("Kimi Code 国际 · OpenAI 兼容"), value: "https://api.kimi.ai/coding/v1", protocol: "openai", quotaSupport: "key-plan" },
      { label: i18nKey("Kimi Code 国际 · Anthropic 兼容"), value: "https://api.kimi.ai/coding", protocol: "anthropic", quotaSupport: "key-plan" },
      { label: i18nKey("按量 国际 · OpenAI 兼容"), value: "https://api.moonshot.ai/v1", protocol: "openai", quotaSupport: "balance" },
      { label: i18nKey("按量 国际 · Anthropic 兼容"), value: "https://api.moonshot.ai/anthropic", protocol: "anthropic", quotaSupport: "balance" },
    ] },
  { id: "minimax", platformId: "minimax", edition: "cn", name: i18nKey("MiniMax 国内版"), access: i18nKey("MiniMax Code 账号 / Coding Plan"), subscription: "ready", apiKey: "ready",
    /* i18n-ignore */ keywords: ["minimaxi", "coding-plan", "minimax-code", "签到"],
    legacyHosts: ["api.minimax.cn", "api.minimax.chat"],
    baseUrl: { value: "https://api.minimaxi.com/v1", locked: false },
    baseUrlChoices: [
      { label: i18nKey("国内（含 Coding Plan）· OpenAI 兼容"), value: "https://api.minimaxi.com/v1", protocol: "openai", quotaSupport: "key-plan" },
      { label: i18nKey("国内（含 Coding Plan）· Anthropic 兼容"), value: "https://api.minimaxi.com/anthropic", protocol: "anthropic", quotaSupport: "key-plan" },
    ] },
  { id: "minimax-global", platformId: "minimax", edition: "global", name: i18nKey("MiniMax 国际版"), access: i18nKey("MiniMax Code 账号 / Coding Plan"), subscription: "ready", apiKey: "ready",
    /* i18n-ignore */ keywords: ["minimax.io", "coding-plan", "minimax-code", "global", "签到"],
    baseUrl: { value: "https://api.minimax.io/v1", locked: false },
    baseUrlChoices: [
      { label: i18nKey("国际（含 Coding Plan）· OpenAI 兼容"), value: "https://api.minimax.io/v1", protocol: "openai", quotaSupport: "key-plan" },
      { label: i18nKey("国际（含 Coding Plan）· Anthropic 兼容"), value: "https://api.minimax.io/anthropic", protocol: "anthropic", quotaSupport: "key-plan" },
    ] },
  { id: "stepfun", platformId: "custom", name: i18nKey("StepFun（阶跃星辰）"), access: i18nKey("Step Plan / 按量 API Key"), subscription: "none", apiKey: "ready",
    /* i18n-ignore */ keywords: ["step-plan", "阶跃"],
    baseUrl: { value: "https://api.stepfun.com/step_plan/v1", locked: false },
    baseUrlChoices: [
      { label: i18nKey("国内 Step Plan · OpenAI 兼容"), value: "https://api.stepfun.com/step_plan/v1", protocol: "openai", quotaSupport: "extras-session" },
      { label: i18nKey("国内 Step Plan · Anthropic 兼容"), value: "https://api.stepfun.com/step_plan", protocol: "anthropic", quotaSupport: "extras-session" },
      { label: i18nKey("国内按量 · OpenAI 兼容"), value: "https://api.stepfun.com/v1", protocol: "openai", quotaSupport: "balance" },
      { label: i18nKey("国内按量 · Anthropic 兼容"), value: "https://api.stepfun.com", protocol: "anthropic", quotaSupport: "balance" },
      { label: i18nKey("国际 Step Plan · OpenAI 兼容"), value: "https://api.stepfun.ai/step_plan/v1", protocol: "openai", quotaSupport: "extras-session" },
      { label: i18nKey("国际 Step Plan · Anthropic 兼容"), value: "https://api.stepfun.ai/step_plan", protocol: "anthropic", quotaSupport: "extras-session" },
      { label: i18nKey("国际按量 · OpenAI 兼容"), value: "https://api.stepfun.ai/v1", protocol: "openai", quotaSupport: "balance" },
      { label: i18nKey("国际按量 · Anthropic 兼容"), value: "https://api.stepfun.ai", protocol: "anthropic", quotaSupport: "balance" },
    ] },
  { id: "qwen", platformId: "custom", name: i18nKey("Qwen（通义千问）"), access: i18nKey("百炼 / 千问 / Qwen Cloud Token Plan / 按量"), subscription: "none", apiKey: "ready",
    /* i18n-ignore */ keywords: ["bailian", "dashscope", "通义", "百炼", "千问", "alibaba", "qwencloud"],
    hostPatterns: ["token-plan.*.maas.aliyuncs.com", "*.maas.qwencloudapi.com"],
    baseUrl: { value: "https://dashscope.aliyuncs.com/compatible-mode/v1", locked: false },
    baseUrlChoices: [
      { label: i18nKey("百炼 国内按量 · OpenAI 兼容"), value: "https://dashscope.aliyuncs.com/compatible-mode/v1", protocol: "openai" },
      { label: i18nKey("百炼 国内按量 · Anthropic 兼容"), value: "https://dashscope.aliyuncs.com/apps/anthropic", protocol: "anthropic" },
      { label: i18nKey("百炼 Token Plan · OpenAI 兼容"), value: "https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1", protocol: "openai", presetModels: ALIBABA_PLAN_MODELS, quotaSupport: "console-only" },
      { label: i18nKey("百炼 Token Plan · Anthropic 兼容"), value: "https://token-plan.cn-beijing.maas.aliyuncs.com/apps/anthropic", protocol: "anthropic", presetModels: ALIBABA_PLAN_MODELS, quotaSupport: "console-only" },
      { label: i18nKey("千问平台 Token Plan · OpenAI 兼容"), value: "https://token-plan.maas.qianwenaiapi.com/compatible-mode/v1", protocol: "openai", presetModels: ALIBABA_PLAN_MODELS, quotaSupport: "console-only" },
      { label: i18nKey("千问平台 Token Plan · Anthropic 兼容"), value: "https://token-plan.maas.qianwenaiapi.com/apps/anthropic", protocol: "anthropic", presetModels: ALIBABA_PLAN_MODELS, quotaSupport: "console-only" },
      { label: i18nKey("阿里云国际 Token Plan · OpenAI 兼容"), value: "https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1", protocol: "openai", presetModels: ALIBABA_PLAN_MODELS, quotaSupport: "console-only" },
      { label: i18nKey("阿里云国际 Token Plan · Anthropic 兼容"), value: "https://token-plan.ap-southeast-1.maas.aliyuncs.com/apps/anthropic", protocol: "anthropic", presetModels: ALIBABA_PLAN_MODELS, quotaSupport: "console-only" },
      { label: i18nKey("Qwen Cloud Token Plan · OpenAI 兼容"), value: "https://token-plan.maas.qwencloudapi.com/compatible-mode/v1", protocol: "openai", presetModels: ALIBABA_PLAN_MODELS, quotaSupport: "console-only" },
      { label: i18nKey("Qwen Cloud Token Plan · Anthropic 兼容"), value: "https://token-plan.maas.qwencloudapi.com/apps/anthropic", protocol: "anthropic", presetModels: ALIBABA_PLAN_MODELS, quotaSupport: "console-only" },
      { label: i18nKey("国际 DashScope · OpenAI 兼容"), value: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1", protocol: "openai" },
      { label: i18nKey("国际 DashScope · Anthropic 兼容"), value: "https://dashscope-intl.aliyuncs.com/apps/anthropic", protocol: "anthropic" },
    ] },
  { id: "openrouter", platformId: "custom", name: "OpenRouter", access: i18nKey("OpenAI / Anthropic 兼容 API Key"), subscription: "none", apiKey: "ready",
    baseUrl: { value: "https://openrouter.ai/api/v1", locked: false },
    baseUrlChoices: [
      { label: i18nKey("OpenAI 兼容"), value: "https://openrouter.ai/api/v1", protocol: "openai", quotaSupport: "balance" },
      { label: i18nKey("Anthropic 兼容"), value: "https://openrouter.ai/api", protocol: "anthropic", quotaSupport: "balance" },
    ] },
  { id: "together", platformId: "custom", name: "Together", access: i18nKey("名称 / Base URL / API Key"), subscription: "none", apiKey: "ready", baseUrl: { value: "https://api.together.xyz/v1", locked: false } },
  { id: "fireworks", platformId: "custom", name: "Fireworks", access: i18nKey("名称 / Base URL / API Key"), subscription: "none", apiKey: "ready", baseUrl: { value: "https://api.fireworks.ai/inference/v1", locked: false } },
  { id: "siliconflow", platformId: "custom", name: i18nKey("SiliconFlow（硅基流动）"), access: i18nKey("国内站 / 国际站 API Key"), subscription: "none", apiKey: "ready",
    /* i18n-ignore */ keywords: ["siliconflow", "硅基", "siliconcloud"],
    baseUrl: { value: "https://api.siliconflow.cn/v1", locked: false },
    baseUrlChoices: [
      { label: i18nKey("国内站（CNY）· OpenAI 兼容"), value: "https://api.siliconflow.cn/v1", protocol: "openai", quotaSupport: "balance" },
      { label: i18nKey("国际站（USD）· OpenAI 兼容"), value: "https://api.siliconflow.com/v1", protocol: "openai", quotaSupport: "balance" },
    ] },
  { id: "groq", platformId: "custom", name: "Groq", access: i18nKey("名称 / Base URL / API Key"), subscription: "none", apiKey: "ready", baseUrl: { value: "https://api.groq.com/openai/v1", locked: false } },
  { id: "ollama", platformId: "ollama", name: "Ollama", access: i18nKey("订阅账号 / API Key"), subscription: "ready", apiKey: "ready", baseUrl: { value: "http://127.0.0.1:11434/v1", locked: false }, baseUrlChoices: [
    { label: i18nKey("本机 · OpenAI 兼容"), value: "http://127.0.0.1:11434/v1", protocol: "openai" },
    { label: i18nKey("本机 · Anthropic 兼容"), value: "http://127.0.0.1:11434", protocol: "anthropic" },
    { label: i18nKey("Cloud · OpenAI 兼容"), value: "https://ollama.com/v1", protocol: "openai" },
    { label: i18nKey("Cloud · Anthropic 兼容"), value: "https://ollama.com", protocol: "anthropic" },
  ] },
  { id: "croli", platformId: "croli", name: "Croli", access: i18nKey("浏览器授权 / 本机导入 / API Key"), subscription: "ready", apiKey: "ready", baseUrl: { value: "https://ds.croli.net/v1", locked: true } },
  { id: "lmstudio", platformId: "custom", name: i18nKey("LM Studio（本机）"), access: i18nKey("名称 / Base URL / API Key"), subscription: "none", apiKey: "ready", baseUrl: { value: "http://127.0.0.1:1234/v1", locked: false } },
  // Trae 不在原画板里，按鼠鼠要求保留并已补进 Jolu.pen 画板 05 / 06 / 29
  { id: "trae-cn", platformId: "trae", edition: "cn", name: "Trae CN", access: i18nKey("账号登录 / 本机登录"), subscription: "ready", apiKey: "none" },
  { id: "trae", platformId: "trae", edition: "global", name: "Trae", access: i18nKey("账号登录 / 本机登录"), subscription: "ready", apiKey: "none" },
]

export function providerEntry(id: ProviderId): ProviderEntry {
  return PROVIDERS.find((entry) => entry.id === id) ?? PROVIDERS[0]
}

/**
 * 一个平台对应多条供应商条目时使用的平台级名称。
 *
 * 这些平台的多个版本 / 地区 / 账号家族共用同一个 `platformId`：ZCode 国内版 + 国际版、
 * Qoder 两个地区、WorkBuddy 两种账号、Trae 两个地区，以及映射到 `custom` 的预设库。
 */
export const PLATFORM_NAMES: Record<string, string> = {
  // ZCode 两个版本共用 platform "zcode"，用量汇总行是两者之和，只能显示平台名
  // （画板无此状态，按计划文档 G4 标「待确认」）。产品名按 ZCode 书写。
  zcode: "ZCode",
  qoder: "Qoder",
  workbuddy: "WorkBuddy",
  trae: "Trae",
  minimax: "MiniMax",
  codearts: i18nKey("华为云码道 / MaaS"),
  // 预设库（DeepSeek、Kimi…）都映射到 custom，汇总行只能给平台级名称
  custom: i18nKey("自定义供应商"),
}

/**
 * 平台显示名（用量汇总行、会话、Skills 等处共用）。
 *
 * 入参是「平台」，不是「供应商条目」：后端 `usage_stats::providers()` 只按
 * `requests.platform` 分组，一个 platformId 可能对应多条供应商条目。旧实现按
 * `id === platform` 查目录，`zcode` 恰好命中「ZCode 国际版」，把国内版 + 国际版的
 * 混合总量隐式标成了单一版本。
 *
 * 规则：平台只有一条供应商条目时沿用条目名（Claude Code / Codex / Gemini …）；
 * 有多条时只给平台级名称，因为版本拆分需要连接 edition 与 `provider_key` 这类
 * 可验证的归因事实，本函数拿不到，不能猜。
 */
/** 本机采集 CLI 平台：不在供应商连接目录 `PROVIDERS` 中，但参与用量统计与会话线程。 */
const LOCAL_PLATFORM_NAMES: Readonly<Record<string, string>> = {
  antigravity: "Antigravity",
  kimi: "Kimi Code",
  qwen: "Qwen Code",
  pi: "Pi",
  dsh: "DeepSeek Harness",
}

export function providerName(platform: string): string {
  const entries = PROVIDERS.filter((entry) => entry.platformId === platform)
  // 多条目平台：返回平台级名称。目录里新增多版本平台却漏登时退回平台 id，
  // 宁可显示原始标识，也不把混合总量标成某一个版本。
  if (entries.length > 1) return t(PLATFORM_NAMES[platform] ?? platform)
  // 单条目平台：条目即平台，沿用条目名
  if (entries.length === 1) return t(entries[0].name)
  // 仅本机采集的 CLI 平台：优先返回对应 CLI 工具名（如 kimi → Kimi Code）
  if (LOCAL_PLATFORM_NAMES[platform]) return LOCAL_PLATFORM_NAMES[platform]
  // 没有这个 platformId：调用方可能传的是条目 id（如 zcode-bigmodel），按条目再查一次；
  // 都查不到就原样返回，不臆测名称
  const entryName = PROVIDERS.find((entry) => entry.id === platform)?.name
  return entryName ? t(entryName) : platform
}

/** 统计和会话筛选使用平台 ID，同一平台的多个供应商条目合并。 */
export function providerPlatformOptions(): { value: string; label: string }[] {
  return [...new Set(PROVIDERS.map((entry) => entry.platformId))]
    .map((value) => ({ value, label: providerName(value) }))
}

/** 用量统计与会话线程筛选可用的完整平台清单（含仅本机采集的 CLI 平台）。 */
export function usagePlatformOptions(): { value: string; label: string }[] {
  const ids = [...new Set([...PROVIDERS.map((entry) => entry.platformId), ...Object.keys(LOCAL_PLATFORM_NAMES)])]
  return ids.map((value) => ({ value, label: providerName(value) }))
}

export interface ProviderConnection {
  id?: string
  platformId: string
  edition?: string | null
  baseUrl?: string | null
}

