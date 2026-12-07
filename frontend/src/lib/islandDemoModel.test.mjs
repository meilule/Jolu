import assert from "node:assert/strict"
import test from "node:test"
import { DEFAULT_ISLAND_LINKAGE } from "./api.ts"
import { capsulePresetPatch } from "./islandPresets.ts"
import {
  buildEnabledCapsuleScenes,
  buildSceneFeatureChips,
  buildSceneTutorialBeats,
  resolveSwitchSpotlight,
} from "./islandDemoModel.ts"

const BASE_SETTINGS = {
  dock_enabled: true,
  island_horizontal_dock_full: true,
  dnd: false,
}

test("默认全开配置会生成完整 5 幕动态演示（含独立圆球）", () => {
  const scenes = buildEnabledCapsuleScenes(BASE_SETTINGS, DEFAULT_ISLAND_LINKAGE)
  assert.deepEqual(
    scenes.map((s) => s.id),
    ["route", "warn", "dock", "theater", "orb"],
  )
  assert.deepEqual(
    scenes.map((s) => s.num),
    ["1", "2", "3", "4", "5"],
  )
  assert.equal(scenes[0].label, "路由流向")
  assert.equal(scenes[4].label, "独立圆球")
})

test("极简安静且关闭贴边与独立圆球时，演示自动收束为极简 Token 幕", () => {
  const minimalLinkage = {
    ...DEFAULT_ISLAND_LINKAGE,
    ...capsulePresetPatch("minimal"),
    bot_orb_enabled: false,
  }
  const scenes = buildEnabledCapsuleScenes(
    { dock_enabled: false, island_horizontal_dock_full: true, dnd: false },
    minimalLinkage,
  )
  assert.deepEqual(
    scenes.map((s) => s.id),
    ["route"],
  )
  assert.equal(scenes[0].label, "极简 Token")
  assert.equal(scenes[0].num, "1")
})

test("专注编码预设保留流向、预警、停靠与独立圆球，自动跳过已关闭的小剧场幕", () => {
  const focusLinkage = {
    ...DEFAULT_ISLAND_LINKAGE,
    ...capsulePresetPatch("focus"),
  }
  const scenes = buildEnabledCapsuleScenes(BASE_SETTINGS, focusLinkage)
  assert.deepEqual(
    scenes.map((s) => s.id),
    ["route", "warn", "dock", "orb"],
  )
  assert.deepEqual(
    scenes.map((s) => s.num),
    ["1", "2", "3", "4"],
  )
})

test("拨动每个核心开关都会精准切到对应演示幕与具体教程步骤", () => {
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "multi_tool_stack", value: true }),
    { state: "route", beatId: "stack", action: "multi_stack", badge: "已开启 · 多工具叠放", enabled: true },
  )
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "route_feedback", value: true }),
    { state: "route", beatId: "reroute", action: "reroute_flash", badge: "已开启 · 改道自动变形提示", enabled: true },
  )
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "quota_suggest_fallback", value: true }),
    { state: "warn", beatId: "fallback", action: "warn_fallback", badge: "已开启 · 预警推荐接替来源", enabled: true },
  )
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "quota_warn_percent", value: 75 }),
    { state: "warn", beatId: "alert", action: "warn_fallback", badge: "预警阈值已设为 75%", enabled: true },
  )
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "dock_enabled", value: false }),
    { state: "dock", beatId: "drag_to_edge", action: "dock_snap", badge: "已关闭 · 仅自由悬浮", enabled: false },
  )
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "automation_bubble", value: true }),
    { state: "dock", beatId: "automation", action: "automation_bubble", badge: "已开启 · 自动化等额度气泡", enabled: true },
  )
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "props_theater", value: true }),
    { state: "theater", beatId: "props", action: "props_coffee", badge: "已开启 · Bot 道具小剧场", enabled: true },
  )
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "milestone_confetti", value: true }),
    { state: "theater", beatId: "confetti", action: "confetti_burst", badge: "已开启 · 里程碑彩带", enabled: true },
  )
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "poke_reaction", value: true }),
    { state: "theater", beatId: "poke", action: "poke_demo", badge: "已开启 · 戳一戳眨眼反应", enabled: true },
  )
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "daily_recap", value: true }),
    { state: "theater", beatId: "recap", action: "daily_recap", badge: "已开启 · 今日回顾与成就", enabled: true },
  )
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "bot_orb_enabled", value: true }),
    { state: "orb", beatId: "pull_out", action: "orb_detach", badge: "已开启 · 拖出独立 Bot 圆球", enabled: true },
  )
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "bot_orb_enabled", value: false }),
    { state: "orb", beatId: "pull_out", action: "orb_recall", badge: "已关闭 · 自动召回圆球", enabled: false },
  )
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "bot_orb_sound", value: true }),
    { state: "orb", beatId: "pull_out", action: "orb_sound", badge: "已开启 · 圆球互动音效", enabled: true },
  )
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "bot_orb_touch_play", value: true }),
    { state: "orb", beatId: "touch_play", action: "orb_touch", badge: "已开启 · 摸头 / 翻滚彩蛋", enabled: true },
  )
  assert.deepEqual(
    resolveSwitchSpotlight({ key: "bot_orb_auto_hide", value: true }),
    { state: "orb", beatId: "edge_and_recall", action: "orb_auto_hide", badge: "已开启 · 靠边半隐防打扰", enabled: true },
  )
})

test("每个演示幕都提供完整的分步教学剧本，并如实反映对应开关的启停状态", () => {
  const orbBeatsOn = buildSceneTutorialBeats("orb", BASE_SETTINGS, DEFAULT_ISLAND_LINKAGE)
  assert.deepEqual(
    orbBeatsOn.map((b) => b.id),
    ["pull_out", "wheel_360", "touch_play", "edge_and_recall"],
  )
  assert.ok(orbBeatsOn.every((b) => b.active && b.gesture.length > 0 && b.detail.length > 0))

  const orbBeatsPartial = buildSceneTutorialBeats("orb", BASE_SETTINGS, {
    ...DEFAULT_ISLAND_LINKAGE,
    bot_orb_touch_play: false,
    bot_orb_auto_hide: false,
  })
  assert.equal(orbBeatsPartial.find((b) => b.id === "pull_out")?.active, true)
  assert.equal(orbBeatsPartial.find((b) => b.id === "wheel_360")?.active, true)
  assert.equal(orbBeatsPartial.find((b) => b.id === "touch_play")?.active, false)
  assert.equal(orbBeatsPartial.find((b) => b.id === "edge_and_recall")?.active, true)
  assert.match(orbBeatsPartial.find((b) => b.id === "edge_and_recall")?.detail ?? "", /磁吸回巢/)

  const routeBeats = buildSceneTutorialBeats("route", BASE_SETTINGS, DEFAULT_ISLAND_LINKAGE)
  assert.deepEqual(routeBeats.map((b) => b.id), ["stream", "stack", "reroute"])

  const theaterBeats = buildSceneTutorialBeats("theater", BASE_SETTINGS, DEFAULT_ISLAND_LINKAGE)
  assert.deepEqual(theaterBeats.map((b) => b.id), ["props", "confetti", "poke", "recap"])
})

test("当前场景的功能状态微标准确反映对应开关的启停", () => {
  const orbOffChips = buildSceneFeatureChips("orb", BASE_SETTINGS, {
    ...DEFAULT_ISLAND_LINKAGE,
    bot_orb_enabled: false,
    bot_orb_sound: true,
    bot_orb_touch_play: true,
    bot_orb_auto_hide: true,
  })
  assert.deepEqual(
    orbOffChips.map((c) => [c.label, c.on]),
    [
      ["拖出圆球", false],
      ["互动音效", false],
      ["触摸彩蛋", false],
      ["靠边半隐", false],
    ],
  )

  const orbPartialChips = buildSceneFeatureChips("orb", { ...BASE_SETTINGS, dnd: true }, {
    ...DEFAULT_ISLAND_LINKAGE,
    bot_orb_enabled: true,
    bot_orb_sound: true,
    bot_orb_touch_play: false,
    bot_orb_auto_hide: true,
  })
  assert.deepEqual(
    orbPartialChips.map((c) => [c.label, c.on]),
    [
      ["拖出圆球", true],
      ["免打扰静音", false],
      ["触摸彩蛋", false],
      ["靠边半隐", true],
    ],
  )
})

test("预警幕与贴边幕的分步剧本与功能微标随开关准确联动", () => {
  const warnBeats = buildSceneTutorialBeats("warn", BASE_SETTINGS, {
    ...DEFAULT_ISLAND_LINKAGE,
    quota_warn_percent: 85,
    quota_suggest_fallback: false,
  })
  assert.deepEqual(
    warnBeats.map((b) => [b.id, b.active]),
    [
      ["rising", true],
      ["alert", true],
      ["fallback", false],
    ],
  )
  const warnChips = buildSceneFeatureChips("warn", BASE_SETTINGS, {
    ...DEFAULT_ISLAND_LINKAGE,
    quota_warn_percent: 85,
    quota_suggest_fallback: false,
  })
  assert.ok(warnChips.some((c) => c.label.includes("85%") && c.on))
  assert.ok(warnChips.some((c) => c.label === "接替推荐" && !c.on))

  const dockBeatsDisabled = buildSceneTutorialBeats(
    "dock",
    { dock_enabled: false, island_horizontal_dock_full: false, dnd: false },
    { ...DEFAULT_ISLAND_LINKAGE, peer_flow: false, automation_bubble: true },
  )
  assert.deepEqual(
    dockBeatsDisabled.map((b) => [b.id, b.active]),
    [
      ["drag_to_edge", false],
      ["dock_state", false],
      ["automation", true],
    ],
  )
})
