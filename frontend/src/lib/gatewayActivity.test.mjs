import assert from "node:assert/strict"
import test from "node:test"
import {
  activityFromLog, countByRequest, dayKey, emptyActivity, filterGatewayWiredAgents, formatDuration,
  isGatewayActivityActive, modelPart, nextTickAt, onEnd, onStart, onTick,
  OK_HOLD_MS, rejectReason, REJECT_HOLD_MS, STALE_IN_FLIGHT_MS,
} from "./gatewayActivity.ts"

const T0 = new Date(2026, 10, 4, 12, 0, 0).getTime()
const start = (id, agent = "opencode", model = "codex/gpt-5-codex") => ({ request_id: id, ts: T0, agent, requested_model: model, source: model.split("/")[0] })
const end = (id, result = "ok", extra = {}) => ({
  request_id: id, ts: T0, agent: "opencode", requested_model: "codex/gpt-5-codex", source: result === "rejected" ? null : "codex",
  upstream_model: null, status_code: result === "ok" ? 200 : 429, result, duration_ms: 6000, ...extra,
})

test("开始与结束按 id 配对，沿用同一条显示", () => {
  let s = onStart(emptyActivity(T0), start(1), T0)
  assert.equal(s.shown.phase, "in")
  assert.equal(s.shown.model, "gpt-5-codex")
  s = onEnd(s, end(1), T0 + 6000)
  assert.equal(s.inFlight.length, 0)
  assert.equal(s.shown.phase, "ok")
  assert.equal(s.shown.startedAt, T0, "保留开始时刻")
  assert.equal(s.today.ok, 1)
  assert.equal(s.lastByAgent.opencode.source, "codex")
})

test("只收到结束事件时直接显示结果", () => {
  const s = onEnd(emptyActivity(T0), end(5, "rejected"), T0)
  assert.equal(s.shown.phase, "rejected")
  assert.equal(s.shown.source, null)
  assert.equal(s.today.rejected, 1)
})

test("结果停留到期后收起：成功 2.4 秒，被拒 4.8 秒", () => {
  let s = onEnd(emptyActivity(T0), end(1), T0)
  assert.equal(nextTickAt(s), T0 + OK_HOLD_MS)
  assert.equal(onTick(s, T0 + OK_HOLD_MS - 1).shown.phase, "ok")
  assert.equal(onTick(s, T0 + OK_HOLD_MS).shown, null)
  s = onEnd(emptyActivity(T0), end(2, "rejected"), T0)
  assert.equal(onTick(s, T0 + OK_HOLD_MS).shown.phase, "rejected")
  assert.equal(onTick(s, T0 + REJECT_HOLD_MS).shown, null)
})

test("只有开始没有结束的孤儿请求超过兜底时限后收回，长耗时推理（>2 分钟）期间不误判结束", () => {
  const s = onStart(emptyActivity(T0), start(1), T0)
  assert.equal(nextTickAt(s), T0 + STALE_IN_FLIGHT_MS)
  assert.equal(onTick(s, T0 + 180_000).shown.phase, "in", "3 分钟长推理/命令不得在 120 秒被提前掐断")
  assert.equal(onTick(s, T0 + STALE_IN_FLIGHT_MS - 1).shown.phase, "in")
  const done = onTick(s, T0 + STALE_IN_FLIGHT_MS)
  assert.equal(done.shown, null)
  assert.equal(done.inFlight.length, 0)
})

test("并发时显示最新开始的一条；结果停留结束后回到仍在进行的那条", () => {
  let s = onStart(emptyActivity(T0), start(1, "codex"), T0)
  s = onStart(s, start(2, "opencode"), T0 + 100)
  assert.equal(s.shown.requestId, 2)
  assert.equal(s.inFlight.length, 2)
  s = onEnd(s, { ...end(2), agent: "opencode" }, T0 + 1000)
  assert.equal(s.shown.requestId, 2)
  assert.equal(s.shown.phase, "ok")
  s = onTick(s, T0 + 1000 + OK_HOLD_MS)
  assert.equal(s.shown.requestId, 1, "回到进行中的请求")
  assert.equal(s.shown.phase, "in")
})

test("重复的开始事件不重复计入", () => {
  const s = onStart(emptyActivity(T0), start(1), T0)
  assert.equal(onStart(s, start(1), T0 + 10), s)
})

test("今日统计跨零点重新计数", () => {
  const late = new Date(2026, 10, 4, 23, 59, 59).getTime()
  let s = onEnd(emptyActivity(late), end(1), late)
  assert.equal(s.today.ok, 1)
  const next = late + 2000
  s = onTick(s, next)
  assert.equal(s.today.day, dayKey(next))
  assert.equal(s.today.ok, 0)
})

test("从流水恢复最近去向与今日统计；未知 Agent 不计入去向", () => {
  const rows = [
    { ts: T0 + 2, agent: "codex", requested_model: "zhipu/glm-4.6", source: "zhipu", upstream_model: "glm-4.6", status_code: 200, result: "ok", duration_ms: 800 },
    { ts: T0 + 1, agent: null, requested_model: "x/y", source: null, upstream_model: null, status_code: 404, result: "rejected", duration_ms: 2 },
    { ts: T0, agent: "codex", requested_model: "codex/gpt-5", source: "codex", upstream_model: null, status_code: 502, result: "failed", duration_ms: 1400 },
    { ts: T0 - 86_400_000, agent: "opencode", requested_model: "a/b", source: "a", upstream_model: null, status_code: 200, result: "ok", duration_ms: 10 },
  ]
  const s = activityFromLog(rows, T0 + 10)
  assert.deepEqual(s.today, { day: dayKey(T0), ok: 1, rejected: 1, failed: 1 })
  assert.equal(s.lastByAgent.codex.source, "zhipu", "按时间取最新一次")
  assert.equal(s.lastByAgent.codex.model, "glm-4.6")
  assert.equal(s.lastByAgent.opencode.ok, true)
  assert.equal(Object.keys(s.lastByAgent).length, 2)
})

test("被拒原因按状态码映射", () => {
  assert.equal(rejectReason(429, "rejected"), "冷却中")
  assert.equal(rejectReason(401, "rejected"), "凭据已失效")
  assert.equal(rejectReason(402, "rejected"), "额度已用尽")
  assert.equal(rejectReason(503, "rejected"), "已暂停")
  assert.equal(rejectReason(null, "failed"), "上游不可达")
  assert.equal(rejectReason(502, "failed"), "上游返回 502")
})

test("耗时与模型名格式", () => {
  assert.equal(formatDuration(800), "800ms")
  assert.equal(formatDuration(6000), "6.0s")
  assert.equal(formatDuration(null), "—")
  assert.equal(modelPart("codex/gpt-5", "codex"), "gpt-5")
  assert.equal(modelPart("gpt-5", null), "gpt-5")
})

test("合并快照：快照之后结束的实时请求补加到今日统计，去向取较新", async () => {
  const { mergeSnapshot } = await import("./gatewayActivity.ts")
  let live = onEnd(emptyActivity(T0), end(1), T0 + 50)
  const snapshot = {
    lastByAgent: { opencode: { source: "old", model: "m", ts: T0, ok: true, durationMs: 1, statusCode: 200 }, codex: { source: "zhipu", model: "glm", ts: T0, ok: true, durationMs: 1, statusCode: 200 } },
    today: { day: dayKey(T0), ok: 40, rejected: 2, failed: 1 },
  }
  const merged = mergeSnapshot(live, snapshot, { ok: 1, rejected: 0, failed: 0 })
  assert.deepEqual(merged.today, { day: dayKey(T0), ok: 41, rejected: 2, failed: 1 })
  assert.equal(merged.lastByAgent.opencode.source, "codex", "实时事件比快照新")
  assert.equal(merged.lastByAgent.codex.source, "zhipu", "快照补齐实时没有的 Agent")
  assert.equal(merged.shown.phase, "ok", "保留正在显示的结果")
})

test("在途记录带上被调用来源的连接 id；结束事件缺 id 时沿用开始事件的", () => {
  let s = onStart(emptyActivity(T0), { ...start(7), connection_id: "conn-b" }, T0)
  assert.equal(s.shown.connectionId, "conn-b")
  s = onEnd(s, end(7), T0 + 1000)
  assert.equal(s.shown.connectionId, "conn-b")
  const old = onStart(emptyActivity(T0), start(8), T0)
  assert.equal(old.shown.connectionId, null, "旧版后端不带 id")
})

test("失败转移的多次尝试按一次请求计，取最后一次结果（P4 审计 D1）", () => {
  let s = onEnd(emptyActivity(T0), end(7, "failed"), T0)
  assert.deepEqual([s.today.ok, s.today.failed], [0, 1])
  s = onEnd(s, end(7, "ok"), T0 + 10)
  assert.deepEqual([s.today.ok, s.today.rejected, s.today.failed], [1, 0, 0], "同一请求转移后成功：成功 1、失败 0")
  s = onEnd(s, end(8, "failed"), T0 + 20)
  assert.equal(s.today.failed, 1, "不同请求照常各计一次")
})

test("快照补加的实时事件同样按请求折叠", () => {
  const counted = countByRequest([
    { request_id: 1, result: "failed" }, { request_id: 1, result: "ok" }, { request_id: 2, result: "rejected" },
  ])
  assert.deepEqual(counted, { ok: 1, rejected: 1, failed: 0 })
})

test("今日经网关被截断时显示为下限，跨零点后清掉", async () => {
  const { mergeSnapshot, todayTotalText } = await import("./gatewayActivity.ts")
  let s = mergeSnapshot(emptyActivity(T0), { lastByAgent: {}, today: { day: dayKey(T0), ok: 3, rejected: 1, failed: 0 }, partial: true }, { ok: 0, rejected: 0, failed: 0 })
  assert.equal(todayTotalText(s), "≥4 次")
  s = onEnd(s, end(9), T0 + 1)
  assert.equal(todayTotalText(s), "≥5 次", "新到的结束事件不能把下限标记弄丢")
  s = onTick(s, T0 + 86_400_000)
  assert.equal(todayTotalText(s), "0 次")
})

test("R5.1：胶囊灵动岛 wiredAgents 剔除原生直连，保留 Relay 与 DirectBridge，且未开路由总开关但桥接运行时激活活动订阅", () => {
  assert.equal(isGatewayActivityActive({ mode: "observe", enabled: false, bridge_active: false }), false)
  assert.equal(isGatewayActivityActive({ mode: "observe", enabled: false, bridge_active: true }), true)
  assert.equal(isGatewayActivityActive({ mode: "relay", enabled: true, bridge_active: false }), true)

  const status = {
    mode: "observe",
    enabled: false,
    port: 18731,
    bridge_active: true,
    bridge_port: 18731,
    wiring: [
      {
        agent: "claude-code",
        wired: true,
        wiring_mode: "direct",
        is_direct_wired: true,
        is_native_direct: true,
        direct_transport: "native",
        direct_connection_id: "c-native",
      },
      {
        agent: "gemini",
        wired: false,
        drift: "credential_outdated",
        direct_connection_id: "c-native-2",
        direct_kind: "api",
      },
      {
        agent: "codex",
        wired: true,
        wiring_mode: "direct_bridge",
        is_direct_wired: true,
        is_direct_bridge: true,
        direct_transport: "bridge",
        direct_connection_id: "c-bridge",
        direct_caller_protocol: "openai_responses",
        direct_upstream_protocol: "openai",
      },
      {
        agent: "opencode",
        wired: true,
        wiring_mode: "relay",
        is_relay_wired: true,
      },
    ],
  }
  const activity = {
    lastByAgent: {
      codex: { source: "c-bridge", model: "gpt-5", ts: 200, ok: true, durationMs: 100, statusCode: 200 },
      opencode: { source: "zhipu", model: "glm-4.6", ts: 100, ok: true, durationMs: 120, statusCode: 200 },
    },
  }
  const list = filterGatewayWiredAgents(status, activity)
  assert.deepEqual(list.map((w) => w.agent), ["codex", "opencode"])
})

test("R5.1 边界：仅原生直连 / 仅 DirectBridge / 两者并存时的活动订阅与 wiredAgents 过滤", () => {
  const activity = { lastByAgent: {} }

  // 1. 仅原生直连（含已漂移的原生直连）：不激活网关活动订阅，且 wiredAgents 为空
  const nativeOnlyStatus = {
    mode: "observe",
    enabled: false,
    bridge_active: false,
    wiring: [
      { agent: "claude-code", wired: true, wiring_mode: "direct", is_direct_wired: true, is_native_direct: true, direct_transport: "native", direct_connection_id: "c1" },
      { agent: "codex", wired: false, drift: "changed", direct_connection_id: "c2", direct_kind: "api" },
    ],
  }
  assert.equal(isGatewayActivityActive(nativeOnlyStatus), false)
  assert.deepEqual(filterGatewayWiredAgents(nativeOnlyStatus, activity), [])

  // 2. 仅 DirectBridge：bridge_active=true 时激活订阅，wiredAgents 仅含 DirectBridge
  const bridgeOnlyStatus = {
    mode: "observe",
    enabled: false,
    bridge_active: true,
    bridge_port: 18731,
    wiring: [
      { agent: "codex", wired: true, wiring_mode: "direct_bridge", is_direct_wired: true, is_direct_bridge: true, direct_transport: "bridge", direct_caller_protocol: "openai_responses", direct_upstream_protocol: "openai", direct_connection_id: "c-b" },
    ],
  }
  assert.equal(isGatewayActivityActive(bridgeOnlyStatus), true)
  assert.deepEqual(filterGatewayWiredAgents(bridgeOnlyStatus, activity).map((w) => w.agent), ["codex"])

  // 3. 原生直连 + DirectBridge 并存：仅 DirectBridge 进入 wiredAgents
  const mixedStatus = {
    mode: "observe",
    enabled: false,
    bridge_active: true,
    bridge_port: 18731,
    wiring: [...nativeOnlyStatus.wiring, ...bridgeOnlyStatus.wiring],
  }
  assert.equal(isGatewayActivityActive(mixedStatus), true)
  assert.deepEqual(filterGatewayWiredAgents(mixedStatus, activity).map((w) => w.agent), ["codex"])
})
