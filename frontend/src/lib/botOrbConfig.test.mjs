import assert from "node:assert/strict"
import test from "node:test"
import {
  applyOrbPhysicsPreset,
  createDefaultBotOrbConfig,
  moveBotOrbSlot,
  normalizeBotOrbConfig,
  resetBotOrbDeck,
  updateBotOrbSlot,
} from "./botOrbConfig.ts"
import { buildOrbWheelDecks, DEFAULT_DECK_SKILL_IDS } from "./botOrbWheel.ts"

test("I-28 默认圆球配置与非法值归一化安全兜底", () => {
  const def = createDefaultBotOrbConfig()
  assert.equal(def.diameter, 68)
  assert.equal(def.accessory, "none")
  assert.equal(def.breathPattern, "4-7-8")
  assert.equal(def.physicsPreset, "standard")
  assert.equal(def.pullThresholdPx, 36)
  assert.equal(def.recallRadiusPx, 60)
  assert.equal(def.wheelHoldMs, 260)
  assert.deepEqual(def.timerPresets, [5, 15, 25, 45])
  assert.equal(def.defaultTimerMinutes, 25)

  const sanitized = normalizeBotOrbConfig({
    diameter: 999,
    accessory: "unknown",
    foodOptions: ["只一项"],
    timerPresets: [0, 500, 15, 10, 15],
    defaultTimerMinutes: 99,
    pullThresholdPx: 5,
    recallRadiusPx: 999,
    wheelHoldMs: 123,
  })
  assert.equal(sanitized.diameter, 68)
  assert.equal(sanitized.accessory, "none")
  assert.equal(sanitized.foodOptions.length, 8)
  assert.deepEqual(sanitized.timerPresets, [10, 15])
  assert.equal(sanitized.defaultTimerMinutes, 10)
  assert.equal(sanitized.pullThresholdPx, 20)
  assert.equal(sanitized.recallRadiusPx, 96)
  assert.equal(sanitized.wheelHoldMs, 260)
})

test("I-28 轮盘槽位移动、替换、禁用与重置盘面均正确生效", () => {
  let cfg = createDefaultBotOrbConfig()
  const origFirst = cfg.decks.pet[0].skillId
  const origSecond = cfg.decks.pet[1].skillId

  cfg = moveBotOrbSlot(cfg, "pet", 0, 1)
  assert.equal(cfg.decks.pet[0].skillId, origSecond)
  assert.equal(cfg.decks.pet[1].skillId, origFirst)

  cfg = updateBotOrbSlot(cfg, "pet", 0, { skillId: "mirror", enabled: false })
  assert.equal(cfg.decks.pet[0].skillId, "mirror")
  assert.equal(cfg.decks.pet[0].enabled, false)

  const built = buildOrbWheelDecks(
    { relayRunning: false, napping: false, noiseOn: false },
    cfg.decks,
  )
  const petDeck = built.find((d) => d.id === "pet")
  assert.ok(petDeck)
  assert.equal(petDeck.slots.length, 5, "禁用 1 个槽位后应输出其余 5 个可用槽位")
  assert.equal(petDeck.slots.some((s) => s.id === "mirror"), false)

  cfg = resetBotOrbDeck(cfg, "pet")
  assert.deepEqual(
    cfg.decks.pet.map((s) => s.skillId),
    [...DEFAULT_DECK_SKILL_IDS.pet],
  )
  assert.equal(cfg.decks.pet.every((s) => s.enabled), true)
})

test("I-28 手感预设正确映射到拉出与吸回阈值", () => {
  assert.deepEqual(applyOrbPhysicsPreset("sensitive"), {
    physicsPreset: "sensitive",
    pullThresholdPx: 26,
    recallRadiusPx: 76,
  })
  assert.deepEqual(applyOrbPhysicsPreset("steady"), {
    physicsPreset: "steady",
    pullThresholdPx: 48,
    recallRadiusPx: 48,
  })
})
