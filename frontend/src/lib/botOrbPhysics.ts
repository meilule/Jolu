/**
 * 独立 Bot 圆球纯物理引擎、拉丝拔出判定与桌宠微互动检测（I-24 / I-25）。
 *
 * 与 UI / Tauri 彻底解耦，所有物理与手势阈值均由单元测试保护。
 */

export const PULL_OUT_START_PX = 14
export const PULL_OUT_SNAP_PX = 36
export const PULL_OUT_DAMPING = 0.35
/** 拖回主胶囊附近时提前预扩展主胶囊左槽的触发半径（逻辑像素） */
export const APPROACH_EXPAND_PX = 128
export const MAGNET_RECALL_PX = 60

export const ORB_RADIUS = 34
export const ORB_GRAVITY = 1800
export const ORB_BOUNCE = 0.52
export const ORB_FRICTION_FLOOR = 0.88
export const ORB_AIR_DRAG = 0.994
export const ORB_SETTLE_SPEED = 24
export const EDGE_PEEK_THRESHOLD = 22

export interface Point2D {
  x: number
  y: number
}

export interface WorkAreaRect {
  x: number
  y: number
  width: number
  height: number
}

export interface PullOutEvaluation {
  phase: "idle" | "stretching" | "snapped"
  dist: number
  rubberX: number
  rubberY: number
  progress: number
}

/**
 * 评估主胶囊 Bot 脸部拖拽位移：
 * - `< 14px`：保持原位（不与单击戳一戳 / 原位长按冲突）
 * - `14 ~ 36px`：橡皮筋 0.35× 阻尼拉丝跟随
 * - `>= 36px`：临界断离，弹出独立 Bot 圆球
 */
export function evaluatePullOut(dx: number, dy: number, snapPx = PULL_OUT_SNAP_PX): PullOutEvaluation {
  const effectiveSnap = Math.max(PULL_OUT_START_PX + 4, snapPx)
  const dist = Math.hypot(dx, dy)
  if (dist < PULL_OUT_START_PX) {
    return { phase: "idle", dist, rubberX: 0, rubberY: 0, progress: 0 }
  }
  if (dist >= effectiveSnap) {
    return {
      phase: "snapped",
      dist,
      rubberX: dx * PULL_OUT_DAMPING,
      rubberY: dy * PULL_OUT_DAMPING,
      progress: 1,
    }
  }
  const progress = Math.min(1, Math.max(0, (dist - PULL_OUT_START_PX) / (effectiveSnap - PULL_OUT_START_PX)))
  return {
    phase: "stretching",
    dist,
    rubberX: dx * PULL_OUT_DAMPING,
    rubberY: dy * PULL_OUT_DAMPING,
    progress,
  }
}

/** 判断圆球中心是否进入主胶囊附近的预扩展感应区（128px 内主胶囊提前伸展开左槽迎接归巢）。 */
export function isWithinApproachZone(orbCenter: Point2D, ownerCenter: Point2D | null | undefined): boolean {
  if (!ownerCenter) return false
  return Math.hypot(orbCenter.x - ownerCenter.x, orbCenter.y - ownerCenter.y) < APPROACH_EXPAND_PX
}

/** 判断圆球中心是否进入主胶囊左槽的磁吸捕获区（默认 60px，可在圆球工坊调节）。 */
export function isWithinRecallMagnet(
  orbCenter: Point2D,
  ownerCenter: Point2D | null | undefined,
  magnetPx = MAGNET_RECALL_PX,
): boolean {
  if (!ownerCenter) return false
  return Math.hypot(orbCenter.x - ownerCenter.x, orbCenter.y - ownerCenter.y) < magnetPx
}

/** 将自由悬浮的圆球中心夹在显示器工作区内，并返回是否紧贴左右屏边（用于侧边探头）。 */
export function clampOrbToWorkArea(
  center: Point2D,
  workArea: WorkAreaRect,
): { x: number; y: number; edgePeek: OrbEdgePeek } {
  const minX = workArea.x + ORB_RADIUS
  const maxX = Math.max(minX, workArea.x + workArea.width - ORB_RADIUS)
  const minY = workArea.y + ORB_RADIUS
  const maxY = Math.max(minY, workArea.y + workArea.height - ORB_RADIUS)
  const x = Math.min(Math.max(center.x, minX), maxX)
  const y = Math.min(Math.max(center.y, minY), maxY)
  const edgePeek: OrbEdgePeek =
    x - minX <= EDGE_PEEK_THRESHOLD
      ? "left"
      : maxX - x <= EDGE_PEEK_THRESHOLD
        ? "right"
        : null
  return { x, y, edgePeek }
}

export interface OrbPhysicsState {
  /** 圆球中心 X（逻辑像素） */
  x: number
  /** 圆球中心 Y（逻辑像素） */
  y: number
  /** 水平速度（px/s） */
  vx: number
  /** 垂直速度（px/s） */
  vy: number
}

export type OrbImpact = "floor" | "ceiling" | "left" | "right" | null
export type OrbEdgePeek = "left" | "right" | null

export interface OrbPhysicsStepResult {
  state: OrbPhysicsState
  impact: OrbImpact
  settled: boolean
  perched: boolean
  edgePeek: OrbEdgePeek
}

/**
 * 单步推进重力抛投与边界反弹物理（固定步长保护，避免切后台大 dt 穿墙）。
 */
export function stepOrbPhysics(
  prev: OrbPhysicsState,
  workArea: WorkAreaRect,
  rawDtSec: number,
): OrbPhysicsStepResult {
  const dt = Math.min(Math.max(rawDtSec, 0.001), 0.05)
  const minX = workArea.x + ORB_RADIUS
  const maxX = Math.max(minX, workArea.x + workArea.width - ORB_RADIUS)
  const minY = workArea.y + ORB_RADIUS
  const maxY = Math.max(minY, workArea.y + workArea.height - ORB_RADIUS)

  let vx = prev.vx * ORB_AIR_DRAG
  let vy = prev.vy + ORB_GRAVITY * dt
  let x = prev.x + vx * dt
  let y = prev.y + vy * dt
  let impact: OrbImpact = null

  if (x <= minX) {
    x = minX
    if (vx < -40) impact = "left"
    vx = Math.abs(vx) * ORB_BOUNCE
  } else if (x >= maxX) {
    x = maxX
    if (vx > 40) impact = "right"
    vx = -Math.abs(vx) * ORB_BOUNCE
  }

  if (y <= minY) {
    y = minY
    if (vy < -40) impact = "ceiling"
    vy = Math.abs(vy) * ORB_BOUNCE
  } else if (y >= maxY) {
    y = maxY
    if (vy > 45) {
      impact = "floor"
      vy = -Math.abs(vy) * ORB_BOUNCE
    } else {
      vy = 0
    }
    vx *= ORB_FRICTION_FLOOR
  }

  const perched = Math.abs(y - maxY) <= 1.5 && Math.abs(vy) < ORB_SETTLE_SPEED
  const settled = perched && Math.abs(vx) < ORB_SETTLE_SPEED
  if (settled) {
    vx = 0
    vy = 0
    y = maxY
  }

  const edgePeek: OrbEdgePeek =
    x - minX <= EDGE_PEEK_THRESHOLD
      ? "left"
      : maxX - x <= EDGE_PEEK_THRESHOLD
        ? "right"
        : null

  return {
    state: { x, y, vx, vy },
    impact,
    settled,
    perched,
    edgePeek,
  }
}

export interface ShakeDetector {
  /** 推入拖动时的 X 坐标与时间戳（ms）；在 1 秒内左右换向 ≥ 4 次时返回 true */
  push(x: number, nowMs: number): boolean
  reset(): void
}

/**
 * 摇晕彩蛋检测器（I-25）：1 秒内横向换向 ≥ 4 次（每次有效摆幅 ≥ 18px）触发晕眩。
 */
export function createShakeDetector(minSwingPx = 18, windowMs = 1000, neededReversals = 4): ShakeDetector {
  let anchorX: number | null = null
  let dir = 0
  let reversals: number[] = []

  return {
    push(x: number, nowMs: number) {
      if (anchorX === null) {
        anchorX = x
        return false
      }
      const delta = x - anchorX
      if (Math.abs(delta) < minSwingPx) return false
      const nextDir = delta > 0 ? 1 : -1
      anchorX = x
      if (dir !== 0 && nextDir !== dir) {
        reversals = [...reversals.filter((t) => nowMs - t <= windowMs), nowMs]
        dir = nextDir
        if (reversals.length >= neededReversals) {
          reversals = []
          return true
        }
        return false
      }
      dir = nextDir
      return false
    },
    reset() {
      anchorX = null
      dir = 0
      reversals = []
    },
  }
}
