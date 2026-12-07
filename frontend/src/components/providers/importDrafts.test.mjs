import assert from "node:assert/strict"
import test from "node:test"
import {
  buildSourceTabs, defaultSelectedDraftReferences, draftOriginSubTag, draftSubtitle,
  formatSelectionFooter, groupImportDrafts, groupLocationHint, importToastDetail,
  importToastTitle, initialSelectedReferences, isImportSourceError, isLocalClientLink,
  isSubscriptionHandover, mergeCustomMagpieItems, partitionGroupDrafts, protocolLabel,
  selectFreshInScope, selectableReferences, selectedHandoverCount, selectedSourceBreakdown,
  setScopeSelection, sourceLabel, splitSourceGroups, toggleReference,
} from "./importDrafts.ts"

/** @param {Partial<import("./importDrafts.ts").ImportDraft>} overrides */
const draft = (overrides = {}) => ({
  reference: "claude-code:env",
  source: "claude-code",
  from: "settings.json env",
  name: "我的中转",
  baseUrl: "https://relay.example.com",
  protocol: "anthropic",
  keyMasked: "••••••••abcd",
  ...overrides,
})

test("错误条目与草稿按 reference 区分", () => {
  assert.equal(isImportSourceError({ source: "codex", error: "config.toml 不存在" }), true)
  assert.equal(isImportSourceError(draft()), false)
})

test("按固定来源优先级（Magpie → CC Switch → Claude Code → Codex）分组，错误并入对应来源", () => {
  const groups = groupImportDrafts([
    draft({ reference: "claude-code:env" }),
    { source: "codex", error: "config.toml 解析失败" },
    draft({ reference: "cc-switch:a1", source: "cc-switch", from: "CC Switch · claude", name: "CC 的 A" }),
    draft({ reference: "magpie:default:ds:0:0", source: "magpie", from: "Magpie", name: "DeepSeek" }),
    draft({ reference: "cc-switch:a2", source: "cc-switch", from: "CC Switch · codex", name: "CC 的 B" }),
  ])
  assert.deepEqual(groups.map((g) => g.source), ["magpie", "cc-switch", "claude-code", "codex"])
  assert.deepEqual(groups[0].drafts.map((d) => d.reference), ["magpie:default:ds:0:0"])
  assert.equal(groups[1].drafts.length, 2)
  assert.deepEqual(groups[2].drafts.map((d) => d.reference), ["claude-code:env"])
  assert.deepEqual(groups[3].errors, ["config.toml 解析失败"])

  const { active, unavailable } = splitSourceGroups(groups)
  assert.deepEqual(active.map((g) => g.source), ["magpie", "cc-switch", "claude-code"])
  assert.deepEqual(unavailable.map((g) => g.source), ["codex"])
})

test("未知来源的显示名退回原始 source", () => {
  assert.equal(sourceLabel("magpie"), "Magpie")
  assert.equal(sourceLabel("claude-code"), "Claude Code")
  assert.equal(sourceLabel("cc-switch"), "CC Switch")
  assert.equal(sourceLabel("future-app"), "future-app")
  assert.equal(protocolLabel("openai"), "OpenAI")
  assert.equal(protocolLabel("anthropic"), "Anthropic")
})

test("默认勾选跳过已存在项；手动勾选仍可切换；错误条目不参与", () => {
  const groups = groupImportDrafts([
    draft({ reference: "a", alreadyExists: false }),
    draft({ reference: "b", source: "magpie", from: "Magpie", name: "重复项", alreadyExists: true }),
    { source: "codex", error: "无法定位用户目录" },
  ])
  assert.deepEqual(selectableReferences(groups), ["b", "a"])
  assert.deepEqual(initialSelectedReferences(groups), ["a"])
  const selected = new Set(initialSelectedReferences(groups))
  assert.deepEqual(new Set(toggleReference(selected, "b")), new Set(["a", "b"]))
  assert.deepEqual(new Set(toggleReference(selected, "a")), new Set())
})

test("手动导入 Magpie 目录/备份时替换旧 Magpie 报错并置顶新草稿", () => {
  const merged = mergeCustomMagpieItems(
    [
      { source: "magpie", error: "本机没有 Magpie 默认配置" },
      draft({ reference: "claude-code:env" }),
    ],
    [draft({ reference: "magpie-staged:sid:0", source: "magpie", from: "Magpie 文件（team.magpie-backup）", name: "DeepSeek" })],
  )
  assert.equal(merged.length, 2)
  assert.equal(isImportSourceError(merged[0]), false)
  assert.equal("reference" in merged[0] ? merged[0].reference : "", "magpie-staged:sid:0")
  const [magpieGroup] = groupImportDrafts(merged)
  assert.equal(groupLocationHint(magpieGroup), "Magpie 文件（team.magpie-backup）")
})

test("导入完成文案：标题计数、详情只留名称去掉 id", () => {
  assert.equal(importToastTitle(["甲（id-1）", "乙（id-2）"]), "已导入 2 个连接")
  assert.equal(importToastDetail(["Magpie · DeepSeek（abc-123）", "CC Switch · 备用（def-456）"]), "Magpie · DeepSeek、CC Switch · 备用")
  assert.equal(importToastDetail([]), undefined)
})

test("区分订阅接管与本机只读关联：接管默认不勾选，本机关联与 Coding Plan Key 默认勾选", () => {
  const qoderSub = draft({
    reference: "magpie-sub:default:plugin:qoder",
    source: "magpie",
    from: "Magpie",
    name: "Qoder 国际版 · user@example.com",
    baseUrl: "",
    protocol: "openai",
    kind: "auth",
    platform: "qoder",
    account: "user@example.com",
    handoverWarning: "接管式迁入：导入后请停用原客户端账号",
  })
  const zcodeNative = draft({
    reference: "magpie-sub:default:plugin:zcode",
    source: "magpie",
    from: "Magpie",
    name: "ZCode · 本机客户端 · user@example.com",
    baseUrl: "",
    protocol: "anthropic",
    kind: "auth",
    platform: "zcode",
    account: "user@example.com",
    keyMasked: "本机钥匙串",
    handoverWarning: null,
  })
  const zcodeKey = draft({
    reference: "magpie-sub:default:plugin:zcode#2",
    source: "magpie",
    from: "Magpie",
    name: "ZCode · 国内版",
    baseUrl: "https://open.bigmodel.cn/api/anthropic",
    protocol: "anthropic",
    kind: "api",
    platform: "zcode",
  })

  assert.equal(isSubscriptionHandover(qoderSub), true)
  assert.equal(isLocalClientLink(qoderSub), false)
  assert.equal(isSubscriptionHandover(zcodeNative), false)
  assert.equal(isLocalClientLink(zcodeNative), true)
  assert.equal(draftSubtitle(zcodeNative), "只读关联本机客户端登录（不修改原客户端）")
  assert.equal(draftSubtitle(qoderSub), "设备令牌接管（导入时在线核验并按需刷新）")

  const groups = groupImportDrafts([qoderSub, zcodeNative, zcodeKey])
  assert.deepEqual(defaultSelectedDraftReferences([qoderSub, zcodeNative, zcodeKey]), [
    zcodeNative.reference,
    zcodeKey.reference,
  ])
  assert.equal(selectedHandoverCount(groups, new Set([zcodeNative.reference, zcodeKey.reference])), 0)
  assert.equal(selectedHandoverCount(groups, new Set([qoderSub.reference, zcodeNative.reference])), 1)

  const sections = partitionGroupDrafts(groups[0].drafts)
  assert.deepEqual(sections.api.map((d) => d.reference), [zcodeKey.reference])
  assert.deepEqual(sections.subscription.map((d) => d.reference), [qoderSub.reference, zcodeNative.reference])
})

test("来源分类页签、子标签提取、局部勾选与底栏按来源拆分计数", () => {
  const magpieApi = draft({ reference: "magpie:1", source: "magpie", from: "Magpie", name: "DeepSeek" })
  const magpieDup = draft({ reference: "magpie:2", source: "magpie", from: "Magpie", name: "OpenRouter", alreadyExists: true })
  const ccClaude = draft({ reference: "cc-switch:1", source: "cc-switch", from: "CC Switch · claude", name: "中转 A" })
  const ccCodex = draft({ reference: "cc-switch:2", source: "cc-switch", from: "CC Switch · codex", name: "中转 B" })
  const groups = groupImportDrafts([
    ccClaude,
    ccCodex,
    magpieApi,
    magpieDup,
    { source: "codex", error: "无上游" },
  ])

  const tabs = buildSourceTabs(groups, [{ source: "magpie", name: "trae", reason: "设备绑定" }])
  assert.deepEqual(tabs, [
    { key: "all", label: "全部", count: 4 },
    { key: "magpie", label: "Magpie", count: 2 },
    { key: "cc-switch", label: "CC Switch", count: 2 },
  ])
  assert.equal(draftOriginSubTag(ccClaude), "claude")
  assert.equal(draftOriginSubTag(magpieApi), null)

  // 只取消 CC Switch 不影响 Magpie 已选项
  const initial = new Set(initialSelectedReferences(groups))
  assert.deepEqual(selectedSourceBreakdown(groups, initial), [
    { source: "magpie", label: "Magpie", count: 1 },
    { source: "cc-switch", label: "CC Switch", count: 2 },
  ])
  assert.equal(formatSelectionFooter(groups, initial, 4), "已选 3 / 4（Magpie 1 · CC Switch 2）")

  const onlyMagpie = setScopeSelection(initial, groups[1].drafts, false)
  assert.deepEqual([...onlyMagpie], ["magpie:1"])

  // 在 Magpie 范围点「仅选新增」保留 CC Switch 的手动勾选
  const bothAll = setScopeSelection(initial, groups[0].drafts, true)
  const resetMagpieFresh = selectFreshInScope(bothAll, groups[0].drafts)
  assert.deepEqual([...resetMagpieFresh].sort(), ["cc-switch:1", "cc-switch:2", "magpie:1"])
  assert.equal(formatSelectionFooter(groups, new Set(), 4), "勾选要导入的条目")
})
