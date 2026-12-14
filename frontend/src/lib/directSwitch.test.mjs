import assert from "node:assert/strict"
import test from "node:test"
import {
  bridgeDirectionLabel,
  CATALOG_DIRECT_AGENTS,
  connectionDirectCompatibility,
  connectionDirectCompatibleAgents,
  countCustomizedDirectTiers,
  deriveDirectSwitchState,
  directModelOptions,
  directModeBadgeLabel,
  isCatalogDirectAgent,
  isDirectBridgeWiring,
  isNativeDirectWiring,
  isPreEnableModelMissing,
  normalizeDirectTierDraft,
  resolveCandidateModelDraft,
  sameDirectTargetConfig,
  shouldShowPreEnableModelControl,
  sortDirectCandidates,
} from "./directSwitch.ts"
import { emptyTierDraft, tierDraftFrom, tierModelsFrom } from "./tierModels.ts"

const apiCandidate = (patch = {}) => ({
  connection_id: "c1",
  name: "Test API",
  platform: "custom",
  kind: "api",
  protocol: "openai",
  base_url: "https://api.example.com",
  masked: "sk-***",
  default_model: null,
  models: [],
  compatible: true,
  reason: null,
  ...patch,
})

test("R4：5 家目录工具识别与启用前模型控件判定", () => {
  for (const agent of CATALOG_DIRECT_AGENTS) {
    assert.equal(isCatalogDirectAgent(agent), true, agent)
  }
  for (const agent of ["claude-code", "codex", "gemini", "opencode"]) {
    assert.equal(isCatalogDirectAgent(agent), false, agent)
  }

  // 5 家目录工具：即使已有 models 也允许启用前挑选
  assert.equal(shouldShowPreEnableModelControl("openclaw", apiCandidate({ models: ["gpt-5"] })), true)
  assert.equal(shouldShowPreEnableModelControl("kimi", apiCandidate({ models: [] })), true)
  // 非目录工具：仅当 models 为空时显示启用前输入
  assert.equal(shouldShowPreEnableModelControl("claude-code", apiCandidate({ models: [] })), true)
  assert.equal(shouldShowPreEnableModelControl("claude-code", apiCandidate({ models: ["claude-sonnet-4-6"] })), false)
  // auth 或不兼容候选不显示
  assert.equal(shouldShowPreEnableModelControl("openclaw", apiCandidate({ kind: "auth" })), false)
  assert.equal(shouldShowPreEnableModelControl("openclaw", apiCandidate({ compatible: false })), false)
})

test("R4：directModelOptions、draft 解析与必填校验", () => {
  // 5 家目录工具且有模型列表时省略 ""（工具默认模型）
  const catalogOpts = directModelOptions("openclaw", ["gpt-5", "gpt-5-mini"], "工具默认模型")
  assert.deepEqual(catalogOpts, [
    { value: "gpt-5", label: "gpt-5" },
    { value: "gpt-5-mini", label: "gpt-5-mini" },
  ])

  // 非目录工具保留 ""（工具默认模型）
  const claudeOpts = directModelOptions("claude-code", ["claude-sonnet-4-6"], "工具默认模型")
  assert.deepEqual(claudeOpts, [
    { value: "", label: "工具默认模型" },
    { value: "claude-sonnet-4-6", label: "claude-sonnet-4-6" },
  ])

  // 非列表的 currentValue 会追加到选项里避免丢失
  const customOpts = directModelOptions("qwen", ["qwen3-coder"], "工具默认模型", "qwen-max-custom")
  assert.equal(customOpts.some((o) => o.value === "qwen-max-custom"), true)

  assert.equal(resolveCandidateModelDraft("openclaw", apiCandidate({ default_model: "m1", models: ["m2"] })), "m1")
  assert.equal(resolveCandidateModelDraft("openclaw", apiCandidate({ models: ["m2", "m3"] })), "m2")
  assert.equal(resolveCandidateModelDraft("openclaw", apiCandidate({ models: ["m2"] }), ""), "")
  assert.equal(resolveCandidateModelDraft("claude-code", apiCandidate({ kind: "auth", default_model: "x" })), "")

  // 5 家工具在 models 为空且未填 model 时禁止启用
  assert.equal(isPreEnableModelMissing("openclaw", apiCandidate({ models: [] }), ""), true)
  assert.equal(isPreEnableModelMissing("openclaw", apiCandidate({ models: [] }), "  "), true)
  assert.equal(isPreEnableModelMissing("openclaw", apiCandidate({ models: [] }), "kimi-k2"), false)
  assert.equal(isPreEnableModelMissing("openclaw", apiCandidate({ models: ["gpt-5"] }), ""), false)
  assert.equal(isPreEnableModelMissing("claude-code", apiCandidate({ models: [] }), ""), false)
})

test("R7：Claude Code 直连档位/子代理计数、一致性比对与往返转换", () => {
  const baseDraft = emptyTierDraft()
  assert.equal(countCustomizedDirectTiers("", baseDraft), 0)

  const editedDraft = {
    ...baseDraft,
    models: { ...baseDraft.models, opus: "claude-opus-4-6", haiku: "claude-haiku-4-5" },
    auto: { kind: "model", model: "claude-sonnet-4-6" },
  }
  assert.equal(countCustomizedDirectTiers("claude-haiku-4-5", editedDraft), 4)

  const bareTiers = tierModelsFrom(editedDraft, "claude-sonnet-4-6", "claude-haiku-4-5")
  assert.deepEqual(bareTiers, {
    opus: "claude-opus-4-6",
    haiku: "claude-haiku-4-5",
    autoMode: "claude-sonnet-4-6",
  })

  const roundTripped = tierDraftFrom(bareTiers, "claude-haiku-4-5")
  assert.equal(roundTripped.models.opus, "claude-opus-4-6")
  assert.equal(roundTripped.models.haiku, "claude-haiku-4-5")
  assert.deepEqual(roundTripped.auto, { kind: "model", model: "claude-sonnet-4-6" })

  const applied = {
    model: "claude-sonnet-4-6",
    subagent_model: "claude-haiku-4-5",
    tiers: bareTiers,
  }
  assert.equal(
    sameDirectTargetConfig("c1", "c1", "claude-sonnet-4-6", "claude-haiku-4-5", bareTiers, applied),
    true,
  )
  assert.equal(
    sameDirectTargetConfig("c1", "c2", "claude-sonnet-4-6", "claude-haiku-4-5", bareTiers, applied),
    false,
  )
  assert.equal(
    sameDirectTargetConfig("c1", "c1", "claude-opus-4-6", "claude-haiku-4-5", bareTiers, applied),
    false,
  )
  assert.equal(
    sameDirectTargetConfig("c1", "c1", "claude-sonnet-4-6", "other-subagent", bareTiers, applied),
    false,
  )
  assert.equal(
    sameDirectTargetConfig("c1", "c1", "claude-sonnet-4-6", "claude-haiku-4-5", { ...bareTiers, sonnet: "x" }, applied),
    false,
  )

  const whitespaceAuto = {
    ...baseDraft,
    models: { ...baseDraft.models, opus: "  claude-opus-4-6  " },
    auto: { kind: "model", model: "   " },
  }
  assert.deepEqual(
    tierModelsFrom(normalizeDirectTierDraft(whitespaceAuto), "claude-sonnet-4-6", ""),
    { opus: "claude-opus-4-6" },
    "纯空白 auto.model 不得生成 { autoMode: '   ' }",
  )
})

test("M4/R3：9-CLI 多协议兼容矩阵识别 native 与 bridge，正确回退旧数据并排除 6 家内置平台", () => {
  // 单一 OpenAI 协议的自定义供应商：opencode/openclaw/kimi/pi/dsh/qwen 原生；claude-code/codex/gemini 走桥接
  const openaiOnly = {
    platformId: "custom",
    kind: "api",
    protocol: "openai",
    supportedProtocols: ["openai"],
    protocolUrls: {},
    baseUrl: "https://relay.example.com/v1",
  }
  const compatOpenAI = connectionDirectCompatibility(openaiOnly)
  const byAgentOpenAI = Object.fromEntries(compatOpenAI.map((c) => [c.agent, c]))
  assert.equal(byAgentOpenAI["opencode"].transport, "native")
  assert.equal(byAgentOpenAI["qwen"].transport, "native")
  assert.equal(byAgentOpenAI["claude-code"].transport, "bridge")
  assert.equal(byAgentOpenAI["claude-code"].upstreamProtocol, "openai")
  assert.equal(byAgentOpenAI["codex"].transport, "bridge")
  assert.equal(byAgentOpenAI["gemini"].transport, "bridge")
  assert.equal(compatOpenAI.length, 9)

  // 中转站全协议：9 家全部升级为 native！
  const allProtocols = {
    ...openaiOnly,
    supportedProtocols: ["openai", "openai_responses", "anthropic", "gemini"],
  }
  const compatAll = connectionDirectCompatibility(allProtocols)
  assert.equal(compatAll.length, 9)
  assert.equal(compatAll.every((c) => c.transport === "native"), true)
  assert.equal(compatAll.find((c) => c.agent === "codex")?.upstreamProtocol, "openai_responses")
  assert.equal(compatAll.find((c) => c.agent === "claude-code")?.upstreamProtocol, "anthropic")
  assert.equal(compatAll.find((c) => c.agent === "gemini")?.upstreamProtocol, "gemini")

  // Gemini 单协议：仅 gemini / openclaw / pi 原生，其余不支持转换
  const geminiOnly = {
    platformId: "custom",
    kind: "api",
    protocol: "gemini",
    supportedProtocols: ["gemini"],
    protocolUrls: {},
    baseUrl: "https://generativelanguage.googleapis.com",
  }
  assert.deepEqual(connectionDirectCompatibleAgents(geminiOnly), ["gemini", "openclaw", "pi"])

  // 旧连接无 supportedProtocols 时回退单协议 + 平台隐含协议
  const legacyCodex = {
    platformId: "codex",
    kind: "api",
    protocol: null,
    baseUrl: null,
  }
  const compatCodex = Object.fromEntries(connectionDirectCompatibility(legacyCodex).map((c) => [c.agent, c]))
  assert.equal(compatCodex["codex"].transport, "native")
  assert.equal(compatCodex["codex"].upstreamProtocol, "openai_responses")

  // 6 家内置订阅平台与非 claude/codex auth 排除
  for (const excluded of ["trae", "workbuddy", "qoder", "qoder-cn", "antigravity", "croli"]) {
    assert.deepEqual(connectionDirectCompatibility({ platformId: excluded, kind: "api", protocol: "openai", baseUrl: null }), [])
  }
  assert.deepEqual(connectionDirectCompatibility({ platformId: "claude", kind: "auth", protocol: null, baseUrl: null }), [
    { agent: "claude-code", transport: "native" },
  ])
})

test("M4：DirectSwitchState 三态推导与候选排序（激活置顶 -> native -> bridge -> 不可用置底）", () => {
  const bridgeWiring = {
    agent: "claude-code",
    wired: true,
    config_path: "~/.claude/settings.json",
    notice: null,
    reason: null,
    wiring_mode: "direct_bridge",
    direct_connection_id: "c-bridge",
    direct_connection_name: "OpenAI Relay",
    direct_kind: "api",
    is_relay_wired: false,
    is_direct_wired: true,
    is_native_direct: false,
    is_direct_bridge: true,
    direct_transport: "bridge",
    direct_upstream_protocol: "openai",
    direct_caller_protocol: "anthropic",
  }
  assert.equal(isDirectBridgeWiring(bridgeWiring), true)
  assert.equal(isNativeDirectWiring(bridgeWiring), false)
  const st = deriveDirectSwitchState("claude-code", bridgeWiring, { bridge_active: true, bridge_port: 18731 })
  assert.equal(st.mode, "direct_bridge")
  assert.equal(st.transport, "bridge")
  assert.equal(st.bridgeActive, true)
  assert.equal(st.bridgePort, 18731)
  assert.equal(bridgeDirectionLabel(st.callerProtocol, st.upstreamProtocol), "Anthropic → OpenAI Chat")
  assert.equal(directModeBadgeLabel("bridge"), "单连接路由 · 协议转换（需保持 Jolu 运行）")
  assert.equal(directModeBadgeLabel("native"), "直连模式 · 离线可用")

  const sorted = sortDirectCandidates([
    apiCandidate({ connection_id: "c-bad", name: "Bad", compatible: false, transport: "none" }),
    apiCandidate({ connection_id: "c-br", name: "Bridge A", compatible: true, transport: "bridge" }),
    apiCandidate({ connection_id: "c-nat", name: "Native B", compatible: true, transport: "native" }),
    apiCandidate({ connection_id: "c-act", name: "Active Bridge", compatible: true, transport: "bridge", active: true }),
  ], "c-act")
  assert.deepEqual(sorted.map((c) => c.connection_id), ["c-act", "c-nat", "c-br", "c-bad"])
})

test("Parity：9-CLI × 15 种非空多协议组合与 Rust direct_bridge/codec 真值表全量对齐", () => {
  const PROTOCOLS = ["openai", "openai_responses", "anthropic", "gemini"]
  const RUST_NATIVE = {
    "claude-code": ["anthropic"],
    codex: ["openai_responses"],
    gemini: ["gemini"],
    opencode: ["openai", "anthropic"],
    kimi: ["openai", "anthropic"],
    dsh: ["openai", "anthropic"],
    openclaw: ["openai", "anthropic", "gemini"],
    pi: ["openai", "anthropic", "gemini"],
    qwen: ["openai"],
  }
  const RUST_CALLER = {
    "claude-code": "anthropic",
    codex: "openai_responses",
    gemini: "gemini",
    opencode: "openai",
    openclaw: "openai",
    kimi: "openai",
    pi: "openai",
    dsh: "openai",
    qwen: "openai",
  }
  const RUST_BRIDGE_ALLOWED = {
    anthropic: ["openai"],
    openai_responses: ["openai", "anthropic"],
    gemini: ["openai"],
    openai: ["anthropic"],
  }

  for (let mask = 1; mask < 16; mask++) {
    const subset = PROTOCOLS.filter((_, i) => (mask & (1 << i)) !== 0)
    for (const primary of subset) {
      const actual = connectionDirectCompatibility({
        platformId: "custom",
        kind: "api",
        protocol: primary,
        supportedProtocols: subset,
        protocolUrls: {},
        baseUrl: "https://relay.example.com/v1",
      })
      const actualByAgent = Object.fromEntries(actual.map((c) => [c.agent, c]))

      for (const agent of Object.keys(RUST_NATIVE)) {
        const nativeOrder = RUST_NATIVE[agent]
        const expectedNative = nativeOrder.includes(primary) && subset.includes(primary)
          ? primary
          : nativeOrder.find((p) => subset.includes(p))
        if (expectedNative) {
          assert.equal(actualByAgent[agent]?.transport, "native", `${agent} subset=${subset} primary=${primary}`)
          assert.equal(actualByAgent[agent]?.upstreamProtocol, expectedNative)
        } else {
          const caller = RUST_CALLER[agent]
          const allowed = RUST_BRIDGE_ALLOWED[caller]
          const probeOrder = [primary, ...subset.filter((p) => p !== primary)]
          const expectedBridge = probeOrder.find((p) => allowed.includes(p))
          if (expectedBridge) {
            assert.equal(actualByAgent[agent]?.transport, "bridge", `${agent} subset=${subset} primary=${primary}`)
            assert.equal(actualByAgent[agent]?.upstreamProtocol, expectedBridge)
            assert.equal(actualByAgent[agent]?.callerProtocol, caller)
          } else {
            assert.equal(actualByAgent[agent], undefined, `${agent} should be incompatible for subset=${subset}`)
          }
        }
      }
    }
  }
})

test("Parity 回归：后端 row_to_dto 回退单元素 supportedProtocols=['openai'] 时，Gemini/Codex API 连接仍须补全隐含原生协议", () => {
  // 真实后端 row_to_dto 在 supported_protocols_json IS NULL 且 protocol IS NULL 时返回 ["openai"]，
  // 而后端 direct_bridge::effective_supported_protocols 会为 gemini/codex(官方) 补全隐含原生协议。
  const geminiDtoFromRust = {
    platformId: "gemini",
    kind: "api",
    protocol: null,
    supportedProtocols: ["openai"],
    protocolUrls: {},
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
  }
  const geminiCompat = Object.fromEntries(connectionDirectCompatibility(geminiDtoFromRust).map((c) => [c.agent, c]))
  assert.equal(
    geminiCompat.gemini?.transport,
    "native",
    "Gemini API 连接（row_to_dto 回退 ['openai']）对 gemini CLI 应与 Rust 一致判定为 native",
  )
  assert.equal(geminiCompat.gemini?.upstreamProtocol, "gemini")

  const codexDtoFromRust = {
    platformId: "codex",
    kind: "api",
    protocol: null,
    supportedProtocols: ["openai"],
    protocolUrls: {},
    baseUrl: null,
  }
  const codexCompat = Object.fromEntries(connectionDirectCompatibility(codexDtoFromRust).map((c) => [c.agent, c]))
  assert.equal(
    codexCompat.codex?.transport,
    "native",
    "Codex 官方 API 连接（row_to_dto 回退 ['openai']）对 codex CLI 应与 Rust 一致判定为 native",
  )
  assert.equal(codexCompat.codex?.upstreamProtocol, "openai_responses")
})
