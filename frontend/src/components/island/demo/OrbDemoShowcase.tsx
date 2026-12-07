import { useEffect, useRef, useState } from "react"
import { useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import type { IslandLinkageDto } from "@/lib/api"
import type { BotExpr } from "@/lib/botExpression"
import { playOrbChimeSound, playOrbPopSound } from "@/lib/botOrbAudio"
import type { DemoSpotlightCue } from "@/lib/islandDemoModel"
import { Icon } from "@/icons"
import { EASE, m, Presence, SPRING } from "@/motion"
import { Bot } from "../Bot"
import { BUBBLE_SHELL_STYLE, CAPSULE_SHELL_STYLE, CelebrationSparks, demoRings } from "./demoShared"

/**
 * 独立 Bot 圆球活体演示子舞台（同时服务一级页卡片与二级页调音台）：
 * 直观呈现 4 个核心开关（拖出总开关、互动音效、触摸彩蛋、靠边半隐）的实际差异。
 */
export function OrbDemoShowcase({
  linkage,
  calmMode,
  compact = false,
  spotlightAction,
  spotlightTick,
  onHint,
}: {
  linkage: IslandLinkageDto
  calmMode: boolean
  compact?: boolean
  spotlightAction?: DemoSpotlightCue["action"] | null
  spotlightTick?: number
  onHint?: (text: string) => void
}) {
  const { t } = useI18n()
  const orbEnabled = Boolean(linkage.bot_orb_enabled)
  const soundEnabled = orbEnabled && Boolean(linkage.bot_orb_sound) && !calmMode
  const touchEnabled = orbEnabled && Boolean(linkage.bot_orb_touch_play)
  const autoHideEnabled = orbEnabled && Boolean(linkage.bot_orb_auto_hide)

  const [orbHover, setOrbHover] = useState(false)
  const [flipCount, setFlipCount] = useState(0)
  const [happyBurst, setHappyBurst] = useState(false)
  const [soundPulseSeq, setSoundPulseSeq] = useState(0)
  const [autoEdgePeek, setAutoEdgePeek] = useState(false)
  const burstTimer = useRef(0)

  useEffect(() => () => window.clearTimeout(burstTimer.current), [])

  useEffect(() => {
    if (!spotlightTick || !spotlightAction) return
    if (spotlightAction === "orb_touch" && touchEnabled) {
      setFlipCount((c) => c + 1)
      setHappyBurst(true)
      window.clearTimeout(burstTimer.current)
      burstTimer.current = window.setTimeout(() => setHappyBurst(false), 1600)
    } else if (spotlightAction === "orb_sound" && soundEnabled) {
      setSoundPulseSeq((s) => s + 1)
      playOrbPopSound(false)
    } else if (spotlightAction === "orb_auto_hide") {
      setAutoEdgePeek(autoHideEnabled)
    }
  }, [spotlightTick, spotlightAction, touchEnabled, soundEnabled, autoHideEnabled])

  useEffect(() => {
    if (!autoHideEnabled) {
      setAutoEdgePeek(false)
      return
    }
    if (spotlightAction === "orb_auto_hide") return
    if (calmMode) {
      setAutoEdgePeek(true)
      return
    }
    const timer = window.setInterval(() => {
      setAutoEdgePeek((prev) => !prev)
    }, 2400)
    return () => window.clearInterval(timer)
  }, [autoHideEnabled, spotlightAction, calmMode])

  const triggerOrbTap = (event: React.MouseEvent) => {
    event.stopPropagation()
    if (!orbEnabled) return
    if (!touchEnabled) {
      onHint?.(t("触摸彩蛋已关闭 · 仅拖拽与 360° 轮盘"))
      return
    }
    setFlipCount((c) => c + 1)
    setHappyBurst(true)
    if (soundEnabled) {
      setSoundPulseSeq((s) => s + 1)
      playOrbChimeSound(false)
    }
    onHint?.(t("触摸彩蛋 · 摸头杀 / 360° 翻滚 ✨"))
    window.clearTimeout(burstTimer.current)
    burstTimer.current = window.setTimeout(() => setHappyBurst(false), 1500)
  }

  const peekingAtEdge = autoHideEnabled && autoEdgePeek && !orbHover && !happyBurst
  const orbExpr: BotExpr = happyBurst ? "happy" : peekingAtEdge ? "peek" : "work"
  const orbDim = compact ? 48 : 56
  const botSize = compact ? 38 : 44

  return (
    <div className="relative flex w-full items-center justify-center gap-3">
      <m.div
        layout={!calmMode}
        transition={{ layout: SPRING.island }}
        style={CAPSULE_SHELL_STYLE}
        className={cn(
          "relative flex items-center gap-2 rounded-full border border-jn-primary/45 pl-1.5 pr-3.5",
          compact ? "h-11" : "h-[50px]",
        )}
      >
        {orbEnabled ? (
          <span
            aria-hidden
            className={cn(
              "grid shrink-0 place-items-center rounded-full border border-dashed border-jn-primary/55 bg-black/25 text-jn-primary/75",
              compact ? "size-8" : "size-9",
            )}
          >
            <Icon name="dock" size="xs" />
          </span>
        ) : (
          <Bot
            size={compact ? 34 : 38}
            ringWidth={2.4}
            ringGap={1.4}
            rings={demoRings(false)}
            expr="idle"
            reduced={calmMode}
          />
        )}
        <div className="flex flex-col leading-tight">
          <span className={cn("font-semibold", compact ? "text-[11px]" : "text-xs")}>
            {orbEnabled ? t("Bot 外出中") : t("独立圆球已关闭")}
          </span>
          <span className="text-[10px] opacity-65">
            {orbEnabled ? t("拖回 60px 自动磁吸") : t("Bot 常驻主胶囊内")}
          </span>
        </div>
      </m.div>

      <Presence mode="popLayout" initial={false}>
        {orbEnabled && (
          <m.div
            key="orb-detached-unit"
            initial={calmMode ? false : { opacity: 0, x: -24, scale: 0.72, filter: "blur(5px)" }}
            animate={{ opacity: 1, x: 0, scale: 1, filter: "blur(0px)" }}
            exit={calmMode ? undefined : { opacity: 0, x: -28, scale: 0.65, filter: "blur(5px)" }}
            transition={SPRING.island}
            className="relative flex items-center gap-3"
          >
            <svg width={compact ? 26 : 36} height="16" viewBox="0 0 36 16" className="shrink-0 overflow-visible" aria-hidden>
              <line
                x1="2"
                y1="8"
                x2="34"
                y2="8"
                stroke="var(--pn-capsule-green)"
                strokeOpacity="0.55"
                strokeWidth="2"
                strokeDasharray="4 4"
                strokeLinecap="round"
              />
            </svg>

            <div
              onMouseEnter={() => setOrbHover(true)}
              onMouseLeave={() => setOrbHover(false)}
              onClick={triggerOrbTap}
              className="relative flex cursor-pointer items-center justify-center px-3 py-2"
            >
              <m.div
                aria-hidden
                animate={
                  calmMode
                    ? undefined
                    : {
                        rotate: 360,
                        scale: orbHover ? 1.08 : 1,
                        opacity: orbHover ? 0.9 : 0.45,
                      }
                }
                transition={{
                  rotate: { duration: 18, repeat: Infinity, ease: "linear" },
                  scale: SPRING.tactile,
                  opacity: { duration: 0.2 },
                }}
                style={{ width: orbDim + 22, height: orbDim + 22 }}
                className="pointer-events-none absolute rounded-full border border-dashed border-jn-primary/35"
              >
                {[0, 60, 120, 180, 240, 300].map((deg) => (
                  <span
                    key={deg}
                    style={{ transform: `rotate(${deg}deg) translateY(-${(orbDim + 22) / 2}px)` }}
                    className="absolute left-1/2 top-1/2 -ml-[2.5px] -mt-[2.5px] size-[5px] rounded-full bg-jn-primary/75"
                  />
                ))}
              </m.div>

              <Presence initial={false}>
                {soundEnabled && (soundPulseSeq > 0 || !compact) && (
                  <m.span
                    key={`wave-${soundPulseSeq}`}
                    aria-hidden
                    initial={{ scale: 0.9, opacity: 0.7 }}
                    animate={{ scale: 1.55, opacity: 0 }}
                    transition={{
                      duration: soundPulseSeq > 0 ? 0.9 : 2.1,
                      repeat: soundPulseSeq > 0 ? 1 : Infinity,
                      ease: "easeOut",
                    }}
                    style={{ width: orbDim, height: orbDim }}
                    className="pointer-events-none absolute rounded-full border border-jn-primary/60"
                  />
                )}
              </Presence>

              <m.div
                key={`flip-${flipCount}`}
                initial={flipCount > 0 && !calmMode ? { rotate: 0, scale: 1.08 } : false}
                animate={{
                  rotate: flipCount > 0 && !calmMode ? 360 : 0,
                  x: peekingAtEdge ? 14 : 0,
                  y: calmMode || peekingAtEdge ? 0 : [0, -3.5, 0],
                  opacity: peekingAtEdge ? 0.76 : 1,
                }}
                transition={{
                  rotate: { duration: 0.55, ease: EASE.standard },
                  x: SPRING.island,
                  opacity: { duration: 0.25 },
                  y: calmMode || peekingAtEdge ? { duration: 0.2 } : { duration: 2.6, repeat: Infinity, ease: "easeInOut" },
                }}
                style={{ ...CAPSULE_SHELL_STYLE, width: orbDim, height: orbDim }}
                className="relative grid aspect-square place-items-center rounded-full border border-jn-primary/60"
              >
                <CelebrationSparks show={happyBurst} reduced={calmMode} leftClass="left-2" />
                <Bot
                  size={botSize}
                  ringWidth={2.5}
                  ringGap={1.5}
                  rings={demoRings(false)}
                  expr={orbExpr}
                  reduced={calmMode}
                  pokeable={touchEnabled}
                />
              </m.div>

              <Presence initial={false}>
                {autoHideEnabled && (
                  <m.span
                    key="orb-edge-rail"
                    aria-hidden
                    initial={calmMode ? false : { opacity: 0, x: 6 }}
                    animate={{ opacity: peekingAtEdge ? 0.95 : 0.4, x: 0 }}
                    exit={calmMode ? undefined : { opacity: 0, x: 6 }}
                    transition={SPRING.liquidSettle}
                    className="pointer-events-none absolute -right-1 top-1/2 h-14 w-1 -translate-y-1/2 rounded-full bg-jn-info/70"
                  />
                )}
              </Presence>
            </div>

            {!compact && (
              <div
                style={{ ...BUBBLE_SHELL_STYLE, borderRadius: 18 }}
                className="flex h-[38px] items-center gap-2 border border-white/15 px-3 text-[11.5px] font-semibold"
              >
                <Icon
                  name={peekingAtEdge ? "eyeOff" : soundEnabled ? "bell" : "bellOff"}
                  size="xs"
                  className={peekingAtEdge ? "text-jn-info" : soundEnabled ? "text-jn-primary" : "opacity-60"}
                />
                <span className="whitespace-nowrap">
                  {peekingAtEdge
                    ? t("贴边 / 全屏自动半隐")
                    : touchEnabled
                      ? t("点圆球试翻滚 · 长按 360° 轮盘")
                      : t("长按呼出 360° 轮盘")}
                </span>
              </div>
            )}
          </m.div>
        )}
      </Presence>
    </div>
  )
}
