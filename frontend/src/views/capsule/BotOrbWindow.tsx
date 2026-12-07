import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { translateDynamic, useI18n } from "@/i18n"
import { MotionProvider, m, SPRING } from "@/motion"
import { Bot, type BotRing } from "@/components/island/Bot"
import { OrbRadialWheel } from "@/components/island/OrbRadialWheel"
import {
  ORB_ACCESSORIES,
  OrbAccessoryOverlay,
  OrbBreathOverlay,
  OrbConfettiBurst,
  OrbFoodSpinnerOverlay,
  OrbMirrorOverlay,
  OrbQuickNoteOverlay,
  OrbRingTimerPicker,
  nextOrbAccessory,
} from "@/components/island/OrbUtilities"
import { useBotOrbConfig } from "@/hooks/useBotOrbConfig"
import { useIslandWindowModel } from "@/hooks/useIslandWindowModel"
import { api, isTauri, listenEvent, type BotOrbStageInfoDto } from "@/lib/api"
import { EVENTS } from "@/lib/events"
import { createWhiteNoiseEngine, playOrbChimeSound, playOrbPopSound, playOrbRecallSound } from "@/lib/botOrbAudio"
import {
  ORB_RADIUS,
  clampOrbToWorkArea,
  createShakeDetector,
  isWithinApproachZone,
  isWithinRecallMagnet,
  type OrbEdgePeek,
  type Point2D,
  type WorkAreaRect,
} from "@/lib/botOrbPhysics"
import {
  ORB_CENTER,
  ORB_STAGE_SIZE,
  buildOrbWheelDecks,
  computeOrbHitRects,
  cycleDeckIndex,
  pickRadialSlot,
  type OrbHitMode,
  type OrbSkillId,
} from "@/lib/botOrbWheel"
import { checkinApi } from "@/lib/checkinApi"
import { CHECKIN_EDITIONS } from "@/lib/dailyCheckin"
import { gatewayApi } from "@/lib/gatewayApi"
import { windowRingColor } from "@/lib/providers/registry"
import { quotaRings } from "@/lib/quotaRings"
import { LiveCountsContext } from "@/lib/liveCounts"
import type { BotExpr, BotProp } from "@/lib/botExpression"
import { cn } from "@/lib/utils"
import "@/components/island/capsule.css"

const NOTE_STORAGE_KEY = "jolu.botOrb.quickNote.v1"
const PREVIEW_SANDBOX_W = 760
const PREVIEW_SANDBOX_H = 480
const PREVIEW_OWNER_CENTER: Point2D = { x: PREVIEW_SANDBOX_W / 2, y: 42 }

type ActiveUtility = null | "breath" | "food" | "mirror" | "timer" | "note"

function readStoredNote(): string {
  try {
    return window.localStorage.getItem(NOTE_STORAGE_KEY) ?? ""
  } catch {
    return ""
  }
}

function formatTimerClock(seconds: number): string {
  const m = Math.floor(seconds / 60)
  const s = seconds % 60
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`
}

/**
 * 独立 Bot 圆球舞台窗口（I-24 + I-25 + I-26 第一波完整版）：
 * - 桌面端运行在 300×300 固定透明置顶窗（`?window=bot-orb`），通过圆形 HitRect 精确穿透；
 * - 浏览器预览模式自动提供 760×480 桌面沙盒，可完整体验抛投弹跳、磁吸回巢、摸头摇晕与三盘 360° 轮盘。
 */
export function BotOrbWindow() {
  const { t, locale } = useI18n()
  const [dragging, setDragging] = useState(false)
  const model = useIslandWindowModel({ capsule: true, mode: "collapsed", peek: false, dragging })
  const { data, settings, linkage, gateway, live } = model
  const reduced = Boolean(settings.reduce_motion)
  const muted = Boolean(settings.dnd) || !linkage.bot_orb_sound
  const touchPlayEnabled = Boolean(linkage.bot_orb_touch_play)
  const autoHideEnabled = Boolean(linkage.bot_orb_auto_hide)
  const { config: orbConfig, update: updateOrbConfig } = useBotOrbConfig()
  const accessory = orbConfig.accessory

  // ── 互动与微表情状态 ──
  const [noteText, setNoteText] = useState<string>(readStoredNote)
  const [napping, setNapping] = useState(false)
  const [petting, setPetting] = useState(false)
  const [dizzy, setDizzy] = useState(false)
  const [coffeeBoost, setCoffeeBoost] = useState(false)
  const [flipSeq, setFlipSeq] = useState(0)
  const [confettiSeq, setConfettiSeq] = useState(0)
  const [popInSeq, setPopInSeq] = useState(1)
  const [bubble, setBubble] = useState<string | null>(null)
  const [magnetHover, setMagnetHover] = useState(false)
  const [edgePeek, setEdgePeek] = useState<OrbEdgePeek>(null)
  const [hoverOrb, setHoverOrb] = useState(false)
  const [fullscreenBusy, setFullscreenBusy] = useState(false)

  // ── 360° 三盘轮盘 & 环内实用工具 ──
  const [deckIndex, setDeckIndex] = useState(0)
  const [wheel, setWheel] = useState<{ open: boolean; holding: boolean; activeId: OrbSkillId | null }>({
    open: false,
    holding: false,
    activeId: null,
  })
  const [utility, setUtility] = useState<ActiveUtility>(null)
  const [timerSec, setTimerSec] = useState<number | null>(null)
  const [timerTotalSec, setTimerTotalSec] = useState<number>(0)
  const [noiseOn, setNoiseOn] = useState(false)
  const noiseEngineRef = useRef(createWhiteNoiseEngine())

  // ── 预览沙盒位置（非 Tauri 时用于体验自由悬浮、磁吸回巢与三盘轮盘） ──
  const [previewCenter, setPreviewCenter] = useState<Point2D>({
    x: PREVIEW_SANDBOX_W / 2,
    y: PREVIEW_SANDBOX_H / 2,
  })
  const previewCenterRef = useRef<Point2D>(previewCenter)
  previewCenterRef.current = previewCenter
  const [previewRecalled, setPreviewRecalled] = useState(false)

  // ── 窗口几何与计时器 ref ──
  const stageRef = useRef<HTMLDivElement>(null)
  const stageInfoRef = useRef<BotOrbStageInfoDto | null>(null)
  const liveCenterRef = useRef<Point2D | null>(null)
  // 合并节流 botOrbMove IPC：同一时刻最多 1 个在途请求 + ≥16ms 节流，防止高回报率鼠标刷爆 SetWindowPos / DWM
  const moveInFlightRef = useRef(false)
  const pendingMoveRef = useRef<Point2D | null>(null)
  const lastMoveSentAtRef = useRef(0)
  const lastMovePosRef = useRef<Point2D | null>(null)

  const scheduleOrbMove = useCallback((centerX: number, centerY: number) => {
    liveCenterRef.current = { x: centerX, y: centerY }
    if (!isTauri) return
    const prev = lastMovePosRef.current
    if (prev && Math.hypot(centerX - prev.x, centerY - prev.y) < 1) return
    pendingMoveRef.current = { x: centerX, y: centerY }
    const flush = () => {
      if (moveInFlightRef.current) return
      const target = pendingMoveRef.current
      if (!target) return
      const now = performance.now()
      const wait = 16 - (now - lastMoveSentAtRef.current)
      if (wait > 0) {
        window.setTimeout(flush, wait)
        return
      }
      pendingMoveRef.current = null
      moveInFlightRef.current = true
      lastMoveSentAtRef.current = now
      lastMovePosRef.current = target
      void api
        .botOrbMove(target.x - ORB_CENTER, target.y - ORB_CENTER)
        .catch(() => {})
        .finally(() => {
          moveInFlightRef.current = false
          if (pendingMoveRef.current) flush()
        })
    }
    flush()
  }, [])
  const bubbleTimerRef = useRef(0)
  const dizzyTimerRef = useRef(0)
  const coffeeTimerRef = useRef(0)
  const petTimerRef = useRef(0)
  const petAccumMsRef = useRef(0)
  const lastPetAtRef = useRef(0)
  const tapTimesRef = useRef<number[]>([])
  const holdTimerRef = useRef(0)
  const suppressClickRef = useRef(false)
  const shakeDetectorRef = useRef(createShakeDetector())
  const deckIndexRef = useRef(deckIndex)
  deckIndexRef.current = deckIndex
  const approachingRef = useRef(false)
  const wasActiveRef = useRef(true)

  const syncApproaching = useCallback((next: boolean) => {
    if (approachingRef.current === next) return
    approachingRef.current = next
    if (isTauri) {
      void api.botOrbSetApproaching(next).catch(() => {})
    }
  }, [])

  const showBubble = useCallback((text: string, durationMs = 2400) => {
    window.clearTimeout(bubbleTimerRef.current)
    setBubble(text)
    bubbleTimerRef.current = window.setTimeout(() => setBubble(null), durationMs)
  }, [])

  // 清理所有定时器与白噪音
  useEffect(() => {
    const noise = noiseEngineRef.current
    return () => {
      noise.stop()
      window.clearTimeout(bubbleTimerRef.current)
      window.clearTimeout(dizzyTimerRef.current)
      window.clearTimeout(coffeeTimerRef.current)
      window.clearTimeout(petTimerRef.current)
      window.clearTimeout(holdTimerRef.current)
    }
  }, [])

  // 番茄钟倒计时
  useEffect(() => {
    if (timerSec === null) return
    const id = window.setInterval(() => {
      setTimerSec((prev) => {
        if (prev === null) return null
        if (prev <= 1) {
          playOrbChimeSound(muted)
          setFlipSeq((s) => s + 1)
          setConfettiSeq((s) => s + 1)
          showBubble(t("专注时间到啦！起来喝口水 ✨"), 4200)
          return null
        }
        return prev - 1
      })
    }, 1000)
    return () => window.clearInterval(id)
  }, [timerSec, muted, showBubble, t])

  // 上报 300×300 单舞台圆形 HitRect：始终按精确圆形穿透，仅在拖拽期间临时关闭穿透，绝不锁死轮盘/桌面点击
  const hitMode: OrbHitMode = wheel.open ? "wheel" : utility !== null ? "utility" : "idle"
  useEffect(() => {
    if (!isTauri) return
    const rects = computeOrbHitRects(hitMode)
    void api.setIslandHitRegion(rects, dragging).catch(() => {})
  }, [hitMode, dragging])

  // 窗口失焦（点桌面其他区域）时自动收起轮盘，避免找不到关闭方式
  useEffect(() => {
    if (!wheel.open) return
    const onBlur = () => setWheel({ open: false, holding: false, activeId: null })
    window.addEventListener("blur", onBlur)
    return () => window.removeEventListener("blur", onBlur)
  }, [wheel.open])

  // 每次独立圆球从热缓存重新弹出时播放 Q 弹入场动画并同步最新位置（仅 active false→true 触发，不因 approaching 抖动）
  useEffect(() => {
    if (!isTauri) return
    let disposed = false
    let off: (() => void) | undefined
    void listenEvent(EVENTS.BOT_ORB_STATE, (st) => {
      if (disposed) return
      const justActivated = !wasActiveRef.current && st.active
      wasActiveRef.current = st.active
      if (!st.active) {
        approachingRef.current = false
        return
      }
      if (justActivated) {
        setPopInSeq((s) => s + 1)
        setWheel({ open: false, holding: false, activeId: null })
        setUtility(null)
        void api.botOrbStageInfo().then((info) => {
          if (disposed) return
          stageInfoRef.current = info
          liveCenterRef.current = {
            x: info.window_pos.x + ORB_CENTER,
            y: info.window_pos.y + ORB_CENTER,
          }
        }).catch(() => {})
      }
    }).then((un) => {
      if (disposed) un()
      else off = un
    })
    return () => {
      disposed = true
      off?.()
    }
  }, [])

  // Tauri 定期同步工作区、主岛磁吸点与全屏防打扰状态（3s 轻量检查）
  useEffect(() => {
    if (!isTauri) return
    const sync = () => {
      void api.botOrbStageInfo().then((info) => {
        stageInfoRef.current = info
        liveCenterRef.current = {
          x: info.window_pos.x + ORB_CENTER,
          y: info.window_pos.y + ORB_CENTER,
        }
        setFullscreenBusy(info.fullscreen_busy)
      }).catch(() => {})
    }
    sync()
    const id = window.setInterval(sync, 3000)
    return () => window.clearInterval(id)
  }, [])

  const recallToCapsule = useCallback(() => {
    setWheel({ open: false, holding: false, activeId: null })
    setUtility(null)
    setMagnetHover(false)
    approachingRef.current = false
    playOrbRecallSound(muted)
    if (!isTauri) {
      setPreviewRecalled(true)
      showBubble(t("已咻地吸回主胶囊！"))
      return
    }
    void api.botOrbRecall().catch(() => {})
  }, [muted, showBubble, t])

  const currentAccessoryLabel = useMemo(() => {
    const label = ORB_ACCESSORIES.find((a) => a.id === accessory)?.label
    return label ? t(label) : undefined
  }, [accessory, t])
  const decks = useMemo(
    () =>
      buildOrbWheelDecks(
        {
          relayRunning: Boolean(gateway.relay),
          napping,
          noiseOn,
          accessoryLabel: accessory === "none" ? undefined : currentAccessoryLabel,
          timerLabel: timerSec !== null ? formatTimerClock(timerSec) : null,
        },
        orbConfig.decks,
      ),
    [gateway.relay, napping, noiseOn, accessory, currentAccessoryLabel, timerSec, locale, orbConfig.decks],
  )

  const executeSkill = useCallback((id: OrbSkillId) => {
    setWheel({ open: false, holding: false, activeId: null })

    // ── Deck 1: AI 效能盘（100% 复用真实 Jolu 后端接口） ──
    if (id === "recall_orb") {
      recallToCapsule()
      return
    }
    if (id === "checkin") {
      if (!isTauri) {
        showBubble(t("预览：已触发一键签到"))
        return
      }
      void (async () => {
        try {
          const overview = await checkinApi.overview()
          const targets = overview.accounts.filter(
            (a) => a.connection_status !== "paused" && CHECKIN_EDITIONS.some((e) => e.manual && e.platform === a.platform && e.edition === a.edition),
          )
          if (targets.length === 0) {
            void api.openMainSection("checkin")
            return
          }
          showBubble(t("正在检查签到…"))
          let claimed = 0
          for (const account of targets) {
            const st = await checkinApi.status(account.id).catch(() => null)
            if (st?.outcome.state === "ready" && st.account_key) {
              const res = await checkinApi.claim(account.id, st.account_key).catch(() => null)
              if (res?.outcome.state === "claimed") claimed += 1
            }
          }
          if (claimed > 0) setConfettiSeq((s) => s + 1)
          showBubble(claimed > 0 ? t("已签到 {count} 个账号 ✨", { count: claimed }) : t("今日没有待签到账号"))
        } catch {
          void api.openMainSection("checkin")
        }
      })()
      return
    }
    if (id === "refresh") {
      if (!isTauri) {
        showBubble(t("预览：已刷新额度"))
        return
      }
      void api.islandAction("refresh", null)
        .then(() => showBubble(t("已触发全局额度刷新")))
        .catch(() => showBubble(t("刷新失败")))
      return
    }
    if (id === "toggle_relay") {
      if (!isTauri) {
        showBubble(t("预览：已切换模型中转"))
        return
      }
      const nextMode = gateway.relay ? "observe" : "relay"
      void gatewayApi.setMode(nextMode, gateway.status?.default_connection ?? null)
        .then(() => showBubble(nextMode === "relay" ? t("已开启本地模型中转") : t("已切回只读观察模式")))
        .catch(() => showBubble(t("切换中转失败")))
      return
    }
    if (id === "open_session") {
      if (!isTauri) {
        showBubble(t("预览：打开最近会话"))
        return
      }
      const top = data.sessions?.[0]
      if (top) void api.openMainSession(data.platform, top.id).catch(() => {})
      else void api.openMainSection("sessions").catch(() => {})
      return
    }
    if (id === "new_automation") {
      if (!isTauri) {
        showBubble(t("预览：新建自动化任务"))
        return
      }
      const top = data.sessions?.[0]
      void api.openMainAutomationNew(data.platform, top?.id ?? null).catch(() => {})
      return
    }

    // ── Deck 2: 桌宠互动盘 ──
    if (id === "feed_coffee") {
      setNapping(false)
      setCoffeeBoost(true)
      setConfettiSeq((s) => s + 1)
      playOrbChimeSound(muted)
      showBubble(t("咕噜咕噜 ☕ 能量拉满！"))
      window.clearTimeout(coffeeTimerRef.current)
      coffeeTimerRef.current = window.setTimeout(() => setCoffeeBoost(false), 3200)
      return
    }
    if (id === "cycle_accessory") {
      const next = nextOrbAccessory(accessory)
      updateOrbConfig({ accessory: next.id })
      playOrbPopSound(muted)
      showBubble(next.id === "none" ? t("卸下装扮，回归极简") : t("已戴上「{label}」✨", { label: t(next.label) }))
      return
    }
    if (id === "breath_478") {
      setNapping(false)
      setUtility((u) => (u === "breath" ? null : "breath"))
      return
    }
    if (id === "food_spinner") {
      setNapping(false)
      setUtility("food")
      return
    }
    if (id === "flip_confetti") {
      setNapping(false)
      setFlipSeq((s) => s + 1)
      setConfettiSeq((s) => s + 1)
      playOrbChimeSound(muted)
      showBubble(t("360° 空中转体成功 🎉"))
      return
    }
    if (id === "toggle_nap") {
      setNapping((prev) => {
        const next = !prev
        showBubble(next ? t("进入小憩模式 Zzz…") : t("伸个懒腰，醒来啦！"))
        return next
      })
      return
    }

    // ── Deck 3: 日常生活盘 ──
    if (id === "mirror") {
      setUtility((u) => (u === "mirror" ? null : "mirror"))
      return
    }
    if (id === "ring_timer") {
      setUtility((u) => (u === "timer" ? null : "timer"))
      return
    }
    if (id === "eyedropper") {
      const EyeDropperCtor = (window as unknown as { EyeDropper?: new () => { open: () => Promise<{ sRGBHex: string }> } }).EyeDropper
      if (!EyeDropperCtor) {
        showBubble(t("当前内核暂不支持 EyeDropper 取色"))
        return
      }
      void new EyeDropperCtor()
        .open()
        .then(({ sRGBHex }) => {
          void navigator.clipboard?.writeText(sRGBHex).catch(() => {})
          showBubble(t("已取色并复制 {hex}", { hex: sRGBHex.toUpperCase() }), 3200)
        })
        .catch(() => {})
      return
    }
    if (id === "white_noise") {
      if (noiseEngineRef.current.isRunning()) {
        noiseEngineRef.current.stop()
        setNoiseOn(false)
        showBubble(t("已关闭专注白噪"))
      } else {
        noiseEngineRef.current.start()
        setNoiseOn(true)
        showBubble(t("已开启柔和雨声白噪 🌧️"))
      }
      return
    }
    if (id === "quick_note") {
      setUtility((u) => (u === "note" ? null : "note"))
      return
    }
    if (id === "perch_taskbar") {
      const area: WorkAreaRect = isTauri
        ? (stageInfoRef.current?.work_area ?? { x: 0, y: 0, width: 1920, height: 1040 })
        : { x: 0, y: 0, width: PREVIEW_SANDBOX_W, height: PREVIEW_SANDBOX_H }
      const currCenter: Point2D = isTauri
        ? (liveCenterRef.current ?? {
            x: (stageInfoRef.current?.window_pos.x ?? area.width / 2 - ORB_CENTER) + ORB_CENTER,
            y: (stageInfoRef.current?.window_pos.y ?? 200) + ORB_CENTER,
          })
        : previewCenterRef.current
      const settled = clampOrbToWorkArea({ x: currCenter.x, y: area.y + area.height - ORB_RADIUS }, area)
      if (isTauri) scheduleOrbMove(settled.x, settled.y)
      else setPreviewCenter({ x: settled.x, y: settled.y })
      setEdgePeek(settled.edgePeek)
      showBubble(t("已停靠在任务栏顶边"))
    }
  }, [
    accessory,
    data.platform,
    data.sessions,
    gateway.relay,
    gateway.status?.default_connection,
    muted,
    recallToCapsule,
    scheduleOrbMove,
    showBubble,
    t,
    updateOrbConfig,
  ])

  // ── 核心圆球指针交互：点开着的轮盘中心即关闭 · 自由悬浮拖动/磁吸回巢 + 260ms 长按 360° 轮盘 + 3连戳翻滚 ──
  const onOrbPointerDown = useCallback((event: React.PointerEvent) => {
    if (event.button !== 0 || event.detail > 1) return
    event.stopPropagation()
    if (wheel.open && !wheel.holding) {
      suppressClickRef.current = true
      setWheel({ open: false, holding: false, activeId: null })
      return
    }
    setUtility(null)

    const targetEl = event.currentTarget as HTMLElement
    const pointerId = event.pointerId
    let captured = false
    try {
      targetEl.setPointerCapture(pointerId)
      captured = true
    } catch { /* ignore */ }
    if (isTauri) {
      void api.setIslandHitRegion(computeOrbHitRects("idle"), true).catch(() => {})
    }

    const startClientX = event.clientX
    const startClientY = event.clientY
    const startScreenX = event.screenX
    const startScreenY = event.screenY
    const stageRect = stageRef.current?.getBoundingClientRect() ?? { left: 0, top: 0 }

    let modeState: "pending" | "dragging" | "wheel" = "pending"
    let wheelActiveId: OrbSkillId | null = null
    let latestCenter: Point2D = isTauri
      ? (liveCenterRef.current ?? {
          x: (stageInfoRef.current?.window_pos.x ?? 400) + ORB_CENTER,
          y: (stageInfoRef.current?.window_pos.y ?? 240) + ORB_CENTER,
        })
      : { ...previewCenterRef.current }

    const startCenter = { ...latestCenter }
    shakeDetectorRef.current.reset()

    if (isTauri) {
      void api.botOrbStageInfo().then((info) => {
        stageInfoRef.current = info
      }).catch(() => {})
    }

    holdTimerRef.current = window.setTimeout(() => {
      if (modeState !== "pending") return
      modeState = "wheel"
      suppressClickRef.current = true
      setWheel({ open: true, holding: true, activeId: null })
    }, orbConfig.wheelHoldMs)

    const onMove = (ev: PointerEvent) => {
      const dx = ev.clientX - startClientX
      const dy = ev.clientY - startClientY

      if (modeState === "wheel") {
        const px = ev.clientX - stageRect.left
        const py = ev.clientY - stageRect.top
        const currentSlots = decks[deckIndexRef.current]?.slots ?? []
        const picked = pickRadialSlot(px, py, currentSlots, ORB_CENTER)
        wheelActiveId = picked
        setWheel((curr) => (curr.activeId === picked ? curr : { ...curr, activeId: picked }))
        return
      }

      if (modeState === "pending" && Math.hypot(dx, dy) > 8) {
        window.clearTimeout(holdTimerRef.current)
        holdTimerRef.current = 0
        modeState = "dragging"
        suppressClickRef.current = true
        setDragging(true)
        setEdgePeek(null)
        setWheel({ open: false, holding: false, activeId: null })
      }

      if (modeState === "dragging") {
        const now = performance.now()
        const totalDx = isTauri ? ev.screenX - startScreenX : ev.clientX - startClientX
        const totalDy = isTauri ? ev.screenY - startScreenY : ev.clientY - startClientY
        latestCenter = {
          x: startCenter.x + totalDx,
          y: startCenter.y + totalDy,
        }

        if (isTauri) {
          scheduleOrbMove(latestCenter.x, latestCenter.y)
        } else {
          setPreviewCenter({
            x: Math.min(Math.max(latestCenter.x, ORB_RADIUS), PREVIEW_SANDBOX_W - ORB_RADIUS),
            y: Math.min(Math.max(latestCenter.y, ORB_RADIUS), PREVIEW_SANDBOX_H - ORB_RADIUS),
          })
        }

        // 摇晕彩蛋检测（1s 内换向 ≥ 4 次；受「桌宠触摸彩蛋」+ 独立开关控制）
        if (touchPlayEnabled && orbConfig.shakeDizzyEnabled && shakeDetectorRef.current.push(latestCenter.x, now)) {
          setDizzy(true)
          setNapping(false)
          showBubble(t("别摇啦要吐了 😵‍💫"), 2800)
          window.clearTimeout(dizzyTimerRef.current)
          dizzyTimerRef.current = window.setTimeout(() => setDizzy(false), 2800)
        }

        // 128px 靠近预扩展主胶囊 + 磁吸回巢预判
        const ownerCenter = isTauri ? stageInfoRef.current?.owner_center : PREVIEW_OWNER_CENTER
        syncApproaching(isWithinApproachZone(latestCenter, ownerCenter))
        setMagnetHover(isWithinRecallMagnet(latestCenter, ownerCenter, orbConfig.recallRadiusPx))
      }
    }

    const onUp = () => {
      if (captured) {
        captured = false
        try { targetEl.releasePointerCapture(pointerId) } catch { /* ignore */ }
      }
      window.clearTimeout(holdTimerRef.current)
      holdTimerRef.current = 0
      window.removeEventListener("pointermove", onMove)
      window.removeEventListener("pointerup", onUp)
      window.removeEventListener("pointercancel", onUp)
      window.removeEventListener("blur", onUp)

      // 无论以哪种模式结束，松手立即恢复精确圆形穿透，绝不留下无形拦截墙
      if (isTauri) {
        const nextMode: OrbHitMode = modeState === "wheel" && !wheelActiveId ? "wheel" : "idle"
        void api.setIslandHitRegion(computeOrbHitRects(nextMode), false).catch(() => {})
      }

      if (modeState === "wheel") {
        if (wheelActiveId) {
          executeSkill(wheelActiveId)
        } else {
          // 中心松手保持轮盘打开，方便滚轮切盘或点选
          setWheel((curr) => (curr.open ? { ...curr, holding: false } : curr))
        }
        return
      }

      if (modeState === "dragging") {
        setDragging(false)
        const ownerCenter = isTauri ? stageInfoRef.current?.owner_center : PREVIEW_OWNER_CENTER
        if (isWithinRecallMagnet(latestCenter, ownerCenter, orbConfig.recallRadiusPx)) {
          recallToCapsule()
          return
        }
        syncApproaching(false)
        setMagnetHover(false)
        const area: WorkAreaRect = isTauri
          ? (stageInfoRef.current?.work_area ?? { x: 0, y: 0, width: 1920, height: 1040 })
          : { x: 0, y: 0, width: PREVIEW_SANDBOX_W, height: PREVIEW_SANDBOX_H }
        // 松手直接稳稳悬浮在当前位置（仅夹在工作区内防越界，不再抛投弹跳乱飞）
        const settled = clampOrbToWorkArea(latestCenter, area)
        if (isTauri) {
          scheduleOrbMove(settled.x, settled.y)
        } else {
          setPreviewCenter({ x: settled.x, y: settled.y })
        }
        setEdgePeek(settled.edgePeek)
      }
    }

    window.addEventListener("pointermove", onMove)
    window.addEventListener("pointerup", onUp)
    window.addEventListener("pointercancel", onUp)
    window.addEventListener("blur", onUp)
  }, [decks, executeSkill, orbConfig.recallRadiusPx, orbConfig.shakeDizzyEnabled, orbConfig.wheelHoldMs, recallToCapsule, scheduleOrbMove, showBubble, syncApproaching, touchPlayEnabled, wheel.holding, wheel.open, t])

  // 摸头杀检测：在圆球上缓慢轻揉 ≥ 600ms 触发开心弯月眼 + 薄荷波纹
  const onOrbPointerMoveForPet = useCallback(() => {
    if (!touchPlayEnabled || !orbConfig.petEnabled || dragging || wheel.open || utility !== null || dizzy) return
    const now = performance.now()
    const gap = now - lastPetAtRef.current
    lastPetAtRef.current = now
    if (gap > 0 && gap < 220) {
      petAccumMsRef.current += gap
      if (petAccumMsRef.current >= 600 && !petting) {
        petAccumMsRef.current = 0
        setPetting(true)
        setNapping(false)
        playOrbChimeSound(muted)
        showBubble(t("呼噜呼噜～好舒服 ✨"), 1800)
        window.clearTimeout(petTimerRef.current)
        petTimerRef.current = window.setTimeout(() => setPetting(false), 1800)
      }
    } else if (gap >= 220) {
      petAccumMsRef.current = 0
    }
  }, [touchPlayEnabled, orbConfig.petEnabled, dragging, wheel.open, utility, dizzy, petting, muted, showBubble, t])

  // 连戳 3 次触发 360° 翻滚
  const onOrbClick = useCallback((event: React.MouseEvent) => {
    if (suppressClickRef.current) {
      suppressClickRef.current = false
      return
    }
    if (!touchPlayEnabled || !orbConfig.tripleFlipEnabled) return
    if (event.detail > 1) return
    const now = Date.now()
    tapTimesRef.current = [...tapTimesRef.current.filter((ts) => now - ts <= 1200), now]
    if (tapTimesRef.current.length >= 3) {
      tapTimesRef.current = []
      setFlipSeq((s) => s + 1)
      setConfettiSeq((s) => s + 1)
      playOrbPopSound(muted)
      showBubble(t("嘿咻！原地 360° 翻滚 ✨"), 2000)
    }
  }, [touchPlayEnabled, orbConfig.tripleFlipEnabled, muted, showBubble, t])

  // 计算 Bot 实时表情与额度环
  const approvalUrgent = Boolean(
    data.approvalAlert &&
      (data.approvalAlert.kind === "waiting_approval" || data.approvalAlert.kind === "waiting_input"),
  )
  const orbExpr: BotExpr = dizzy
    ? "refresh"
    : petting || coffeeBoost
      ? "happy"
      : dragging
        ? "drag"
        : napping
          ? "sleep"
          : approvalUrgent
            ? "surprise"
            : data.queryFailed
              ? "error"
              : data.working
                ? "work"
                : "idle"

  const orbProp: BotProp = coffeeBoost ? "coffee" : "none"

  const rings = useMemo<BotRing[]>(() => {
    if (timerSec !== null && timerTotalSec > 0) {
      const pct = Math.round(((timerTotalSec - timerSec) / timerTotalSec) * 100)
      return [
        { p: pct, geometry: "arc", color: "var(--pn-capsule-orange)", aria: t("专注计时 {clock}", { clock: formatTimerClock(timerSec) }) },
      ]
    }
    // 与胶囊卡片共用同一套选择逻辑（按档位去重 + 环序），球和卡片不会各画一套
    return quotaRings(data.platform, data.quotas).map((ring) => {
      const q = ring.window
      return {
        p: q.usedPercent,
        geometry: ring.geometry,
        color: windowRingColor(q.key, data.platform),
        warn: q.usedPercent !== null && q.usedPercent >= 80,
        aria: translateDynamic(q.windowName),
      }
    })
  }, [timerSec, timerTotalSec, data.quotas, data.platform, t])

  const shouldPeekOffset =
    autoHideEnabled && !dragging && !wheel.open && utility === null && !hoverOrb && (edgePeek !== null || fullscreenBusy)
  const peekShiftX = shouldPeekOffset
    ? edgePeek === "left"
      ? -28
      : 28
    : 0

  const orbStage = (
    <div
      ref={stageRef}
      data-bot-orb-stage="true"
      onContextMenu={(e) => {
        e.preventDefault()
        e.stopPropagation()
        setUtility(null)
        setWheel((curr) => ({ open: !curr.open, holding: false, activeId: null }))
      }}
      onWheel={(e) => {
        if (!wheel.open || Math.abs(e.deltaY) < 4) return
        e.preventDefault()
        setDeckIndex((idx) => cycleDeckIndex(idx, e.deltaY))
      }}
      className="relative select-none bg-transparent"
      style={{ width: ORB_STAGE_SIZE, height: ORB_STAGE_SIZE }}
    >
      {/* 360° 环形三盘技能轮盘（I-26） */}
      <OrbRadialWheel
        open={wheel.open}
        holding={wheel.holding}
        decks={decks}
        deckIndex={deckIndex}
        activeId={wheel.activeId}
        reduced={reduced}
        onDeckChange={setDeckIndex}
        onHoverId={(activeId) => setWheel((curr) => ({ ...curr, activeId }))}
        onSelect={executeSkill}
        onClose={() => setWheel({ open: false, holding: false, activeId: null })}
      />

      {/* 环内轻量化实用模式（零多余弹窗） */}
      {utility === "breath" && <OrbBreathOverlay pattern={orbConfig.breathPattern} onClose={() => setUtility(null)} />}
      {utility === "food" && (
        <OrbFoodSpinnerOverlay
          onWinner={(food) => {
            setConfettiSeq((s) => s + 1)
            playOrbChimeSound(muted)
            showBubble(t("决定啦：今天吃「{food}」🍜", { food: t(food) }))
          }}
          onClose={() => setUtility(null)}
        />
      )}
      {utility === "mirror" && <OrbMirrorOverlay mirrored={orbConfig.mirrorFlipped} onClose={() => setUtility(null)} />}
      {utility === "timer" && (
        <OrbRingTimerPicker
          presets={orbConfig.timerPresets}
          defaultMinutes={orbConfig.defaultTimerMinutes}
          remainingSec={timerSec}
          onStart={(minutes) => {
            const total = minutes * 60
            setTimerTotalSec(total)
            setTimerSec(total)
            setUtility(null)
            playOrbPopSound(muted)
            showBubble(t("专注倒计时 {minutes} 分钟开始 ⏱️", { minutes }))
          }}
          onCancelTimer={() => {
            setTimerSec(null)
            setUtility(null)
            showBubble(t("已停止计时"))
          }}
          onClose={() => setUtility(null)}
        />
      )}
      {utility === "note" && (
        <OrbQuickNoteOverlay
          value={noteText}
          onChange={(next) => {
            setNoteText(next)
            try { window.localStorage.setItem(NOTE_STORAGE_KEY, next) } catch { /* ignore */ }
          }}
          onClose={() => setUtility(null)}
        />
      )}

      {/* 中心独立 Bot 圆球主体（严格 76×76 居中热区 + 70×70 1:1 绝对正圆） */}
      {utility !== "mirror" && (
        <m.div
          key={`orb-pop-${popInSeq}`}
          initial={reduced ? { opacity: 1, scale: 1 } : { opacity: 0, scale: 0.62 }}
          animate={{
            opacity: 1,
            scale: wheel.open ? 0.94 : 1,
            x: peekShiftX,
            y: approvalUrgent && !reduced ? [0, -12, 0, -8, 0] : !dragging && !wheel.open && !reduced ? [0, -3, 0] : 0,
            rotate: flipSeq * 360,
          }}
          transition={{
            opacity: { duration: 0.14 },
            scale: SPRING.orbPop,
            x: SPRING.orbPop,
            rotate: { duration: 0.56, ease: [0.22, 1, 0.36, 1] },
            y: approvalUrgent
              ? { duration: 0.9, repeat: Infinity, repeatDelay: 1.4 }
              : { duration: 3.2, repeat: Infinity, ease: "easeInOut" },
          }}
          onPointerEnter={() => setHoverOrb(true)}
          onPointerLeave={() => {
            setHoverOrb(false)
            petAccumMsRef.current = 0
          }}
          onPointerDown={onOrbPointerDown}
          onPointerMove={onOrbPointerMoveForPet}
          onClick={onOrbClick}
          onDoubleClick={(e) => {
            e.stopPropagation()
            recallToCapsule()
          }}
          title={
            wheel.open
              ? t("点击小 Bot、空白底盘、桌面外部或按 Esc 关闭轮盘")
              : t("自由拖动悬浮 · 长按/右键开 360° 技能盘 · 慢揉摸头 · 双击吸回主岛")
          }
          style={{
            left: ORB_CENTER - 38,
            top: ORB_CENTER - 38,
            width: 76,
            height: 76,
          }}
          className={cn(
            "pointer-events-auto absolute grid place-items-center cursor-grab rounded-full active:cursor-grabbing",
            magnetHover && "ring-2 ring-[var(--pn-capsule-green)] ring-offset-2 ring-offset-transparent shadow-[0_0_26px_rgba(61,214,140,0.65)]",
            petting && "shadow-[0_0_28px_rgba(61,214,140,0.5)]",
          )}
        >
          {/* 摸头薄荷波纹 */}
          {petting && !reduced && (
            <m.span
              initial={{ scale: 0.9, opacity: 0.8 }}
              animate={{ scale: 1.6, opacity: 0 }}
              transition={{ duration: 0.9, repeat: Infinity }}
              className="pointer-events-none absolute inset-0 rounded-full border-2 border-[var(--pn-capsule-green)]"
            />
          )}

          {/* 严格 70×70 1:1 grid 居中正圆，并按设置直径等比缩放，彻底消除 inline-flex baseline 导致的纵向拉伸椭圆 */}
          <div
            style={orbConfig.diameter === 68 ? undefined : { transform: `scale(${orbConfig.diameter / 68})` }}
            className="relative grid size-[70px] shrink-0 aspect-square place-items-center rounded-full bg-[#121614]/94 shadow-[0_12px_28px_rgba(0,0,0,0.48)] ring-1 ring-white/15 transition-transform duration-200"
          >
            <Bot
              size={62}
              ringWidth={3.2}
              ringGap={1.8}
              inset={3.5}
              rings={rings}
              expr={orbExpr}
              prop={orbProp}
              certainty={data.writingLevel}
              reduced={reduced}
              pokeable={!wheel.open}
              suppressPokeClickRef={suppressClickRef}
            />
            <OrbAccessoryOverlay accessory={accessory} />
          </div>

          <OrbConfettiBurst seq={confettiSeq} />
        </m.div>
      )}

      {/* 顶部微气泡（磁吸提示 / 摇晕 / 审批提醒 / 技能回执 / 番茄钟） */}
      {(magnetHover || bubble || (approvalUrgent && data.approvalAlert) || timerSec !== null) && !wheel.open && utility !== "food" && utility !== "mirror" && (
        <div
          role="status"
          className={cn(
            "pointer-events-none absolute top-11 left-1/2 -translate-x-1/2 whitespace-nowrap rounded-full border px-2.5 py-1 text-[10.5px] font-semibold shadow-lg backdrop-blur-md",
            magnetHover
              ? "border-[var(--pn-capsule-green)]/70 bg-[#0F1E17]/95 text-[var(--pn-capsule-green)]"
              : approvalUrgent
                ? "border-[var(--pn-capsule-orange)]/70 bg-[#22190D]/95 text-[var(--pn-capsule-orange)]"
                : "border-white/15 bg-[#121614]/92 text-white/92",
          )}
        >
          {magnetHover
            ? t("松手吸回主岛 ↵")
            : bubble
              ? bubble
              : approvalUrgent && data.approvalAlert
                ? `${data.approvalAlert.platformName} · ${data.approvalAlert.summary}`
                : timerSec !== null
                  ? `⏱ ${formatTimerClock(timerSec)}`
                  : null}
        </div>
      )}
    </div>
  )

  if (isTauri) {
    return (
      <MotionProvider reduced={reduced}>
        <LiveCountsContext.Provider value={live.counts}>
          <div className="h-[300px] w-[300px] overflow-hidden bg-transparent">{orbStage}</div>
        </LiveCountsContext.Provider>
      </MotionProvider>
    )
  }

  // 浏览器预览模式：提供完整 760×480 桌面沙盒，直接体验抛投弹跳、磁吸回巢与 3 盘技能轮盘
  return (
    <MotionProvider reduced={reduced}>
      <LiveCountsContext.Provider value={live.counts}>
      <div className="flex flex-col items-center gap-3">
        <div className="flex flex-wrap items-center justify-center gap-2 text-xs text-jn-text-2">
          <span className="rounded-full border border-jn-line bg-jn-surface px-3 py-1">
            {t("拖拽圆球自由悬浮 · 拖近顶部胶囊 60px 磁吸回巢 · 慢揉摸头 · 来回摇晃摇晕 · 长按/右键开 360° 技能盘（滚轮切 3 盘）")}
          </span>
          {previewRecalled && (
            <button
              type="button"
              onClick={() => {
                setPreviewRecalled(false)
                setPreviewCenter({ x: PREVIEW_SANDBOX_W / 2, y: 200 })
              }}
              className="jn-interactive cursor-pointer rounded-full border border-jn-primary bg-jn-primary-soft px-3 py-1 font-semibold text-jn-primary-ink"
            >
              {t("重新拔出独立圆球")}
            </button>
          )}
        </div>

        <div
          className="relative overflow-hidden rounded-[22px] border border-jn-line bg-gradient-to-b from-[#161B19] via-[#111513] to-[#0B0E0D] shadow-jn-surface"
          style={{ width: PREVIEW_SANDBOX_W, height: PREVIEW_SANDBOX_H }}
        >
          {/* 模拟顶部主胶囊磁吸目标 */}
          <div
            style={{ left: PREVIEW_OWNER_CENTER.x, top: PREVIEW_OWNER_CENTER.y }}
            className={cn(
              "absolute -translate-x-1/2 -translate-y-1/2 flex items-center gap-2 rounded-full border px-3 py-1.5 text-[11px] font-semibold transition-all",
              magnetHover
                ? "scale-105 border-[var(--pn-capsule-green)] bg-[var(--pn-capsule-green)]/20 text-[var(--pn-capsule-green)]"
                : "border-white/15 bg-[#121614]/90 text-white/75",
            )}
          >
            <span className="size-4 rounded-full border border-dashed border-[var(--pn-capsule-green)]/70" />
            <span>{previewRecalled ? t("主胶囊 · 小 Bot 已回巢") : t("主胶囊 · 拖到这里 60px 磁吸回巢")}</span>
          </div>

          {/* 模拟底部任务栏顶边 */}
          <div className="pointer-events-none absolute inset-x-0 bottom-0 flex h-7 items-center justify-center border-t border-white/10 bg-black/45 text-[10px] text-white/45">
            {t("Windows 任务栏顶边（松手自由悬浮在屏幕任意处，也可在生活盘一键停靠此处）")}
          </div>

          {!previewRecalled && (
            <div
              className="pointer-events-none absolute"
              style={{
                left: previewCenter.x - ORB_CENTER,
                top: previewCenter.y - ORB_CENTER,
              }}
            >
              {orbStage}
            </div>
          )}
        </div>
      </div>
      </LiveCountsContext.Provider>
    </MotionProvider>
  )
}
