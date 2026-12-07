import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { dirname, resolve } from "node:path"
import test from "node:test"
import { fileURLToPath } from "node:url"
import { PROVIDERS, providerEntry } from "./providerCatalog.ts"
import {
  connectionDisplayIdentity,
  connectionDisplayLabel,
  connectionLogoId,
  connectionOptionTitle,
  customPresetProviderId,
} from "./connectionIdentity.ts"

const __dirname = dirname(fileURLToPath(import.meta.url))
const srcRoot = resolve(__dirname, "..")
const readSrc = (relPath) => readFileSync(resolve(srcRoot, relPath), "utf8")

test("通配域名与历史旧域名全部声明在 PROVIDERS 条目上，providerCatalog 不再保留表外硬编码", () => {
  const catalogSrc = readSrc("lib/providerCatalog.ts")
  assert.doesNotMatch(catalogSrc, /\bLEGACY_LOGO_URLS\b/, "旧域名应声明在对应 ProviderEntry 上，不再外挂表")
  assert.doesNotMatch(catalogSrc, /\bmatchWildcardOrLegacyHost\b/, "通配域名应声明在对应 ProviderEntry 上，不再手写 if")

  assert.ok(providerEntry("volcengine").hostPatterns?.includes("ark.*.volces.com"))
  assert.ok(providerEntry("xiaomi").hostPatterns?.includes("*.xiaomimimo.com"))
  assert.ok(providerEntry("qwen").hostPatterns?.includes("token-plan.*.maas.aliyuncs.com"))
  assert.ok(providerEntry("minimax").legacyHosts?.includes("api.minimax.chat"))
  assert.ok(providerEntry("minimax").legacyHosts?.includes("api.minimax.cn"))

  // 校验所有声明的通配/旧域名、官方子域和本机默认端口都能经单一引擎解析
  assert.equal(customPresetProviderId("https://ark.cn-shanghai.volces.com/api/v3"), "volcengine")
  assert.equal(customPresetProviderId("https://edge.xiaomimimo.com/v1"), "xiaomi")
  assert.equal(customPresetProviderId("https://api.minimax.chat/v1"), "minimax")
  assert.equal(customPresetProviderId("https://api.minimax.cn/v1"), "minimax")
  assert.equal(customPresetProviderId("https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1"), "qwen")
  assert.equal(customPresetProviderId("https://ollama.com/api"), "ollama")
  assert.equal(customPresetProviderId("https://api.ollama.com/v1"), "ollama")
  assert.equal(customPresetProviderId("http://localhost:11434/v1"), "ollama")
  assert.equal(customPresetProviderId("http://192.168.1.8:11434/v1"), "ollama")
  assert.equal(customPresetProviderId("http://localhost:1234/v1"), "lmstudio")
  assert.equal(customPresetProviderId("https://api-ap-southeast-1.modelarts-maas.com/v2"), "codearts-global")
  assert.equal(customPresetProviderId("https://api-ap-southeast-3.modelarts-maas.com/openai/v1"), "codearts-global")
  assert.equal(customPresetProviderId("https://relay.example.com/v1"), "custom")

  // PROVIDERS 内每条带地址的生态全部可自动反查
  for (const entry of PROVIDERS) {
    if (entry.id === "custom") continue
    const urls = [entry.baseUrl?.value, ...(entry.baseUrlChoices?.map((c) => c.value) ?? [])].filter(Boolean)
    for (const url of urls) {
      assert.notEqual(customPresetProviderId(url), "custom", `${entry.id} (${url}) 必须自动反查`)
    }
  }
})

test("connectionDisplayLabel 统一岛头显示名：预设显示品牌，未知中转显示连接名，空名兜底平台名", () => {
  assert.equal(
    connectionDisplayLabel({ platformId: "custom", baseUrl: "http://127.0.0.1:11434/v1", baseName: "本机服务" }),
    "Ollama",
  )
  assert.equal(
    connectionDisplayLabel({ platformId: "custom", baseUrl: "https://relay.example.com/v1", baseName: "ollama拼车" }),
    "ollama拼车",
  )
  assert.equal(
    connectionDisplayLabel({ platformId: "custom", baseUrl: "https://relay.example.com/v1", name: "私有中转 · 3f22****" }),
    "私有中转 · 3f22****",
  )
  assert.equal(
    connectionDisplayLabel({ platformId: "custom", baseUrl: "https://relay.example.com/v1", baseName: "  ", name: " " }),
    "自定义供应商",
  )
  assert.equal(
    connectionDisplayLabel({ platformId: "claude", baseName: "主力号" }, "Claude"),
    "Claude",
  )
  assert.equal(
    connectionDisplayLabel({ platformId: "ollama", baseUrl: "https://relay.example.com/v1", baseName: "云端" }),
    "Ollama",
  )
})

test("connectionOptionTitle 统一抽屉/菜单/分身选项标题：去重品牌词，未知中转不硬拼前缀", () => {
  assert.equal(
    connectionOptionTitle({ platformId: "custom", baseUrl: "http://127.0.0.1:11434/v1", name: "本机服务" }),
    "Ollama · 本机服务",
  )
  assert.equal(
    connectionOptionTitle({ platformId: "custom", baseUrl: "https://ollama.com/v1", name: "ollama拼车 · 3f22****N3Ku" }),
    "ollama拼车 · 3f22****N3Ku",
  )
  assert.equal(
    connectionOptionTitle({ platformId: "custom", baseUrl: "https://api.siliconflow.cn/v1", name: "SiliconFlow 主力" }),
    "SiliconFlow 主力",
  )
  assert.equal(
    connectionOptionTitle({ platformId: "custom", baseUrl: "https://relay.example.com/v1", name: "ollama拼车 · 3f22****N3Ku" }),
    "ollama拼车 · 3f22****N3Ku",
  )
  assert.equal(
    connectionOptionTitle({ platformId: "custom", baseUrl: "https://relay.example.com/v1", name: "  " }),
    "自定义供应商",
  )
  assert.equal(
    connectionOptionTitle({ platformId: "zcode", name: "主力账号" }, "Zcode"),
    "Zcode · 主力账号",
  )
  assert.equal(connectionLogoId({ platformId: "custom", baseUrl: "http://localhost:11434/v1" }), "ollama")
  assert.deepEqual(
    connectionDisplayIdentity({ platformId: "custom", baseUrl: "https://relay.example.com/v1" }),
    { logoId: "custom", brandName: null, platformName: "自定义供应商" },
  )
})

test("防退化护栏：灵动岛图标强制走 logoId，且清除过期平台名硬编码", () => {
  const usageIslandSrc = readSrc("components/island/UsageIsland.tsx")
  const capsuleIslandSrc = readSrc("components/island/CapsuleIsland.tsx")
  const drawerSrc = readSrc("components/island/IslandConnectionDrawer.tsx")
  const switcherSrc = readSrc("components/island/IslandConnectionSwitcher.tsx")
  const contextMenuSrc = readSrc("views/ContextMenuWindow.tsx")
  const modelSrc = readSrc("hooks/useIslandWindowModel.ts")

  // IslandData.logoId 必须为必填，防止下游新增图标位顺手写 data.platform
  assert.match(usageIslandSrc, /^\s*logoId:\s*ProviderId\b/m, "IslandData.logoId 应为必填字段")
  assert.doesNotMatch(usageIslandSrc, /<PlatformLogo\s+platform=\{data\.platform\}/, "UsageIsland 不得把 data.platform 直接传给 PlatformLogo")
  assert.doesNotMatch(capsuleIslandSrc, /<PlatformLogo\s+platform=\{data\.platform\}/, "CapsuleIsland 不得把 data.platform 直接传给 PlatformLogo")
  assert.doesNotMatch(drawerSrc, /<PlatformLogo\s+platform=\{opt\.platformId\}/, "IslandConnectionDrawer 必须使用 opt.logoId")
  assert.doesNotMatch(switcherSrc, /<PlatformLogo\s+platform=\{item\.platformId\}/, "IslandConnectionSwitcher 必须使用 item.logoId")
  assert.doesNotMatch(contextMenuSrc, /platform:\s*item\.platformId\b/, "ContextMenuWindow 必须使用 item.logoId")
  assert.doesNotMatch(modelSrc, /const\s+PLATFORM_NAMES\s*:/, "useIslandWindowModel 不应再维护局部 4 平台名称映射")
})
