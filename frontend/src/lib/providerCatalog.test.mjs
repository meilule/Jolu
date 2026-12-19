import assert from "node:assert/strict"
import test from "node:test"
import * as catalog from "./providerCatalog.ts"
import { accountLabel, accountsFor } from "./usageFilters.ts"
import {
  PROVIDERS,
  canConnect,
  canStartVerify,
  canEnterManualModel,
  connectionBadge,
  defaultMode,
  editSaveState,
  fallsBackToManualModel,
  filterModels,
  modelBusyAfter,
  modelFetchErrorText,
  protocolBaseUrlHint,
  protocolLabel,
  providerEntry,
  providerName,
  requestGate,
  showsModeTabs,
  singleModeReason,
  validateConnectionName,
} from "./providerCatalog.ts"

test("统计与会话筛选按平台去重，预设和地区版本不会传入无效 ID", () => {
  const options = catalog.providerPlatformOptions()
  assert.deepEqual(options.map((option) => option.value), [...new Set(PROVIDERS.map((entry) => entry.platformId))])
  assert.equal(options.find((option) => option.value === "zcode").label, "ZCode")
  assert.equal(options.find((option) => option.value === "custom").label, "自定义供应商")
  assert.ok(!options.some((option) => option.value === "zcode-bigmodel" || option.value === "deepseek"))
})

test("供应商目录保留自定义与现有平台，地区版本独立展示", () => {
  // ZCode 拆成国内 / 国际两条（各有上游与账号家族），所以名称与 edition 清单都多一项。
  // 预设库插在 ZCode 与 Qoder 之间（P4.1），Qoder / WorkBuddy / Trae 的地区版本仍在最后
  assert.deepEqual(PROVIDERS.map((p) => p.name), [
    "自定义供应商", "Claude Code", "Codex", "Gemini", "Antigravity", "Grok", "OpenCode",
    "ZCode 国内版", "ZCode 国际版",
    "Qoder CN", "Qoder", "WorkBuddy", "WorkBuddy AI",
    "豆包（火山方舟）", "小米 MiMo", "百度千帆", "腾讯云混元 / TokenHub", "华为云码道 国内版", "华为云码道 国际版", "魔搭（ModelScope）",
    "DeepSeek", "Kimi（月之暗面）", "MiniMax 国内版", "MiniMax 国际版", "StepFun（阶跃星辰）", "Qwen（通义千问）",
    "OpenRouter", "Together", "Fireworks", "SiliconFlow（硅基流动）", "Groq", "Ollama", "Croli", "LM Studio（本机）",
    "Trae CN", "Trae",
  ])
  // 预设库（P4.1 + P0 + P1）都映射到 custom 平台（小米 MiMo、MiniMax、华为云码道/MaaS 已升级为独立订阅+API平台）
  const presets = PROVIDERS.filter((p) => p.id.startsWith("deepseek") || ["volcengine", "baidu-qianfan", "tencent-cloud", "modelscope", "kimi", "stepfun", "qwen", "openrouter", "together", "fireworks", "siliconflow", "groq", "lmstudio"].includes(p.id))
  assert.ok(presets.length >= 14, `预设库应有 14 个以上条目，实际 ${presets.length}`)
  for (const p of presets) {
    assert.equal(p.platformId, "custom", `${p.id} 预设必须映射到 custom 平台`)
    assert.equal(p.subscription, "none", `${p.id} 预设没有订阅登录`)
    assert.ok(p.baseUrl?.value.startsWith("http"), `${p.id} 预设要预填地址`)
  }
  const xiaomi = providerEntry("xiaomi")
  assert.equal(xiaomi.platformId, "mimo")
  assert.equal(xiaomi.subscription, "ready")
  assert.equal(xiaomi.apiKey, "ready")
  const mmCn = providerEntry("minimax")
  const mmGlobal = providerEntry("minimax-global")
  assert.equal(mmCn.platformId, "minimax")
  assert.equal(mmCn.edition, "cn")
  assert.equal(mmGlobal.platformId, "minimax")
  assert.equal(mmGlobal.edition, "global")
  assert.equal(mmCn.subscription, "ready")
  assert.equal(mmGlobal.subscription, "ready")
  const ollama = providerEntry("ollama")
  assert.equal(ollama.platformId, "ollama", "Ollama 需要独立平台，才能保存本机订阅登录")
  assert.equal(ollama.subscription, "ready")
  assert.equal(ollama.apiKey, "ready")
  assert.deepEqual(ollama.baseUrlChoices.map((choice) => [choice.label, choice.value]), [
    ["本机 · OpenAI 兼容", "http://127.0.0.1:11434/v1"],
    ["本机 · Anthropic 兼容", "http://127.0.0.1:11434"],
    ["Cloud · OpenAI 兼容", "https://ollama.com/v1"],
    ["Cloud · Anthropic 兼容", "https://ollama.com"],
  ])
  assert.deepEqual(PROVIDERS.filter(p => p.edition).map(p => [p.id, p.platformId, p.edition]), [
    ["zcode-bigmodel", "zcode", "bigmodel"], ["zcode", "zcode", "zai"],
    ["qoder-cn", "qoder", "cn"], ["qoder", "qoder", "global"],
    ["workbuddy", "workbuddy", "cn"], ["workbuddy-ai", "workbuddy", "ai"],
    ["codearts", "codearts", "cn"], ["codearts-global", "codearts", "global"],
    ["minimax", "minimax", "cn"], ["minimax-global", "minimax", "global"],
    ["trae-cn", "trae", "cn"], ["trae", "trae", "global"],
  ])
})

test("连接供应商优先使用后端区域，本机来源可回退，未知区域不猜", () => {
  const variants = [
    ["qoder", "cn", "qoder-cn", "cn"], ["qoder", "global", "qoder", "global"],
    ["workbuddy", "cn", "workbuddy", "main"], ["workbuddy", "ai", "workbuddy-ai", "ai"],
    ["trae", "cn", "trae-cn", "cn"], ["trae", "global", "trae", "ide"],
  ]
  for (const [platformId, edition, expected, source] of variants) {
    assert.equal(catalog.connectionProviderId({ id: "browser:opaque", platformId, edition }), expected)
    assert.equal(catalog.connectionProviderId({ id: `monitor:native:${platformId}:${source}`, platformId }), expected)
  }
  assert.equal(catalog.connectionProviderId({ id: "monitor:native:qoder:cn", platformId: "qoder", edition: "global" }), "qoder")
  for (const platformId of ["qoder", "workbuddy", "trae"]) {
    assert.equal(catalog.connectionProviderId({ id: "browser:opaque", platformId }), null)
    assert.equal(catalog.connectionProviderId({ id: "monitor:native:qoder:cn", platformId, edition: "invalid" }), null)
    assert.equal(catalog.connectionProviderEntry({ platformId }).name, `${providerEntry(platformId).name} · 区域未知`)
  }
  assert.equal(catalog.connectionProviderId({ platformId: "codex" }), "codex")
  assert.equal(catalog.connectionProviderId({ id: "monitor:native:trae:cn", platformId: "qoder" }), null)
})

test("统计账号标签显示版本名称，统计供应商筛选仍按平台家族", () => {
  const accounts = [
    { id: "browser:cn", platformId: "qoder", edition: "cn", baseName: "国内" },
    { id: "browser:global", platformId: "qoder", edition: "global", baseName: "海外" },
  ]
  assert.equal(accountLabel(accounts[0]), "国内 · Qoder CN")
  assert.equal(accountLabel(accounts[1]), "海外 · Qoder")
  assert.equal(accountsFor(accounts, "qoder").length, 2)
})

test("连接方式：两种都实现才显示页签，待接入不能连接", () => {
  assert.equal(showsModeTabs(providerEntry("claude")), true)
  assert.equal(showsModeTabs(providerEntry("zcode")), true)
  assert.equal(defaultMode(providerEntry("zcode")), "subscription")
  assert.equal(singleModeReason(providerEntry("zcode")), null)
  assert.match(singleModeReason(providerEntry("trae")), /暂不支持 API Key/)
  assert.equal(singleModeReason(providerEntry("codex")), null)
  assert.equal(canConnect(providerEntry("opencode")), true)
  assert.equal(canConnect(providerEntry("trae")), true)
  assert.equal(providerEntry("gemini").baseUrl.locked, true)
})

test("数量徽标", () => {
  assert.equal(connectionBadge(0), "尚未连接")
  assert.equal(connectionBadge(2), "2 个账号")
})

test("连接名称去空白、同平台同方式不得重名", () => {
  const existing = [{ platformId: "codex", kind: "api", baseName: "工作 API" }]
  assert.equal(validateConnectionName("  ", existing, "codex", "api"), "请填写连接名称")
  assert.match(validateConnectionName(" 工作 API ", existing, "codex", "api"), /同名/)
  assert.equal(validateConnectionName("工作 API", existing, "codex", "auth"), null)
  assert.equal(validateConnectionName("工作 API", existing, "claude", "api"), null)
})

test("连接重名仅限制同一供应商版本与方式", () => {
  const existing = [{ id: "browser:cn", platformId: "qoder", edition: "cn", kind: "auth", baseName: "工作账号" }]
  assert.match(validateConnectionName("工作账号", existing, "qoder-cn", "auth"), /同名/)
  assert.equal(validateConnectionName("工作账号", existing, "qoder", "auth"), null)
})

test("模型搜索不区分大小写并保留顺序", () => {
  const models = ["coding-main", "Coding-Fast", "reasoning-pro"]
  assert.deepEqual(filterModels(models, "coding"), ["coding-main", "Coding-Fast"])
  assert.deepEqual(filterModels(models, " "), models)
})

test("自定义供应商只有 API Key 方式，可以连接且不显示方式页签", () => {
  const custom = providerEntry("custom")
  assert.equal(custom.id, "custom")
  assert.equal(canConnect(custom), true)
  assert.equal(showsModeTabs(custom), false)
  assert.equal(defaultMode(custom), "apiKey")
  assert.equal(singleModeReason(custom), null)
  assert.equal(custom.baseUrl, undefined)
})

test("自定义供应商协议：Base URL 示例与显示名", () => {
  assert.equal(protocolLabel("openai"), "OpenAI 兼容")
  assert.equal(protocolLabel("anthropic"), "Anthropic 兼容")
  assert.equal(protocolLabel(null), "未记录协议")
  assert.match(protocolBaseUrlHint("openai"), /\/v1$/)
  assert.doesNotMatch(protocolBaseUrlHint("anthropic"), /\/v1$/)
})

test("编辑自定义供应商：更换密钥后必须重新获取模型或验证手填模型才能保存（画板 27）", () => {
  const base = { platformId: "custom", kind: "api", nameChanged: false, nameValid: true, newSecret: "", model: "", modelReady: false }
  // 没有任何改动不能保存；只改名称无需重新验证
  assert.equal(editSaveState(base).canSave, false)
  assert.deepEqual(editSaveState({ ...base, nameChanged: true }), { canSave: true, needsModel: false, reason: null })
  // 更换密钥：需要模型，且模型须由新密钥获取或验证过
  const replaced = { ...base, newSecret: "sk-new" }
  assert.equal(editSaveState(replaced).needsModel, true)
  assert.equal(editSaveState(replaced).canSave, false)
  assert.match(editSaveState(replaced).reason, /重新获取模型/)
  assert.equal(editSaveState({ ...replaced, model: "m-1" }).canSave, false)
  assert.equal(editSaveState({ ...replaced, model: "m-1", modelReady: true }).canSave, true)
  assert.equal(editSaveState({ ...replaced, model: "  ", modelReady: true }).canSave, false)
  // 名称无效时一律不能保存
  assert.equal(editSaveState({ ...replaced, model: "m-1", modelReady: true, nameValid: false }).canSave, false)
  // 其他平台更换密钥仍由后端验证，不要求重新获取模型
  assert.deepEqual(editSaveState({ ...base, platformId: "codex", newSecret: "sk-new" }), { canSave: true, needsModel: false, reason: null })
})

test("自定义供应商获取模型失败：接口不可用时改为手填，密钥被拒时不改（画板 29A 状态 A / 画板 27）", () => {
  assert.equal(fallsBackToManualModel("获取模型失败：HTTP 404 Not Found，请检查 Key 与地址"), true)
  assert.equal(fallsBackToManualModel("网关返回了空模型列表"), true)
  assert.equal(fallsBackToManualModel("无法连接网关：error sending request"), true)
  assert.equal(fallsBackToManualModel("获取模型失败：HTTP 401 Unauthorized，请检查 Key 与地址"), false)
  assert.equal(fallsBackToManualModel("获取模型失败：HTTP 403 Forbidden，请检查 Key 与地址"), false)
  assert.equal(modelFetchErrorText("网关返回了空模型列表"), "获取模型失败：网关返回了空模型列表")
  assert.equal(modelFetchErrorText("获取模型失败：HTTP 404 Not Found"), "获取模型失败：HTTP 404 Not Found")
})

test("请求闸门：新请求或失效后，旧请求的结果一律丢弃（换 Key 期间的验证不能标记新 Key）", () => {
  const gate = requestGate()
  const verifyWithOldKey = gate.begin()
  assert.equal(gate.isCurrent(verifyWithOldKey), true)
  gate.invalidate() // 用户改了 Key
  assert.equal(gate.isCurrent(verifyWithOldKey), false)
  const fetchA = gate.begin()
  const fetchB = gate.begin()
  assert.equal(gate.isCurrent(fetchA), false)
  assert.equal(gate.isCurrent(fetchB), true)
})

test("「手动填写模型」入口：自定义供应商 401 / 403 时不提供，其他平台照旧", () => {
  assert.equal(canEnterManualModel("custom", "获取模型失败：HTTP 401 Unauthorized，请检查 Key 与地址"), false)
  assert.equal(canEnterManualModel("custom", "获取模型失败：HTTP 403 Forbidden，请检查 Key 与地址"), false)
  assert.equal(canEnterManualModel("custom", "网关返回了空模型列表"), true)
  assert.equal(canEnterManualModel("codex", "获取模型失败：HTTP 401 Unauthorized，请检查 Key 与地址"), true)
})

test("模型区忙碌状态：获取与验证互斥，过期请求结束不改状态，任何顺序都不会残留进行中", () => {
  // 复现审查步骤：手填状态下先获取，未返回时开始验证
  let busy = "idle"
  busy = modelBusyAfter(busy, { type: "start", kind: "fetching" })
  assert.equal(canStartVerify(busy), false) // ① 获取进行中不能验证
  busy = modelBusyAfter(busy, { type: "start", kind: "verifying" }) // ② 即使绕过也只保留一种进行中状态
  assert.equal(busy, "verifying")
  busy = modelBusyAfter(busy, { type: "end", current: false }) // 过期的获取结束
  assert.equal(busy, "verifying")
  busy = modelBusyAfter(busy, { type: "end", current: true }) // 验证结束
  assert.equal(busy, "idle")
  assert.equal(canStartVerify(busy), true)
  // 反向：验证中重新获取，过期的验证结束不影响获取
  busy = modelBusyAfter(modelBusyAfter("idle", { type: "start", kind: "verifying" }), { type: "start", kind: "fetching" })
  assert.equal(modelBusyAfter(busy, { type: "end", current: false }), "fetching")
  assert.equal(canStartVerify("verifying"), false)
})

test("Qoder 与 WorkBuddy 密钥在原工具配置",()=>{for(const id of ["qoder","workbuddy"]){const p=providerEntry(id);assert.equal(p.apiKey,"none");assert.equal(singleModeReason(p),`${p.name} 的自定义模型在 ${p.name} 客户端内配置，Jolu 不代管密钥。`)}})
test("ZCode 两个版本各有官方地址与鉴权协议",()=>{
  // 国内版与国际版是两条独立条目（各有 edition 与上游），不再混在一条里。
  const intl=providerEntry("zcode")
  const cn=providerEntry("zcode-bigmodel")
  assert.equal(intl.edition,"zai")
  assert.equal(cn.edition,"bigmodel")
  for(const p of [intl,cn]){
    assert.equal(p.baseUrlChoices.length,3)
    for(const c of p.baseUrlChoices)assert.equal(c.protocol,c.value.endsWith("anthropic")?"anthropic":"openai")
  }
  assert.ok(intl.baseUrlChoices.every(c=>c.value.includes("z.ai")))
  assert.ok(cn.baseUrlChoices.every(c=>c.value.includes("bigmodel.cn")))
})

test("平台显示名：多版本平台只给平台名，单条目平台沿用条目名，未知原样返回", () => {
  // 用量汇总行来自后端 `providers()`，它只按 requests.platform 分组：
  // zcode 一行是国内版 + 国际版的混合总量，绝不能隐式标成其中某一个版本。
  assert.equal(providerName("zcode"), "ZCode")
  for (const version of ["国际版", "国内版"]) {
    assert.ok(!providerName("zcode").includes(version), `平台总量不能带版本后缀 ${version}`)
  }
  // 同样共用 platformId 的其他平台：Qoder / WorkBuddy / Trae 各有两个地区或账号家族
  assert.equal(providerName("qoder"), "Qoder")
  assert.equal(providerName("workbuddy"), "WorkBuddy")
  assert.equal(providerName("trae"), "Trae")
  // 预设库全映射到 custom，汇总行只能是平台级名称
  assert.equal(providerName("custom"), "自定义供应商")

  // 单条目平台：条目即平台，必须仍然返回条目名（不能一刀切成裸平台名）
  assert.equal(providerName("claude"), "Claude Code")
  assert.equal(providerName("codex"), "Codex")
  assert.equal(providerName("gemini"), "Gemini")
  assert.equal(providerName("opencode"), "OpenCode")
  for (const id of ["claude", "codex", "gemini", "grok", "opencode"]) {
    assert.equal(PROVIDERS.filter((p) => p.platformId === id).length, 1, `${id} 应当只有一条条目`)
    assert.equal(providerName(id), PROVIDERS.find((p) => p.platformId === id).name)
  }

  // 传条目 id（不是 platformId）时按条目查，连接页 / Skills 的选择器依赖这一点
  assert.equal(providerName("zcode-bigmodel"), "ZCode 国内版")
  assert.equal(providerName("qoder-cn"), "Qoder CN")
  assert.equal(providerName("workbuddy-ai"), "WorkBuddy AI")
  // 都不认识就原样返回，不臆测名称
  assert.equal(providerName("unknown-platform"), "unknown-platform")
  // 本机采集 CLI 平台（P1/P2 新增）
  assert.equal(providerName("antigravity"), "Antigravity")
  assert.equal(providerName("kimi"), "Kimi Code")
  assert.equal(providerName("pi"), "Pi")
  assert.equal(providerName("dsh"), "DeepSeek Harness")
  const usageOpts = catalog.usagePlatformOptions()
  for (const [id, label] of [["antigravity", "Antigravity"], ["kimi", "Kimi Code"], ["pi", "Pi"], ["dsh", "DeepSeek Harness"]]) {
    assert.equal(usageOpts.find((o) => o.value === id)?.label, label)
  }
})

test("每个 platformId 都登记了平台级名称，不靠条目顺序猜版本", () => {
  // 这条测试保护目录演进：新增一个共用 platformId 的多版本平台却忘了登记
  // PLATFORM_NAMES 时，providerName 会退回裸 platformId——测试在这里失败，
  // 提醒补上中文平台名，而不是默默把混合总量标成某一个版本。
  const platforms = [...new Set(PROVIDERS.map((p) => p.platformId))]
  const multi = platforms.filter((id) => PROVIDERS.filter((p) => p.platformId === id).length > 1)
  assert.deepEqual(multi.sort(), ["codearts", "custom", "minimax", "qoder", "trae", "workbuddy", "zcode"].sort())
  for (const id of multi) {
    const name = providerName(id)
    assert.notEqual(name, id, `${id} 是多条目平台，必须有平台级名称`)
    // 平台级名称不能带版本 / 地区后缀，否则等于把混合总量标成单一版本。
    // 注意 Qoder / Trae 的国际版条目名恰好就是裸平台名，所以这里只禁版本后缀，
    // 不去断言「与所有条目名都不同」——那条会误伤合法命名。
    assert.doesNotMatch(name, /国际版|国内版/, `${id} 的平台名不能带版本后缀`)
  }
})

test("P0 热门厂商多档位与预载模型：豆包（火山方舟）、小米 MiMo、MiniMax、Kimi、StepFun、Qwen", () => {
  const volc = providerEntry("volcengine")
  assert.equal(volc.platformId, "custom")
  assert.equal(volc.baseUrl?.value, "https://ark.cn-beijing.volces.com/api/coding/v3")
  assert.equal(volc.baseUrlChoices?.length, 5)
  assert.equal(catalog.choiceSkipsRemoteFetch(volc, "https://ark.cn-beijing.volces.com/api/coding/v3"), true)
  assert.equal(catalog.choiceSkipsRemoteFetch(volc, "https://ark.cn-beijing.volces.com/api/plan"), true)
  assert.equal(catalog.choiceSkipsRemoteFetch(volc, "https://ark.cn-beijing.volces.com/api/v3"), false)
  assert.ok(catalog.presetModelsFor(volc, "https://ark.cn-beijing.volces.com/api/coding/v3").includes("doubao-seed-2.1-pro"))
  assert.deepEqual(catalog.presetModelsFor(volc, "https://ark.cn-beijing.volces.com/api/v3"), [])

  const xiaomi = providerEntry("xiaomi")
  assert.equal(xiaomi.platformId, "mimo")
  assert.equal(xiaomi.subscription, "ready")
  assert.equal(xiaomi.baseUrl?.value, "https://token-plan-cn.xiaomimimo.com/v1")
  assert.equal(xiaomi.baseUrlChoices?.length, 6)

  const minimax = providerEntry("minimax")
  const minimaxGlobal = providerEntry("minimax-global")
  assert.equal(minimax.platformId, "minimax")
  assert.equal(minimax.baseUrl?.value, "https://api.minimaxi.com/v1", "MiniMax 国内版默认使用新域名以命中 Coding Plan 检测")
  assert.ok(minimaxGlobal.baseUrlChoices?.some((c) => c.value === "https://api.minimax.io/anthropic" && c.protocol === "anthropic"))
  assert.equal(catalog.connectionProviderId({ platformId: "minimax", edition: "cn" }), "minimax")
  assert.equal(catalog.connectionProviderId({ platformId: "minimax", edition: "global" }), "minimax-global")
  assert.equal(catalog.connectionProviderId({ platformId: "mimo" }), "xiaomi")
  assert.equal(catalog.quotaExtrasKindForUrl("https://ark.cn-beijing.volces.com/api/coding/v3"), "volcengine")
  assert.equal(catalog.quotaExtrasKindForUrl("https://ark.cn-beijing.volces.com/api/v3"), null)
  assert.equal(catalog.quotaExtrasKindForUrl("https://tokenhub.tencentmaas.com/plan/v3"), "tencent")
  assert.equal(catalog.quotaExtrasKindForUrl("https://api.lkeap.cloud.tencent.com/plan/v3"), null)
  assert.equal(catalog.quotaExtrasKindForUrl("https://api.stepfun.com/step_plan/v1"), "stepfun")
  assert.equal(catalog.quotaExtrasKindForUrl("https://api.stepfun.com/v1"), null)
  assert.equal(catalog.quotaSupportFor(providerEntry("kimi"), "https://api.kimi.com/coding/v1"), "key-plan")
  assert.equal(catalog.quotaSupportFor(volc, "https://ark.cn-beijing.volces.com/api/coding/v3"), "extras-aksk")

  const kimi = providerEntry("kimi")
  assert.ok(kimi.baseUrlChoices?.some((c) => c.value === "https://api.kimi.com/coding/v1" && c.protocol === "openai"))
  assert.ok(kimi.baseUrlChoices?.some((c) => c.value === "https://api.kimi.ai/coding" && c.protocol === "anthropic"))

  const qwen = providerEntry("qwen")
  assert.ok(catalog.presetModelsFor(qwen, "https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1").includes("qwen3.8-max"))
  assert.equal(catalog.choiceSkipsRemoteFetch(qwen, "https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1"), false)

  // connectionLogoId 支持多档位地址、尾斜杠归一和旧版 MiniMax 域名
  assert.equal(catalog.connectionLogoId({ platformId: "custom", baseUrl: "https://ark.cn-beijing.volces.com/api/v3/" }), "volcengine")
  assert.equal(catalog.connectionLogoId({ platformId: "custom", baseUrl: "https://ark.cn-beijing.volces.com/api/plan" }), "volcengine")
  assert.equal(catalog.connectionLogoId({ platformId: "custom", baseUrl: "https://api.xiaomimimo.com/v1" }), "xiaomi")
  assert.equal(catalog.connectionLogoId({ platformId: "custom", baseUrl: "https://api.kimi.com/coding/v1" }), "kimi")
  assert.equal(catalog.connectionLogoId({ platformId: "custom", baseUrl: "https://api.minimax.chat/v1" }), "minimax")
  assert.equal(catalog.connectionLogoId({ platformId: "custom", baseUrl: "https://token-plan.cn-beijing.maas.aliyuncs.com/apps/anthropic" }), "qwen")
  assert.equal(catalog.connectionLogoId({ platformId: "custom", baseUrl: "https://unknown.example.com/v1" }), "custom")
})

test("P1 国内云大厂套餐：百度千帆、腾讯云混元/TokenHub、华为云 MaaS、魔搭与硅基国际站", () => {
  const qianfan = providerEntry("baidu-qianfan")
  assert.equal(qianfan.platformId, "custom")
  assert.equal(qianfan.baseUrl?.value, "https://qianfan.baidubce.com/v2/tokenplan/personal")
  assert.equal(qianfan.baseUrlChoices?.length, 6)
  assert.equal(catalog.choiceSkipsRemoteFetch(qianfan, "https://qianfan.baidubce.com/v2/tokenplan/personal"), true)
  assert.equal(catalog.choiceSkipsRemoteFetch(qianfan, "https://qianfan.baidubce.com/anthropic/tokenplan/team"), true)
  assert.equal(catalog.choiceSkipsRemoteFetch(qianfan, "https://qianfan.baidubce.com/v2"), false)
  assert.ok(catalog.presetModelsFor(qianfan, "https://qianfan.baidubce.com/v2/tokenplan/personal").includes("qianfan-code-latest"))
  assert.deepEqual(catalog.presetModelsFor(qianfan, "https://qianfan.baidubce.com/v2"), [])

  const tencent = providerEntry("tencent-cloud")
  assert.equal(tencent.platformId, "custom")
  assert.equal(tencent.baseUrl?.value, "https://tokenhub.tencentmaas.com/plan/v3")
  assert.equal(tencent.baseUrlChoices?.length, 8)
  assert.equal(catalog.choiceSkipsRemoteFetch(tencent, "https://tokenhub.tencentmaas.com/plan/anthropic"), false)
  assert.equal(catalog.choiceSkipsRemoteFetch(tencent, "https://tokenhub.tencentmaas.com/v1"), false)
  assert.ok(catalog.presetModelsFor(tencent, "https://tokenhub.tencentmaas.com/plan/v3").includes("tc-code-latest"))
  assert.ok(catalog.presetModelsFor(tencent, "https://tokenhub.tencentmaas.com/plan/v3").includes("hy4"))
  assert.ok(catalog.presetModelsFor(tencent, "https://tokenhub.tencentmaas.com/plan/v3").includes("glm-5.4"))
  assert.equal(catalog.connectionProviderId({ platformId: "custom", baseUrl: "https://api.lkeap.cloud.tencent.com/plan/v3" }), "tencent-cloud")

  const volc = providerEntry("volcengine")
  assert.ok(catalog.presetModelsFor(volc, "https://ark.cn-beijing.volces.com/api/coding/v3").includes("glm-5.4"))
  assert.ok(catalog.presetModelsFor(volc, "https://ark.cn-beijing.volces.com/api/coding/v3").includes("kimi-k3.1-pro"))
  assert.ok(!catalog.presetModelsFor(volc, "https://ark.cn-beijing.volces.com/api/coding/v3").includes("minimax-m3"))

  const qwen = providerEntry("qwen")
  assert.ok(catalog.presetModelsFor(qwen, "https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1").includes("qwen4-max"))
  assert.ok(catalog.presetModelsFor(qwen, "https://token-plan.maas.qwencloudapi.com/compatible-mode/v1").includes("glm-5.4"))
  assert.equal(catalog.connectionProviderId({ platformId: "custom", baseUrl: "https://token-plan.maas.qwencloudapi.com/compatible-mode/v1" }), "qwen")

  const huawei = providerEntry("codearts")
  assert.equal(huawei.platformId, "codearts")
  assert.equal(huawei.subscription, "ready")
  assert.equal(huawei.apiKey, "ready")
  assert.equal(huawei.baseUrl?.value, "https://api.modelarts-maas.com/plan/v2")
  assert.equal(huawei.baseUrlChoices?.length, 4)
  assert.equal(catalog.choiceSkipsRemoteFetch(huawei, "https://api.modelarts-maas.com/plan/v2"), false)
  assert.ok(catalog.presetModelsFor(huawei, "https://api.modelarts-maas.com/plan/v2").includes("glm-5.3"))

  const modelscope = providerEntry("modelscope")
  assert.equal(modelscope.platformId, "custom")
  assert.equal(modelscope.baseUrl?.value, "https://api-inference.modelscope.cn/v1")

  const siliconflow = providerEntry("siliconflow")
  assert.deepEqual(siliconflow.baseUrlChoices?.map((c) => c.value), [
    "https://api.siliconflow.cn/v1",
    "https://api.siliconflow.com/v1",
  ])

  // connectionLogoId 覆盖 P1 全部厂商及多档位地址
  assert.equal(catalog.connectionLogoId({ platformId: "custom", baseUrl: "https://qianfan.baidubce.com/v2" }), "baidu-qianfan")
  assert.equal(catalog.connectionLogoId({ platformId: "custom", baseUrl: "https://qianfan.baidubce.com/anthropic/tokenplan/team" }), "baidu-qianfan")
  assert.equal(catalog.connectionLogoId({ platformId: "custom", baseUrl: "https://tokenhub-intl.tencentmaas.com/v1" }), "tencent-cloud")
  assert.equal(catalog.connectionLogoId({ platformId: "custom", baseUrl: "https://api.lkeap.cloud.tencent.com/plan/anthropic" }), "tencent-cloud")
  assert.equal(catalog.connectionLogoId({ platformId: "custom", baseUrl: "https://api.modelarts-maas.com/openai/v1" }), "codearts")
  assert.equal(catalog.connectionLogoId({ platformId: "custom", baseUrl: "https://api-inference.modelscope.cn/v1" }), "modelscope")
  assert.equal(catalog.connectionLogoId({ platformId: "custom", baseUrl: "https://api.siliconflow.com/v1" }), "siliconflow")

  // connectionProviderId 让 custom 预设连接归回各厂商卡片与筛选器，自建未知地址仍保持 custom
  assert.equal(catalog.connectionProviderId({ platformId: "custom", baseUrl: "https://ark.cn-beijing.volces.com/api/coding/v3" }), "volcengine")
  assert.equal(catalog.connectionProviderId({ platformId: "custom", baseUrl: "https://ark.cn-shanghai.volces.com/api/v3" }), "volcengine")
  assert.equal(catalog.connectionProviderId({ platformId: "custom", baseUrl: "https://qianfan.baidubce.com/v2/tokenplan/personal" }), "baidu-qianfan")
  assert.equal(catalog.connectionProviderId({ platformId: "custom", baseUrl: "https://tokenhub.tencentmaas.com/plan/v3" }), "tencent-cloud")
  assert.equal(catalog.connectionProviderId({ platformId: "custom", baseUrl: "https://api.modelarts-maas.com/plan/v2" }), "codearts")
  assert.equal(catalog.connectionProviderId({ platformId: "codearts", baseUrl: "https://api.modelarts-maas.com/plan/v2" }), "codearts")
  assert.equal(catalog.connectionProviderId({ platformId: "codearts", baseUrl: "https://api-ap-southeast-1.modelarts-maas.com/v2" }), "codearts-global")
  assert.equal(catalog.connectionProviderId({ platformId: "codearts", baseUrl: "https://proxy.example.test/v1", edition: "global" }), "codearts-global")
  assert.equal(catalog.connectionProviderId({ platformId: "codearts", edition: "global" }), "codearts-global")
  assert.equal(catalog.connectionProviderId({ platformId: "custom", baseUrl: "https://api-ap-southeast-3.modelarts-maas.com/v2" }), "codearts-global")
  assert.equal(catalog.connectionProviderId({ platformId: "zcode", edition: "zai" }), "zcode")
  assert.equal(catalog.connectionProviderId({ platformId: "zcode", edition: "bigmodel" }), "zcode-bigmodel")
  assert.equal(catalog.connectionProviderId({ platformId: "zcode", edition: "main" }), "zcode-bigmodel")
  assert.equal(catalog.connectionProviderId({ platformId: "zcode", baseUrl: "https://api.z.ai/api/anthropic" }), "zcode")
  assert.equal(catalog.connectionProviderId({ platformId: "zcode", baseUrl: "https://open.bigmodel.cn/api/anthropic" }), "zcode-bigmodel")
  assert.equal(catalog.connectionProviderId({ platformId: "minimax", baseUrl: "https://proxy.example.test/v1", edition: "global" }), "minimax-global")
  assert.equal(catalog.connectionProviderId({ platformId: "custom", baseUrl: "https://api-inference.modelscope.cn/v1" }), "modelscope")
  assert.equal(catalog.connectionProviderId({ platformId: "custom", baseUrl: "https://api.stepfun.com/step_plan/v1" }), "stepfun")
  assert.equal(catalog.connectionProviderId({ platformId: "custom", baseUrl: "https://api.kimi.com/coding/v1" }), "kimi")
  assert.equal(catalog.connectionProviderId({ platformId: "custom", baseUrl: "https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1" }), "qwen")
  assert.equal(catalog.connectionProviderId({ platformId: "custom", baseUrl: "https://gateway.example.com/v1" }), "custom")
  assert.equal(catalog.connectionProviderId({ platformId: "custom" }), "custom")

  // 目录卡片附加能力标签诚实反映已实现的套餐额度 / Token Plan / 余额查询
  assert.deepEqual(catalog.entryCapabilityTags(providerEntry("volcengine")), ["套餐额度"])
  assert.deepEqual(catalog.entryCapabilityTags(providerEntry("xiaomi")), ["套餐额度", "余额查询"])
  assert.deepEqual(catalog.entryCapabilityTags(providerEntry("tencent-cloud")), ["套餐额度"])
  assert.deepEqual(catalog.entryCapabilityTags(providerEntry("baidu-qianfan")), ["Token Plan"])
  assert.deepEqual(catalog.entryCapabilityTags(providerEntry("codearts")), ["Token Plan"])
  assert.deepEqual(catalog.entryCapabilityTags(providerEntry("qwen")), ["Token Plan"])
  assert.deepEqual(catalog.entryCapabilityTags(providerEntry("stepfun")), ["套餐额度", "余额查询"])
  assert.deepEqual(catalog.entryCapabilityTags(providerEntry("kimi")), ["套餐额度", "余额查询"])
  assert.deepEqual(catalog.entryCapabilityTags(providerEntry("deepseek")), ["余额查询"])
  assert.deepEqual(catalog.entryCapabilityTags(providerEntry("siliconflow")), ["余额查询"])
  assert.deepEqual(catalog.entryCapabilityTags(providerEntry("modelscope")), [])
})

test("融合目录墙：双区同品牌合为一卡，保留原条目用于连接弹窗内切换，不虚构签到能力", () => {
  const cards = catalog.providerDirectoryCards()
  assert.ok(!cards.some((c) => c.key === "custom"), "默认目录墙不放自定义卡，由顶部快捷入口承载")
  const withCustom = catalog.providerDirectoryCards({ includeCustom: true })
  assert.equal(withCustom.length, cards.length + 1)

  // 6 组多版本平台各自合并为 1 张品牌卡
  for (const [key, expectedIds, expectedLabels] of [
    ["codearts", ["codearts", "codearts-global"], ["国内版", "国际版"]],
    ["minimax", ["minimax", "minimax-global"], ["国内版", "国际版"]],
    ["zcode", ["zcode-bigmodel", "zcode"], ["国内版", "国际版"]],
    ["qoder", ["qoder-cn", "qoder"], ["国内版", "国际版"]],
    ["workbuddy", ["workbuddy", "workbuddy-ai"], ["国内版", "AI 版"]],
    ["trae", ["trae-cn", "trae"], ["国内版", "国际版"]],
  ]) {
    const card = cards.find((c) => c.key === key)
    assert.ok(card, `${key} 应合并为单卡`)
    assert.deepEqual(card.entryIds, expectedIds)
    assert.deepEqual(card.editionLabels, expectedLabels)
    assert.equal(card.supportsCheckin, true, `${key} 后端已实现签到`)
    for (const id of expectedIds) {
      const siblings = catalog.providerEditionSiblings(id)
      assert.deepEqual(siblings.map((s) => s.id), expectedIds)
      assert.deepEqual(siblings.map((s) => s.label), expectedLabels)
    }
  }

  // 非双区或自定义预设不显示版本切换，小米 MiMo 不虚标可签到
  assert.deepEqual(catalog.providerEditionSiblings("volcengine"), [])
  assert.deepEqual(catalog.providerEditionSiblings("xiaomi"), [])
  assert.equal(cards.find((c) => c.key === "xiaomi")?.supportsCheckin, false)
  assert.equal(cards.find((c) => c.key === "croli")?.supportsCheckin, true, "Croli 后端已实现每日签到")
  assert.equal(cards.find((c) => c.key === "claude")?.supportsCheckin, false)
  assert.equal(cards.find((c) => c.key === "ollama")?.isLocal, true)
  assert.equal(cards.find((c) => c.key === "lmstudio")?.isLocal, true)

  // 搜索可跨合并卡的名称、别名、地区与档位域名命中
  const huaweiCard = cards.find((c) => c.key === "codearts")
  assert.equal(huaweiCard?.name, "华为云码道 / MaaS")
  assert.equal(huaweiCard?.supportsSubscription, true)
  assert.equal(huaweiCard?.supportsApiKey, true)
  assert.equal(huaweiCard?.supportsCheckin, true)
  assert.equal(catalog.matchesDirectoryQuery(huaweiCard, "maas"), true)
  assert.equal(catalog.matchesDirectoryQuery(huaweiCard, "modelarts"), true)
  assert.ok(!cards.some((c) => c.key === "huaweicloud"), "华为云 MaaS 已并入华为云码道 / MaaS，不再重复展示")
  const mmCard = cards.find((c) => c.key === "minimax")
  assert.equal(catalog.matchesDirectoryQuery(mmCard, "minimax.io"), true)
  assert.equal(catalog.matchesDirectoryQuery(mmCard, "国际版"), true)
  const volcCard = cards.find((c) => c.key === "volcengine")
  assert.equal(catalog.matchesDirectoryQuery(volcCard, "doubao"), true)
  assert.equal(catalog.matchesDirectoryQuery(volcCard, "套餐额度"), true)
  const customCard = withCustom.find((c) => c.key === "custom")
  assert.equal(catalog.matchesDirectoryQuery(customCard, "中转"), true)
})

test("单一配置源护栏：PROVIDERS 中任意声明了地址的生态都自动同步 customPresetProviderId", () => {
  for (const entry of PROVIDERS) {
    if (entry.id === "custom") continue
    const urls = [entry.baseUrl?.value, ...(entry.baseUrlChoices?.map((c) => c.value) ?? [])].filter(Boolean)
    for (const url of urls) {
      const resolved = catalog.customPresetProviderId(url)
      assert.notEqual(resolved, "custom", `${entry.id} 的地址 ${url} 必须自动反查到对应生态，不能退回 custom`)
      const resolvedEntry = providerEntry(resolved)
      assert.ok(
        resolved === entry.id || (entry.platformId !== "custom" && resolvedEntry.platformId === entry.platformId),
        `${entry.id} 的地址 ${url} 误匹配到了 ${resolved}`,
      )
    }
  }

  // 自动覆盖官方子域 / 本机回环 / 局域网默认端口（无需手写 if 分支）
  assert.equal(catalog.customPresetProviderId("https://ollama.com/api"), "ollama")
  assert.equal(catalog.customPresetProviderId("https://api.ollama.com/v1"), "ollama")
  assert.equal(catalog.customPresetProviderId("http://localhost:11434/v1"), "ollama")
  assert.equal(catalog.customPresetProviderId("http://192.168.1.8:11434/v1"), "ollama")
  assert.equal(catalog.customPresetProviderId("http://localhost:1234/v1"), "lmstudio")
  assert.equal(catalog.customPresetProviderId("http://192.168.1.8:1234/v1"), "lmstudio")
  assert.equal(catalog.customPresetProviderId("https://ds.croli.net/v1/chat"), "croli")
  assert.equal(catalog.customPresetProviderId("https://relay.example.com/v1"), "custom")
})

test("connectionDisplayIdentity 统一解析灵动岛与托盘的品牌图标及名称", () => {
  assert.deepEqual(
    catalog.connectionDisplayIdentity({ platformId: "custom", baseUrl: "http://127.0.0.1:11434/v1" }),
    { logoId: "ollama", brandName: "Ollama", platformName: "Ollama" },
  )
  assert.deepEqual(
    catalog.connectionDisplayIdentity({ platformId: "custom", baseUrl: "https://api.siliconflow.cn/v1" }),
    { logoId: "siliconflow", brandName: "SiliconFlow（硅基流动）", platformName: "SiliconFlow（硅基流动）" },
  )
  assert.deepEqual(
    catalog.connectionDisplayIdentity({ platformId: "custom", baseUrl: "https://relay.example.com/v1" }),
    { logoId: "custom", brandName: null, platformName: "自定义供应商" },
  )
  assert.deepEqual(
    catalog.connectionDisplayIdentity({ platformId: "ollama", baseUrl: "https://proxy.example.com/v1" }),
    { logoId: "ollama", brandName: "Ollama", platformName: "Ollama" },
  )
  assert.deepEqual(
    catalog.connectionDisplayIdentity({ platformId: "zcode" }, "Zcode"),
    { logoId: "zcode", brandName: "Zcode", platformName: "Zcode" },
  )
})

test("华为云码道国际版提供国际站独立端点，切换版本时同族保留当前连接方式", () => {
  const cn = providerEntry("codearts")
  const global = providerEntry("codearts-global")
  assert.equal(global.baseUrlChoices?.length, 3)
  assert.ok(global.baseUrlChoices?.every((c) => c.value.startsWith("https://api-ap-southeast-1.modelarts-maas.com/")))
  assert.ok(global.hostPatterns?.includes("api-*.modelarts-maas.com"))

  assert.equal(catalog.modeAfterPlatformSwitch(cn, global, "apiKey"), "apiKey")
  assert.equal(catalog.modeAfterPlatformSwitch(cn, global, "subscription"), "subscription")
  assert.equal(catalog.modeAfterPlatformSwitch(providerEntry("minimax"), providerEntry("minimax-global"), "apiKey"), "apiKey")
  assert.equal(catalog.modeAfterPlatformSwitch(providerEntry("minimax"), providerEntry("minimax-global"), "subscription"), "subscription")
  assert.equal(catalog.modeAfterPlatformSwitch(providerEntry("zcode-bigmodel"), providerEntry("zcode"), "apiKey"), "apiKey")
  assert.equal(catalog.modeAfterPlatformSwitch(providerEntry("zcode-bigmodel"), providerEntry("zcode"), "subscription"), "subscription")

  // 跨平台切换回到目标默认方式；OpenCode 默认进入 API Key
  assert.equal(catalog.modeAfterPlatformSwitch(cn, providerEntry("claude"), "apiKey"), "subscription")
  assert.equal(catalog.modeAfterPlatformSwitch(cn, providerEntry("opencode"), "subscription"), "apiKey")
})

test("阶段 A 回归：qwen 用量筛选、OpenRouter 余额标注、腾讯云国际新域名与新套餐模型", () => {
  assert.equal(providerName("qwen"), "Qwen Code")
  const usageOpts = catalog.usagePlatformOptions()
  assert.equal(usageOpts.find((o) => o.value === "qwen")?.label, "Qwen Code")

  assert.deepEqual(catalog.entryCapabilityTags(providerEntry("openrouter")), ["余额查询"])
  assert.equal(catalog.quotaSupportFor(providerEntry("openrouter"), "https://openrouter.ai/api"), "balance")

  assert.equal(catalog.quotaExtrasKindForUrl("https://tokenhub-intl.tencentcloudmaas.com/plan/v3"), "tencent")
  assert.equal(
    catalog.connectionProviderId({ platformId: "custom", baseUrl: "https://tokenhub-intl.tencentcloudmaas.com/plan/v3" }),
    "tencent-cloud",
  )

  assert.ok(catalog.presetModelsFor(providerEntry("tencent-cloud"), "https://tokenhub.tencentmaas.com/plan/v3").includes("minimax-m4"))
  assert.ok(catalog.presetModelsFor(providerEntry("volcengine"), "https://ark.cn-beijing.volces.com/api/coding/v3").includes("deepseek-v4.1-flash-1214"))
  assert.ok(catalog.presetModelsFor(providerEntry("codearts"), "https://api.modelarts-maas.com/plan/v2").includes("openpangu-2.0-pro"))
})
