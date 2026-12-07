import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { dirname, resolve } from "node:path"
import test from "node:test"
import { fileURLToPath } from "node:url"
import {
  APPROACH_EXPAND_PX,
  EDGE_PEEK_THRESHOLD,
  MAGNET_RECALL_PX,
  ORB_RADIUS,
  PULL_OUT_SNAP_PX,
  PULL_OUT_START_PX,
  clampOrbToWorkArea,
  createShakeDetector,
  evaluatePullOut,
  isWithinApproachZone,
  isWithinRecallMagnet,
  stepOrbPhysics,
} from "./botOrbPhysics.ts"
import { DEFAULT_ISLAND_LINKAGE, resolveIslandLinkage } from "./api.ts"
import { capsuleDefaultLinkagePatch } from "./islandPresets.ts"

const __dirname = dirname(fileURLToPath(import.meta.url))
const capabilityJson = JSON.parse(
  readFileSync(resolve(__dirname, "../../../backend/capabilities/default.json"), "utf8"),
)

test("Tauri 2 ACL 与透明窗口护栏：default.json 授权 bot-orb，main.tsx 首帧标记透明类", () => {
  assert.ok(
    Array.isArray(capabilityJson.windows) && capabilityJson.windows.includes("bot-orb"),
    "backend/capabilities/default.json 必须包含 bot-orb，否则独立圆球窗口的所有 IPC 会被 Tauri 2 静默拦截",
  )
  const mainSrc = readFileSync(resolve(__dirname, "../main.tsx"), "utf8")
  assert.match(mainSrc, /"bot-orb"/, "main.tsx 首帧必须把 bot-orb 标为 island-window 以启用透明背景")
  const capsuleSrc = readFileSync(resolve(__dirname, "../views/capsule/CapsuleWindow.tsx"), "utf8")
  assert.match(capsuleSrc, /pullingOrb\b/, "拔出拉丝期间必须保持 interactive=true，防止 pointer.rs 切回穿透中断拖拽")
  assert.doesNotMatch(capsuleSrc, /QuickActionWheel/, "主胶囊已移除长按快捷横条，避免妨碍拖出独立 Bot 圆球")
  const rustCmdSrc = readFileSync(resolve(__dirname, "../../../backend/src/commands/island_window.rs"), "utf8")
  assert.match(rustCmdSrc, /pub\(crate\)\s+async\s+fn\s+bot_orb_detach\b/, "Windows WebView2 下创建窗口的命令必须是 async fn，禁止同步命令死锁主线程")
  assert.match(rustCmdSrc, /pub\(crate\)\s+async\s+fn\s+bot_orb_recall\b/, "bot_orb_recall 应保持 async fn")
})

test("自由悬浮夹紧工作区：拖到任意位置稳稳悬浮，越界夹回屏内并识别左右探头边", () => {
  assert.deepEqual(clampOrbToWorkArea({ x: 800, y: 420 }, WORK_AREA), { x: 800, y: 420, edgePeek: null })
  assert.deepEqual(clampOrbToWorkArea({ x: -20, y: 300 }, WORK_AREA), { x: ORB_RADIUS, y: 300, edgePeek: "left" })
  assert.deepEqual(clampOrbToWorkArea({ x: 1960, y: 1200 }, WORK_AREA), {
    x: 1920 - ORB_RADIUS,
    y: 1040 - ORB_RADIUS,
    edgePeek: "right",
  })
})

const WORK_AREA = { x: 0, y: 0, width: 1920, height: 1040 }

test("I-24 拔出拉丝阈值：14px 前保持原位，14~36px 0.35x 橡皮筋阻尼，>=36px 触发断离", () => {
  const idle = evaluatePullOut(6, 8)
  assert.equal(idle.phase, "idle")
  assert.equal(idle.progress, 0)

  const stretch = evaluatePullOut(0, 25)
  assert.equal(stretch.phase, "stretching")
  assert.ok(stretch.rubberY > 0 && stretch.rubberY < 25, "阻尼位移应小于实际鼠标位移")
  assert.ok(Math.abs(stretch.rubberY - 25 * 0.35) < 0.01)
  assert.ok(stretch.progress > 0 && stretch.progress < 1)

  const snapped = evaluatePullOut(0, PULL_OUT_SNAP_PX)
  assert.equal(snapped.phase, "snapped")
  assert.equal(snapped.progress, 1)
  assert.ok(PULL_OUT_START_PX < PULL_OUT_SNAP_PX)
})

test("I-24 靠近预扩展与磁吸回巢两级距离：128px 内触发预扩展，60px 内触发松手回巢", () => {
  assert.ok(APPROACH_EXPAND_PX > MAGNET_RECALL_PX, "预扩展半径必须大于磁吸捕获半径")
  // 90px：已进入预扩展圈（主胶囊提前张开左槽），但尚未进入 60px 磁吸捕获圈
  assert.equal(isWithinApproachZone({ x: 590, y: 120 }, { x: 500, y: 120 }), true)
  assert.equal(isWithinRecallMagnet({ x: 590, y: 120 }, { x: 500, y: 120 }), false)
  // 42px：同时命中预扩展与 60px 磁吸回巢
  assert.equal(isWithinApproachZone({ x: 530, y: 150 }, { x: 500, y: 120 }), true)
  assert.equal(isWithinRecallMagnet({ x: 530, y: 150 }, { x: 500, y: 120 }), true)
  // 越界或无主岛坐标均为 false
  assert.equal(isWithinApproachZone({ x: 500 + APPROACH_EXPAND_PX, y: 120 }, { x: 500, y: 120 }), false)
  assert.equal(isWithinApproachZone({ x: 500, y: 120 }, null), false)
  assert.equal(isWithinRecallMagnet({ x: 500 + MAGNET_RECALL_PX, y: 120 }, { x: 500, y: 120 }), false)
  assert.equal(isWithinRecallMagnet({ x: 500, y: 120 }, null), false)
})

test("I-25 重力抛投与触底弹跳：撞击任务栏顶边按 0.52 反弹并最终停稳栖息", () => {
  let state = { x: 600, y: 1040 - ORB_RADIUS - 2, vx: 120, vy: 500 }
  const first = stepOrbPhysics(state, WORK_AREA, 0.016)
  assert.equal(first.impact, "floor")
  assert.equal(first.state.y, 1040 - ORB_RADIUS)
  assert.ok(first.state.vy < 0, "触底后垂直速度必须反向弹起")
  assert.ok(Math.abs(first.state.vy) < 500, "反弹速度应受 0.52 阻尼衰减")

  // 连续步进直到自然停稳
  state = first.state
  let settled = false
  for (let i = 0; i < 400; i += 1) {
    const step = stepOrbPhysics(state, WORK_AREA, 0.016)
    state = step.state
    if (step.settled) {
      settled = true
      assert.equal(step.perched, true)
      assert.equal(state.y, 1040 - ORB_RADIUS)
      break
    }
  }
  assert.equal(settled, true, "圆球在摩擦与反弹衰减后必须停稳并停止 rAF")
})

test("I-25 左右撞墙反弹与侧边探头判定", () => {
  const hitRight = stepOrbPhysics(
    { x: 1920 - ORB_RADIUS - 1, y: 400, vx: 400, vy: 0 },
    WORK_AREA,
    0.016,
  )
  assert.equal(hitRight.impact, "right")
  assert.ok(hitRight.state.vx < 0)

  const nearLeft = stepOrbPhysics(
    { x: ORB_RADIUS + EDGE_PEEK_THRESHOLD - 6, y: 420, vx: 0, vy: 0 },
    WORK_AREA,
    0.016,
  )
  assert.equal(nearLeft.edgePeek, "left")
})

test("I-25 摇晕彩蛋检测：1 秒内左右换向 >= 4 次触发 dizzy，单向拖动不误触", () => {
  const det = createShakeDetector()
  // 单向匀速右移不应触发
  assert.equal(det.push(100, 0), false)
  assert.equal(det.push(140, 100), false)
  assert.equal(det.push(180, 200), false)
  assert.equal(det.push(220, 300), false)

  // 快速来回摇晃 4 次换向触发
  det.reset()
  assert.equal(det.push(100, 1000), false)
  assert.equal(det.push(140, 1100), false) // +
  assert.equal(det.push(100, 1200), false) // rev 1
  assert.equal(det.push(145, 1300), false) // rev 2
  assert.equal(det.push(95, 1400), false)  // rev 3
  assert.equal(det.push(150, 1500), true)  // rev 4 -> dizzy!
})

test("独立 Bot 圆球 4 个核心开关默认值与跨窗口接线护栏", () => {
  // 默认全部开启，旧配置缺省字段自动补齐为 true
  assert.equal(DEFAULT_ISLAND_LINKAGE.bot_orb_enabled, true)
  assert.equal(DEFAULT_ISLAND_LINKAGE.bot_orb_sound, true)
  assert.equal(DEFAULT_ISLAND_LINKAGE.bot_orb_touch_play, true)
  assert.equal(DEFAULT_ISLAND_LINKAGE.bot_orb_auto_hide, true)

  const resolvedDefault = resolveIslandLinkage({})
  assert.equal(resolvedDefault.bot_orb_enabled, true)
  assert.equal(resolvedDefault.bot_orb_sound, true)
  assert.equal(resolvedDefault.bot_orb_touch_play, true)
  assert.equal(resolvedDefault.bot_orb_auto_hide, true)

  const resolvedOff = resolveIslandLinkage({
    bot_orb_enabled: false,
    bot_orb_sound: false,
    bot_orb_touch_play: false,
    bot_orb_auto_hide: false,
  })
  assert.equal(resolvedOff.bot_orb_enabled, false)
  assert.equal(resolvedOff.bot_orb_sound, false)
  assert.equal(resolvedOff.bot_orb_touch_play, false)
  assert.equal(resolvedOff.bot_orb_auto_hide, false)

  const resetPatch = capsuleDefaultLinkagePatch()
  assert.equal(resetPatch.bot_orb_enabled, true)
  assert.equal(resetPatch.bot_orb_sound, true)
  assert.equal(resetPatch.bot_orb_touch_play, true)
  assert.equal(resetPatch.bot_orb_auto_hide, true)

  // 前后端关键接线护栏
  const rustCmdSrc = readFileSync(resolve(__dirname, "../../../backend/src/commands/island_window.rs"), "utf8")
  assert.match(rustCmdSrc, /bot_orb_enabled/, "Rust 命令层必须校验 bot_orb_enabled 并在关闭时自动召回圆球")

  const capsuleSrc = readFileSync(resolve(__dirname, "../views/capsule/CapsuleWindow.tsx"), "utf8")
  assert.match(capsuleSrc, /bot_orb_enabled/, "主胶囊必须受 bot_orb_enabled 总开关控制")
  assert.match(capsuleSrc, /bot_orb_sound/, "主胶囊拔出/召回音效必须受 bot_orb_sound 控制")

  const orbSrc = readFileSync(resolve(__dirname, "../views/capsule/BotOrbWindow.tsx"), "utf8")
  assert.match(orbSrc, /bot_orb_sound/, "独立圆球音效必须受 bot_orb_sound 控制")
  assert.match(orbSrc, /bot_orb_touch_play/, "独立圆球摸头/摇晕/连戳彩蛋必须受 bot_orb_touch_play 控制")
  assert.match(orbSrc, /bot_orb_auto_hide/, "独立圆球靠边半隐与全屏防打扰必须受 bot_orb_auto_hide 控制")

  const menuSrc = readFileSync(resolve(__dirname, "../views/ContextMenuWindow.tsx"), "utf8")
  assert.match(menuSrc, /bot_orb_enabled/, "右键菜单放出圆球入口必须受 bot_orb_enabled 控制")

  const islandViewSrc = readFileSync(resolve(__dirname, "../views/IslandView.tsx"), "utf8")
  const capsuleStudioSrc = readFileSync(resolve(__dirname, "../views/island/CapsuleStudioView.tsx"), "utf8")
  const settingsSrc = readFileSync(resolve(__dirname, "../views/island/CapsuleStudioTabs.tsx"), "utf8")
  assert.match(islandViewSrc, /CapsuleStudioView/, "灵动岛设置页必须挂载胶囊工作台子视图")
  assert.match(capsuleStudioSrc, /CapsuleFlowTab/, "胶囊工作台必须挂载流向与互动页签")
  assert.match(settingsSrc, /bot_orb_enabled/, "灵动岛设置页必须暴露 bot_orb_enabled 开关")
  assert.match(settingsSrc, /bot_orb_sound/, "灵动岛设置页必须暴露 bot_orb_sound 开关")
  assert.match(settingsSrc, /bot_orb_touch_play/, "灵动岛设置页必须暴露 bot_orb_touch_play 开关")
  assert.match(settingsSrc, /bot_orb_auto_hide/, "灵动岛设置页必须暴露 bot_orb_auto_hide 开关")
})
