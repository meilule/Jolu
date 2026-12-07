import { useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import type { IslandLinkageDto } from "@/lib/api"
import type { BotExpr } from "@/lib/botExpression"
import type { TutorialBeatId } from "@/lib/islandDemoModel"
import { Icon } from "@/icons"
import { EASE, m, Presence, SPRING } from "@/motion"
import { Bot } from "../Bot"
import { CAPSULE_SHELL_STYLE, CONTENT_SWAP, demoRings } from "./demoShared"
import { ConfettiBurst, DemoCursor, MiniOrbWheelPreview } from "./tutorialPrimitives"

interface OrbCursorState {
  show: boolean
  x: number
  y: number
  pressing: boolean
  ripple: number
  label: string
}

function resolveOrbCursor(
  beatId: TutorialBeatId,
  subPhase: 0 | 1 | 2,
  orbOn: boolean,
  soundOn: boolean,
  touchOn: boolean,
  t: (key: string) => string,
): OrbCursorState {
  if (beatId === "pull_out") {
    if (!orbOn) return { show: true, x: -68, y: 8, pressing: subPhase === 1, ripple: 0, label: t("总开关已关闭") }
    if (subPhase === 0) return { show: true, x: -102, y: 6, pressing: true, ripple: 0, label: t("按住 Bot 头像") }
    if (subPhase === 1) return { show: true, x: -46, y: 14, pressing: true, ripple: 0, label: t("拉出弹性丝 ≥ 36px") }
    return { show: true, x: 96, y: 16, pressing: false, ripple: 2, label: soundOn ? t("啵！脱壳独立悬浮") : t("脱壳独立悬浮") }
  }
  if (beatId === "wheel_360" && orbOn) {
    if (subPhase === 0) return { show: true, x: 6, y: 8, pressing: true, ripple: 0, label: t("长按圆球 380ms") }
    if (subPhase === 1) return { show: true, x: 56, y: -16, pressing: true, ripple: 0, label: t("滑选 360° 圆形功能") }
    return { show: true, x: 6, y: -50, pressing: false, ripple: 3, label: t("滚轮切 3 盘 · 点中心关") }
  }
  if (beatId === "touch_play" && orbOn) {
    if (!touchOn) return { show: true, x: 10, y: 8, pressing: false, ripple: subPhase, label: t("触摸彩蛋已关闭") }
    if (subPhase === 0) return { show: true, x: -10, y: -12, pressing: true, ripple: 0, label: t("轻揉 600ms 摸头杀") }
    if (subPhase === 1) return { show: true, x: 8, y: 4, pressing: false, ripple: 2, label: t("连点 3 次！") }
    return { show: true, x: 12, y: 10, pressing: false, ripple: 3, label: t("360° 翻滚 ✨") }
  }
  if (beatId === "edge_and_recall" && orbOn) {
    if (subPhase === 1) return { show: true, x: -48, y: 10, pressing: true, ripple: 0, label: t("拖入 60px 磁吸圈") }
    if (subPhase === 2) return { show: true, x: -82, y: 12, pressing: false, ripple: 4, label: t("咻！磁吸回巢") }
  }
  return { show: false, x: 0, y: 0, pressing: false, ripple: 0, label: "" }
}

/** 幕 5：独立 Bot 圆球（pull_out / wheel_360 / touch_play / edge_and_recall） */
export function TutorialSceneOrb({
  linkage,
  beatId,
  subPhase,
  reduced,
  calmMode,
  manualFlipCount,
  onOrbClick,
}: {
  linkage: IslandLinkageDto
  beatId: TutorialBeatId
  subPhase: 0 | 1 | 2
  reduced: boolean
  calmMode: boolean
  manualFlipCount: number
  onOrbClick: () => void
}) {
  const { t } = useI18n()
  const orbOn = Boolean(linkage.bot_orb_enabled)
  const soundOn = orbOn && Boolean(linkage.bot_orb_sound) && !calmMode
  const touchOn = orbOn && Boolean(linkage.bot_orb_touch_play)
  const autoHideOn = orbOn && Boolean(linkage.bot_orb_auto_hide)

  const isPullBeat = beatId === "pull_out"
  const isStretching = isPullBeat && orbOn && subPhase === 1
  const isDetachedInPull = isPullBeat && orbOn && subPhase === 2

  const isWheelBeat = beatId === "wheel_360" && orbOn
  const wheelOpen = isWheelBeat && subPhase >= 1
  const wheelActiveSlot = isWheelBeat && subPhase === 2 ? 0 : isWheelBeat && subPhase === 1 ? 1 : -1
  const wheelDeckLabel = subPhase === 2 ? t("桌宠互动盘 · 2/3") : t("AI 效能盘 · 1/3")

  const isTouchBeat = beatId === "touch_play" && orbOn
  const isPettingDemo = isTouchBeat && touchOn && subPhase === 0
  const isFlippingDemo = isTouchBeat && touchOn && subPhase === 2

  const isEdgeRecallBeat = beatId === "edge_and_recall" && orbOn
  const isPeekingEdge = isEdgeRecallBeat && autoHideOn && subPhase === 0
  const isInMagnetZone = isEdgeRecallBeat && subPhase === 1
  const isRecalledBack = isEdgeRecallBeat && subPhase === 2

  const showStandaloneOrb = orbOn && !isRecalledBack && (!isPullBeat || subPhase >= 2)
  const capsuleHasBot = !orbOn || isRecalledBack || (isPullBeat && subPhase < 2)
  const showCapsuleInOrbScene = !isWheelBeat && !isTouchBeat

  const orbX = isWheelBeat || isTouchBeat
    ? 0
    : isEdgeRecallBeat
      ? subPhase === 0
        ? autoHideOn
          ? 156
          : 122
        : -58
      : 96
  const orbY = isStretching ? 6 : wheelOpen ? 12 : 0

  const orbExpr: BotExpr =
    isPettingDemo || isFlippingDemo
      ? "happy"
      : isPeekingEdge
        ? "peek"
        : isInMagnetZone
          ? "surprise"
          : "work"

  const cursor = resolveOrbCursor(beatId, subPhase, orbOn, soundOn, touchOn, t)

  return (
    <div className="relative flex h-[182px] w-full items-center justify-center">
      {/* 左侧主胶囊（轮盘和触摸彩蛋步骤让出正中大舞台给独立圆球） */}
      <Presence initial={false}>
        {showCapsuleInOrbScene && (
          <m.div
            key="orb-parent-capsule"
            initial={reduced ? false : { opacity: 0, x: -24 }}
            animate={{
              opacity: 1,
              x: isPullBeat || isEdgeRecallBeat ? -78 : -96,
            }}
            exit={reduced ? undefined : { opacity: 0, x: -24 }}
            transition={SPRING.island}
            className="relative flex items-center"
          >
            {/* 60px 磁吸回巢虚线感应光圈 */}
            <Presence initial={false}>
              {isInMagnetZone && (
                <m.span
                  key="magnet-ring"
                  aria-hidden
                  initial={{ scale: 0.75, opacity: 0 }}
                  animate={{ scale: [0.96, 1.08, 0.96], opacity: 1 }}
                  exit={{ scale: 0.8, opacity: 0 }}
                  transition={{ duration: 1.1, repeat: Infinity, ease: "easeInOut" }}
                  className="pointer-events-none absolute -left-5 top-1/2 size-[92px] -translate-y-1/2 rounded-full border-2 border-dashed border-jn-primary bg-jn-primary/10"
                />
              )}
            </Presence>

            <m.div
              layout={!reduced}
              transition={{ layout: SPRING.island }}
              style={CAPSULE_SHELL_STYLE}
              className={cn(
                "relative flex h-[52px] items-center rounded-full border transition-colors",
                capsuleHasBot || isInMagnetZone ? "gap-2.5 pl-1.5 pr-4" : "px-4",
                isRecalledBack || isInMagnetZone ? "border-jn-primary" : "border-jn-primary/45",
              )}
            >
              {(capsuleHasBot || isInMagnetZone) && (
                <m.div
                  layout="position"
                  initial={reduced ? false : { scale: 0.55, opacity: 0 }}
                  animate={{ scale: 1, opacity: 1 }}
                  transition={SPRING.island}
                  className="relative grid size-[40px] shrink-0 place-items-center"
                >
                  {capsuleHasBot ? (
                    <>
                      {isStretching && (
                        <svg
                          width="72"
                          height="24"
                          viewBox="0 0 72 24"
                          className="pointer-events-none absolute left-5 top-1/2 -translate-y-1/2 overflow-visible"
                          aria-hidden
                        >
                          <line
                            x1="0"
                            y1="12"
                            x2="48"
                            y2="16"
                            stroke="var(--pn-capsule-green)"
                            strokeWidth="4"
                            strokeOpacity="0.8"
                            strokeLinecap="round"
                          />
                        </svg>
                      )}
                      <m.div
                        animate={{
                          x: isStretching ? 44 : 0,
                          y: isStretching ? 4 : 0,
                          scale: isStretching ? 1.14 : 1,
                        }}
                        transition={SPRING.island}
                      >
                        <Bot
                          size={38}
                          ringWidth={2.5}
                          ringGap={1.5}
                          rings={demoRings(false)}
                          expr={isRecalledBack ? "happy" : isStretching ? "drag" : "work"}
                          reduced={calmMode}
                        />
                      </m.div>
                    </>
                  ) : (
                    <span
                      aria-hidden
                      className="grid size-9 place-items-center rounded-full border border-dashed border-jn-primary bg-jn-primary/15 text-jn-primary shadow-[0_0_12px_rgba(61,214,140,0.3)]"
                    >
                      <Icon name="dock" size="xs" />
                    </span>
                  )}
                </m.div>
              )}

              <m.div layout="position" transition={SPRING.island} className="flex flex-col whitespace-nowrap leading-tight">
                <span className="text-xs font-semibold">
                  {!orbOn
                    ? t("独立圆球已关闭")
                    : isRecalledBack
                      ? t("已回归原位 ✓")
                      : isInMagnetZone
                        ? t("预扩展迎接归巢")
                        : isStretching
                          ? t("拉丝脱壳中…")
                          : capsuleHasBot
                            ? t("按住 Bot 拖出")
                            : t("胶囊已动态缩窄")}
                </span>
                <span className="text-[10px] opacity-65">
                  {!orbOn
                    ? t("Bot 常驻主胶囊")
                    : isInMagnetZone
                      ? t("松手即回归左侧原位")
                      : !capsuleHasBot
                        ? t("不留空洞 · 拖近自动张开")
                        : t("60px 磁吸回巢")}
                </span>
              </m.div>
            </m.div>
          </m.div>
        )}
      </Presence>

      {/* 脱壳后的弹性牵引示意虚线 */}
      <Presence initial={false}>
        {isDetachedInPull && (
          <m.svg
            key="pull-snap-tether"
            width="74"
            height="18"
            viewBox="0 0 74 18"
            initial={{ opacity: 0.85, scaleX: 1 }}
            animate={{ opacity: 0.45, scaleX: 1 }}
            exit={{ opacity: 0 }}
            className="pointer-events-none absolute left-1/2 top-1/2 -translate-x-5 -translate-y-1/2 overflow-visible"
            aria-hidden
          >
            <line
              x1="0"
              y1="9"
              x2="68"
              y2="9"
              stroke="var(--pn-capsule-green)"
              strokeWidth="2"
              strokeDasharray="4 5"
              strokeLinecap="round"
            />
          </m.svg>
        )}
      </Presence>

      {/* 1:1 绝对正圆独立 Bot 圆球 + 360° 轮盘 + 音波波纹 + 触摸翻滚 */}
      <Presence initial={false}>
        {showStandaloneOrb && (
          <m.div
            key="tutorial-standalone-orb"
            initial={reduced ? false : { opacity: 0, scale: 0.45, x: -30, y: 8 }}
            animate={{
              opacity: isPeekingEdge ? 0.78 : 1,
              scale: isInMagnetZone ? 0.88 : 1,
              x: orbX,
              y: orbY,
            }}
            exit={reduced ? undefined : { opacity: 0, scale: 0.35, x: -78, y: 0 }}
            transition={SPRING.orbPop ?? SPRING.island}
            className="absolute left-1/2 top-1/2 z-20 -ml-[30px] -mt-[30px]"
          >
            <MiniOrbWheelPreview
              open={wheelOpen}
              activeSlotIndex={wheelActiveSlot}
              deckLabel={wheelDeckLabel}
              reduced={reduced}
            />

            <Presence initial={false}>
              {isWheelBeat && subPhase === 0 && !reduced && (
                <m.span
                  key="wheel-hold-ring"
                  aria-hidden
                  initial={{ scale: 0.85, opacity: 0.9 }}
                  animate={{ scale: 1.38, opacity: 0.2 }}
                  exit={{ opacity: 0 }}
                  transition={{ duration: 0.85, repeat: Infinity, ease: "easeOut" }}
                  className="pointer-events-none absolute -inset-1.5 rounded-full border-2 border-jn-primary"
                />
              )}
            </Presence>

            <Presence initial={false}>
              {soundOn && (isDetachedInPull || isFlippingDemo) && (
                <m.span
                  key={`orb-sonic-${beatId}-${subPhase}`}
                  aria-hidden
                  initial={{ scale: 0.95, opacity: 0.8 }}
                  animate={{ scale: 1.75, opacity: 0 }}
                  transition={{ duration: 0.95, repeat: 1, ease: "easeOut" }}
                  className="pointer-events-none absolute inset-0 rounded-full border-2 border-jn-primary/70"
                />
              )}
            </Presence>

            <m.div
              key={`orb-spin-${isFlippingDemo ? "demo" : "idle"}-${manualFlipCount}`}
              onClick={onOrbClick}
              initial={(isFlippingDemo || manualFlipCount > 0) && !calmMode ? { rotate: 0, scale: 1.1 } : false}
              animate={{
                rotate: (isFlippingDemo || manualFlipCount > 0) && !calmMode ? 360 : 0,
                y: calmMode || isPeekingEdge || wheelOpen ? 0 : [0, -3.5, 0],
              }}
              transition={{
                rotate: { duration: 0.6, ease: EASE.standard },
                y: calmMode || isPeekingEdge || wheelOpen ? { duration: 0.2 } : { duration: 2.5, repeat: Infinity, ease: "easeInOut" },
              }}
              style={CAPSULE_SHELL_STYLE}
              className="relative z-20 grid size-[60px] aspect-square cursor-pointer place-items-center rounded-full border border-jn-primary/65"
            >
              <ConfettiBurst show={isFlippingDemo || isPettingDemo} reduced={calmMode} />
              <Bot
                size={48}
                ringWidth={2.6}
                ringGap={1.5}
                rings={demoRings(false)}
                expr={orbExpr}
                reduced={calmMode}
                pokeable={touchOn}
              />
            </m.div>

            <Presence initial={false}>
              {(isPettingDemo || isFlippingDemo || isPeekingEdge || (isEdgeRecallBeat && !autoHideOn && subPhase === 0)) && (
                <m.span
                  key={`orb-bubble-${beatId}-${subPhase}`}
                  initial={reduced ? false : { opacity: 0, y: 6, scale: 0.9 }}
                  animate={{ opacity: 1, y: 0, scale: 1 }}
                  exit={reduced ? undefined : { opacity: 0, y: 4, scale: 0.9 }}
                  transition={CONTENT_SWAP}
                  className="pointer-events-none absolute -top-9 left-1/2 -translate-x-1/2 whitespace-nowrap rounded-full border border-jn-mint-2 bg-jn-surface/95 px-2.5 py-0.5 text-[10.5px] font-semibold text-jn-primary-ink shadow-sm"
                >
                  {isPettingDemo
                    ? t("呼噜呼噜～好舒服 ✨")
                    : isFlippingDemo
                      ? t("嘿咻！360° 翻滚 ✨")
                      : isPeekingEdge
                        ? t("靠边 / 全屏自动半隐")
                        : t("半隐已关 · 完整悬浮")}
                </m.span>
              )}
            </Presence>
          </m.div>
        )}
      </Presence>

      {!orbOn && (beatId === "wheel_360" || beatId === "touch_play" || beatId === "edge_and_recall") && (
        <span className="pointer-events-none absolute bottom-1 rounded-full border border-jn-line bg-jn-surface/95 px-3 py-1 text-[11px] font-medium text-jn-text-3">
          {t("开启下方「允许拖出独立圆球」即可解锁完整独立圆球交互演示")}
        </span>
      )}

      <DemoCursor
        show={cursor.show}
        x={cursor.x}
        y={cursor.y}
        pressing={cursor.pressing}
        rippleKey={cursor.ripple}
        label={cursor.label}
        reduced={reduced}
      />
    </div>
  )
}
