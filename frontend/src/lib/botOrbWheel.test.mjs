import assert from "node:assert/strict"
import test from "node:test"
import {
  ORB_STAGE_SIZE,
  WHEEL_DECKS,
  buildOrbWheelDecks,
  computeNextSpinAngle,
  computeOrbHitRects,
  cycleDeckIndex,
  pickRadialSlot,
  radialSlotPosition,
} from "./botOrbWheel.ts"

test("I-26 三套技能盘结构完整：每套 6 槽位，AI 效能盘保留 5 项高频效率动作 + 召回", () => {
  const decks = buildOrbWheelDecks({ relayRunning: true, napping: false, noiseOn: false })
  assert.equal(decks.length, 3)
  assert.deepEqual(decks.map((d) => d.id), ["ai", "pet", "life"])
  for (const deck of decks) {
    assert.equal(deck.slots.length, 6, `${deck.id} 盘应固定 6 个扇区槽位`)
  }
  assert.deepEqual(
    decks[0].slots.map((s) => s.id),
    ["checkin", "refresh", "toggle_relay", "open_session", "new_automation", "recall_orb"],
  )
  assert.equal(decks[0].slots[2].label, "停止中转")
  assert.equal(WHEEL_DECKS.length, 3)
})

test("I-26 360° 环形排布与盲操滑选扇区命中：死区不误触，6 个方位精准命中对应槽位", () => {
  const decks = buildOrbWheelDecks({ relayRunning: false, napping: false, noiseOn: false })
  const slots = decks[0].slots
  const center = ORB_STAGE_SIZE / 2

  // 中心死区内返回 null（松手原地取消）
  assert.equal(pickRadialSlot(center, center, slots), null)
  assert.equal(pickRadialSlot(center + 10, center - 10, slots), null)

  // 每个槽位的中心坐标反查必须精确命中自身
  for (let i = 0; i < slots.length; i += 1) {
    const pos = radialSlotPosition(i, slots.length)
    assert.equal(pickRadialSlot(pos.x, pos.y, slots), slots[i].id, `槽位 ${i} (${slots[i].id}) 应精准命中`)
  }
})

test("I-26 滚轮切盘循环包裹，正负方向都稳定切换", () => {
  assert.equal(cycleDeckIndex(0, 1, 3), 1)
  assert.equal(cycleDeckIndex(2, 1, 3), 0)
  assert.equal(cycleDeckIndex(0, -1, 3), 2)
})

test("I-26 单舞台零改窗 HitRect：收起态仅命中中心 68px 圆，轮盘/工具态命中 286px 圆", () => {
  const idleRects = computeOrbHitRects("idle")
  assert.equal(idleRects.length, 1)
  assert.equal(idleRects[0].width, 76)
  assert.equal(idleRects[0].height, 76)
  assert.deepEqual(idleRects[0].radii, [38, 38, 38, 38])

  const wheelRects = computeOrbHitRects("wheel")
  assert.equal(wheelRects.length, 1)
  assert.equal(wheelRects[0].width, 286)
  assert.equal(wheelRects[0].height, 286)
  assert.deepEqual(wheelRects[0].radii, [143, 143, 143, 143])
})

test("I-26 吃啥转盘连续旋转角度始终精确对齐正上方 12 点指针且不倒转", () => {
  for (const total of [4, 6, 8, 10]) {
    const sector = 360 / total
    let angle = 0
    for (const target of [2, 1, total - 1, 0, Math.min(total - 1, 3)]) {
      const next = computeNextSpinAngle(angle, target, total, 3)
      assert.ok(next - angle >= 1080, `总项数 ${total} 每次旋转应至少转 3 圈`)
      const pointerOffset = (((next + target * sector) % 360) + 360) % 360
      assert.ok(
        Math.abs(pointerOffset) < 1e-6 || Math.abs(pointerOffset - 360) < 1e-6,
        `总项数 ${total} 选中第 ${target} 项时应停在正上方 0°，实际偏移 ${pointerOffset}`,
      )
      angle = next
    }
  }
})
