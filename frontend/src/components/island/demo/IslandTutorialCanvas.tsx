import { useEffect, useRef, useState } from "react"
import { useI18n } from "@/i18n"
import "../capsule.css"
import { cn } from "@/lib/utils"
import type { AppSettings, IslandLinkageDto } from "@/lib/api"
import type { BotExpr } from "@/lib/botExpression"
import { playOrbChimeSound, playOrbPopSound } from "@/lib/botOrbAudio"
import type { CapsuleStudioState, DemoSpotlightCue, TutorialBeatId } from "@/lib/islandDemoModel"
import { m, Presence, SPRING, useEffectiveReducedMotion } from "@/motion"
import { CONTENT_SWAP } from "./demoShared"
import { TutorialSceneDock } from "./TutorialSceneDock"
import { TutorialSceneOrb } from "./TutorialSceneOrb"
import { TutorialSceneRoute } from "./TutorialSceneRoute"
import { TutorialSceneTheater } from "./TutorialSceneTheater"
import { TutorialSceneWarn } from "./TutorialSceneWarn"

/**
 * 迷你桌面分步编排教程画布：
 * 负责 3 拍时间推进（subPhase 0 → 1 → 2）、全局背光与屏幕边缘导轨，具体 5 幕画面由独立场景组件承载。
 */
export function IslandTutorialCanvas({
  settings,
  linkage,
  scene,
  beatId,
  replayKey,
  spotlight,
  statusBanner,
  onUserInteract,
}: {
  settings: AppSettings
  linkage: IslandLinkageDto
  scene: CapsuleStudioState
  beatId: TutorialBeatId
  replayKey: number
  spotlight?: DemoSpotlightCue | null
  statusBanner?: { text: string; active: boolean } | null
  onUserInteract?: (hint: string) => void
}) {
  const { t } = useI18n()
  const reduced = useEffectiveReducedMotion()
  const calmMode = Boolean(settings.dnd) || reduced

  const [subPhase, setSubPhase] = useState<0 | 1 | 2>(0)
  const [manualPokeExpr, setManualPokeExpr] = useState<BotExpr | null>(null)
  const [manualFlipCount, setManualFlipCount] = useState(0)
  const [manualSwitched, setManualSwitched] = useState(false)
  const manualTimer = useRef(0)

  useEffect(() => () => window.clearTimeout(manualTimer.current), [])

  useEffect(() => {
    setSubPhase(0)
    setManualSwitched(false)
    if (reduced) {
      setSubPhase(2)
      return
    }
    const t1 = window.setTimeout(() => setSubPhase(1), 950)
    const t2 = window.setTimeout(() => setSubPhase(2), 2150)
    return () => {
      window.clearTimeout(t1)
      window.clearTimeout(t2)
    }
  }, [scene, beatId, replayKey, reduced])

  useEffect(() => {
    if (!spotlight) return
    if (spotlight.action === "orb_sound" && spotlight.enabled && !calmMode && linkage.bot_orb_enabled) {
      playOrbPopSound(false)
    }
  }, [spotlight, calmMode, linkage.bot_orb_enabled])

  const scaleFactor = settings.island_scale === 85 ? 0.9 : settings.island_scale === 115 ? 1.08 : 1
  const opacityFactor = Math.max(0.62, Math.min(1, settings.island_opacity / 100))
  const warnAt = linkage.quota_warn_percent ?? 80

  const handleManualBotPoke = () => {
    if (!linkage.poke_reaction) {
      onUserInteract?.(t("戳一戳已关闭 · 打开下方开关体验"))
      return
    }
    setManualPokeExpr("happy")
    onUserInteract?.(t("试戳成功 · Bot 眨眼回应！"))
    window.clearTimeout(manualTimer.current)
    manualTimer.current = window.setTimeout(() => setManualPokeExpr(null), 1100)
  }

  const handleManualOrbClick = () => {
    if (!linkage.bot_orb_enabled) return
    if (!linkage.bot_orb_touch_play) {
      onUserInteract?.(t("触摸彩蛋已关闭 · 仅保留拖拽与 360° 轮盘"))
      return
    }
    setManualFlipCount((c) => c + 1)
    if (linkage.bot_orb_sound && !calmMode) playOrbChimeSound(false)
    onUserInteract?.(t("试玩成功 · 原地 360° 翻滚 ✨"))
  }

  const glowColor =
    (scene === "route" && beatId === "reroute" && subPhase === 1 && linkage.route_feedback) ||
    (scene === "warn" && (beatId !== "rising" || subPhase >= 2))
      ? "var(--pn-capsule-orange)"
      : scene === "dock" || scene === "orb"
        ? "var(--pn-capsule-cyan)"
        : "var(--pn-capsule-green)"

  const showTopScreenRail =
    scene === "dock" &&
    Boolean(settings.dock_enabled) &&
    (beatId !== "drag_to_edge" || subPhase >= 1)

  const showRightScreenRail =
    scene === "orb" &&
    beatId === "edge_and_recall" &&
    Boolean(linkage.bot_orb_enabled) &&
    subPhase === 0

  return (
    <div className="relative flex h-[248px] w-full items-center justify-center overflow-hidden bg-gradient-to-b from-jn-primary-wash/55 via-jn-surface/40 to-jn-well/35 px-5">
      <div
        aria-hidden
        style={{
          backgroundImage:
            "radial-gradient(color-mix(in srgb, var(--jn-text-3) 20%, transparent) 1px, transparent 1px)",
          backgroundSize: "20px 20px",
        }}
        className="pointer-events-none absolute inset-0 opacity-45"
      />

      <m.div
        aria-hidden
        animate={{ opacity: calmMode ? 0.08 : 0.2, scale: scaleFactor }}
        transition={SPRING.liquidSettle}
        style={{ background: `radial-gradient(ellipse at center, ${glowColor} 0%, transparent 70%)` }}
        className="pointer-events-none absolute h-36 w-[420px] rounded-full blur-2xl"
      />

      <Presence initial={false}>
        {statusBanner && (
          <m.div
            key={statusBanner.text}
            initial={reduced ? false : { opacity: 0, y: -8, scale: 0.96 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={reduced ? undefined : { opacity: 0, y: -6, scale: 0.96 }}
            transition={CONTENT_SWAP}
            className="pointer-events-none absolute left-1/2 top-2.5 z-30 inline-flex h-6 -translate-x-1/2 items-center gap-1.5 rounded-full border border-jn-mint-2 bg-jn-surface/95 px-3 text-[11px] font-semibold text-jn-primary-ink shadow-sm backdrop-blur-xs"
          >
            <i className={cn("size-1.5 rounded-full", statusBanner.active ? "bg-jn-primary" : "bg-jn-text-3")} />
            <span>{statusBanner.text}</span>
          </m.div>
        )}
      </Presence>

      <Presence initial={false}>
        {showTopScreenRail && (
          <m.div
            key="desktop-top-bezel"
            aria-hidden
            initial={reduced ? false : { opacity: 0, y: -10 }}
            animate={{ opacity: 1, y: 0 }}
            exit={reduced ? undefined : { opacity: 0, y: -10 }}
            transition={SPRING.liquidSettle}
            className="pointer-events-none absolute inset-x-0 top-0 z-10 flex flex-col items-center"
          >
            <span className="h-[2.5px] w-full bg-gradient-to-r from-transparent via-jn-primary/80 to-transparent" />
            <span className="rounded-b-md bg-jn-surface/85 px-2 py-0.5 text-[10px] font-medium text-jn-text-3">
              {t("屏幕顶部边缘 · {mode}", {
                mode: settings.island_horizontal_dock_full !== false ? t("常显完整胶囊") : t("收起小耳（悬停探出）"),
              })}
            </span>
          </m.div>
        )}
      </Presence>

      <Presence initial={false}>
        {showRightScreenRail && (
          <m.div
            key="desktop-right-bezel"
            aria-hidden
            initial={reduced ? false : { opacity: 0, x: 10 }}
            animate={{ opacity: 1, x: 0 }}
            exit={reduced ? undefined : { opacity: 0, x: 10 }}
            transition={SPRING.liquidSettle}
            className="pointer-events-none absolute inset-y-3 right-0 z-10 flex items-center"
          >
            <span className="mr-1.5 text-[9.5px] font-medium text-jn-text-3 [writing-mode:vertical-rl]">
              {t("屏幕右边缘")}
            </span>
            <span className="h-full w-[2.5px] rounded-l-full bg-gradient-to-b from-transparent via-jn-info/80 to-transparent" />
          </m.div>
        )}
      </Presence>

      <m.div
        animate={{ scale: scaleFactor, opacity: opacityFactor }}
        transition={{ scale: SPRING.liquidSettle, opacity: CONTENT_SWAP }}
        className="relative z-20 flex w-full items-center justify-center"
      >
        {scene === "route" ? (
          <TutorialSceneRoute
            linkage={linkage}
            beatId={beatId}
            subPhase={subPhase}
            reduced={reduced}
            calmMode={calmMode}
            manualPokeExpr={manualPokeExpr}
            onPoke={handleManualBotPoke}
          />
        ) : scene === "warn" ? (
          <TutorialSceneWarn
            linkage={linkage}
            beatId={beatId}
            subPhase={subPhase}
            warnAt={warnAt}
            reduced={reduced}
            calmMode={calmMode}
            manualSwitched={manualSwitched}
            onSwitch={() => {
              setManualSwitched(true)
              onUserInteract?.(t("已体验一键改用 · 优先切往 Codex"))
            }}
          />
        ) : scene === "dock" ? (
          <TutorialSceneDock
            settings={settings}
            linkage={linkage}
            beatId={beatId}
            subPhase={subPhase}
            reduced={reduced}
            calmMode={calmMode}
          />
        ) : scene === "theater" ? (
          <TutorialSceneTheater
            linkage={linkage}
            beatId={beatId}
            subPhase={subPhase}
            reduced={reduced}
            calmMode={calmMode}
            manualPokeExpr={manualPokeExpr}
            onPoke={handleManualBotPoke}
          />
        ) : (
          <TutorialSceneOrb
            linkage={linkage}
            beatId={beatId}
            subPhase={subPhase}
            reduced={reduced}
            calmMode={calmMode}
            manualFlipCount={manualFlipCount}
            onOrbClick={handleManualOrbClick}
          />
        )}
      </m.div>
    </div>
  )
}
