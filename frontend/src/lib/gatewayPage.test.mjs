import { test } from "node:test"
import assert from "node:assert/strict"

import {
  agentLabel, canEscape, canToggleSource, circuitText, gatewayRunLine, nextMode, wiredCount, wiringLine,
} from "./gatewayPage.ts"

const baseStatus = {
  mode: "relay",
  enabled: true,
  port: 12731,
  circuit_threshold: 5,
  auto_escape: true,
  default_connection: null,
  wiring: [
    { agent: "claude-code", wired: true, config_path: "/c/settings.json", notice: null, reason: null },
    { agent: "codex", wired: false, config_path: "/c/config.toml", notice: null, reason: null },
    { agent: "zcode", wired: false, config_path: null, notice: null, reason: "尚未安装或未生成配置文件" },
  ],
  status: undefined,
}

test("运行状态行区分启用、未启动与未知模式", () => {
  assert.equal(gatewayRunLine(null).text, "读取中…")
  assert.equal(gatewayRunLine(baseStatus).text, "模型转发已开启")
  assert.equal(gatewayRunLine(baseStatus).tone, "on")

  const stopped = { ...baseStatus, enabled: false }
  assert.equal(gatewayRunLine(stopped).tone, "danger")
  assert.match(gatewayRunLine(stopped).text, /请重新开启/)

  const observe = { ...baseStatus, mode: "observe" }
  assert.match(gatewayRunLine(observe).text, /未开启模型转发/)

  const unknown = { ...baseStatus, mode: "weird" }
  assert.equal(gatewayRunLine(unknown).tone, "danger")
  assert.match(gatewayRunLine(unknown).text, /无法确认/)
})

test("接线行把原因当作独立状态而不是笼统未接入", () => {
  assert.deepEqual(wiringLine(baseStatus.wiring[0]), { text: "已接入网关", tone: "on" })
  assert.deepEqual(wiringLine(baseStatus.wiring[1]), { text: "未接入", tone: "muted" })
  assert.deepEqual(wiringLine(baseStatus.wiring[2]), {
    text: "尚未安装或未生成配置文件",
    tone: "muted",
  })
})

test("已接入计数与模式切换目标", () => {
  assert.equal(wiredCount(null), 0)
  assert.equal(wiredCount(baseStatus), 1)
  assert.equal(nextMode(baseStatus), "observe")
  assert.equal(nextMode({ ...baseStatus, mode: "observe" }), "relay")
  assert.equal(nextMode(null), "relay")
})

test("逃生门只在 relay 模式可用", () => {
  assert.equal(canEscape(baseStatus), true)
  assert.equal(canEscape({ ...baseStatus, mode: "observe" }), false)
  assert.equal(canEscape(null), false)
})

test("关闭自动逃生时文案必须说明只能手动切回", () => {
  assert.equal(circuitText(baseStatus), "连续失败 5 次后自动切回直连")
  const manual = circuitText({ ...baseStatus, auto_escape: false })
  assert.match(manual, /已关闭自动逃生/)
  assert.match(manual, /只能手动切回/)
})

test("订阅来源均可选择，调用就绪状态不锁死开关", () => {
  assert.equal(canToggleSource(false, false), true)
  assert.equal(canToggleSource(false, false, { can_serve: false }), true)
  assert.equal(canToggleSource(false, false, { can_serve: true }), true)
  assert.equal(canToggleSource(true, false, { can_serve: false }), true)
  assert.equal(canToggleSource(true, true, { can_serve: true }), false)
})

test("工具展示名覆盖全部内置 Agent 并回退原始 id", () => {
  assert.equal(agentLabel("claude-code"), "Claude Code")
  assert.equal(agentLabel("zcode"), "ZCode")
  assert.equal(agentLabel("workbuddy"), "WorkBuddy")
  assert.equal(agentLabel("antigravity"), "Antigravity")
  assert.equal(agentLabel("dsh"), "DeepSeek Harness")
  assert.equal(agentLabel("qoder-cn"), "Qoder CN")
  assert.equal(agentLabel("unknown-custom"), "unknown-custom")
  assert.equal(agentLabel("unknown-agent"), "unknown-agent")
})

test("同一请求的多次尝试按 id 顺序标第 k/n 次，单次与跨重启的不标", async () => {
  const { attemptLabels } = await import("./gatewayPage.ts")
  const labels = attemptLabels([
    { id: 12, ts: 2_000, request_id: 7, request_uid: 42 },
    { id: 11, ts: 1_000, request_id: 7, request_uid: 42 },
    { id: 10, ts: 900, request_id: 7, request_uid: 43 },
    { id: 9, ts: 0, request_id: 5 },
    { id: 3, ts: 0, request_id: 5 },
    { id: 2, ts: 0, request_id: null },
  ])
  assert.equal(labels.get(11), "第 1/2 次")
  assert.equal(labels.get(12), "第 2/2 次")
  assert.equal(labels.has(10), false, "只有一次尝试不标")
  assert.equal(labels.has(9), false, "旧数据没有持久身份时不推测关联")
  assert.equal(labels.has(3), false, "旧数据没有持久身份时不推测关联")
})

test("直连模式不计入中转阻断计数且独立显示来源名", async () => {
  const { directWiredCount, isDirectWired, isRelayWired, relayWiredCount } = await import("./gatewayPage.ts")
  const mixed = {
    ...baseStatus,
    wiring: [
      { agent: "claude-code", wired: true, is_direct_wired: true, is_relay_wired: false, wiring_mode: "direct", direct_connection_name: "官方 Key", config_path: "~/.claude/settings.json", notice: null, reason: null },
      { agent: "codex", wired: true, is_direct_wired: false, is_relay_wired: true, wiring_mode: "relay", config_path: "~/.codex/config.toml", notice: null, reason: null },
    ],
  }
  assert.equal(isDirectWired(mixed.wiring[0]), true)
  assert.equal(isRelayWired(mixed.wiring[0]), false)
  assert.equal(relayWiredCount(mixed), 1)
  assert.equal(directWiredCount(mixed), 1)
  assert.equal(wiredCount(mixed), 1)
  assert.deepEqual(wiringLine(mixed.wiring[0]), { text: "直连 · 官方 Key", tone: "on" })
})
