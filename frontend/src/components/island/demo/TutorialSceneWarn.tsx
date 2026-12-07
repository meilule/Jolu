import { useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import type { IslandLinkageDto } from "@/lib/api"
import type { BotExpr } from "@/lib/botExpression"
import type { TutorialBeatId } from "@/lib/islandDemoModel"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { Icon } from "@/icons"
import { AnimatedNumber, m, Presence, SPRING } from "@/motion"
import { Bot } from "../Bot"
import { BUBBLE_SHELL_STYLE, CAPSULE_SHELL_STYLE, demoRings } from "./demoShared"
import { DemoCursor } from "./tutorialPrimitives"

/** 幕 2：额度预警（rising / alert / fallback） */
export function TutorialSceneWarn({
  linkage,
  beatId,
  subPhase,
  warnAt,
  reduced,
  calmMode,
  manualSwitched,
  onSwitch,
}: {
  linkage: IslandLinkageDto
  beatId: TutorialBeatId
  subPhase: 0 | 1 | 2
  warnAt: number
  reduced: boolean
  calmMode: boolean
  manualSwitched: boolean
  onSwitch: () => void
}) {
  const { t } = useI18n()
  const fallbackOn = Boolean(linkage.quota_suggest_fallback)
  const feedbackOn = Boolean(linkage.route_feedback)
  const risingPct = subPhase === 0 ? Math.max(45, warnAt - 22) : subPhase === 1 ? Math.max(58, warnAt - 6) : warnAt
  const currentPct = beatId === "rising" ? risingPct : warnAt
  const isOverThreshold = currentPct >= warnAt
  const switched = manualSwitched || (beatId === "fallback" && fallbackOn && subPhase === 2)
  const cursorOnFallback = beatId === "fallback" && fallbackOn && subPhase >= 1

  const expr: BotExpr = switched ? "happy" : isOverThreshold ? "worry" : "work"

  return (
    <div className="relative flex w-full items-center justify-center">
      <div className="relative flex flex-wrap items-center justify-center gap-3">
        <m.div
          layout={!reduced}
          transition={{ layout: SPRING.island }}
          style={CAPSULE_SHELL_STYLE}
          className={cn(
            "relative flex h-[56px] items-center gap-2.5 rounded-full border pl-1.5 pr-5 transition-colors duration-300",
            switched
              ? "border-jn-primary/65"
              : isOverThreshold
                ? "border-jn-warning/80"
                : "border-jn-primary/45",
          )}
        >
          <Bot
            size={42}
            ringWidth={2.8}
            ringGap={1.6}
            rings={demoRings(!switched && isOverThreshold, switched ? 24 : currentPct, 62)}
            expr={expr}
            reduced={calmMode}
          />

          {switched ? (
            <div className="flex items-center gap-2 whitespace-nowrap">
              <Icon name="check" size="sm" className="text-jn-primary" />
              <PlatformLogo platform="codex" size={16} className="!text-white" />
              <span className="text-[13px] font-bold text-jn-primary">{t("已改用 Codex · 余量 76%")}</span>
            </div>
          ) : (
            <div className="flex items-center gap-2 whitespace-nowrap">
              <AnimatedNumber
                value={currentPct}
                format={(v) => t("5h 额度 {percent}%", { percent: Math.round(v) })}
                className={cn(
                  "tnum font-mono text-[13px] font-bold",
                  isOverThreshold ? "text-jn-warning" : "text-white",
                )}
              />
              <span
                className={cn(
                  "rounded-full px-2.5 py-0.5 text-[11px] font-semibold",
                  isOverThreshold
                    ? "bg-jn-warning/20 text-jn-warning"
                    : "bg-jn-primary/20 text-jn-primary",
                )}
              >
                {isOverThreshold ? (feedbackOn ? t("已达预警阈值") : t("静态水位提醒")) : t("用量上升中")}
              </span>
            </div>
          )}
        </m.div>

        {/* 接替来源推荐气泡（带虚拟光标演示点击「改用」，用户也可亲手点） */}
        <Presence mode="popLayout" initial={false}>
          {beatId === "fallback" && fallbackOn && !switched && (
            <m.button
              key="fallback-bubble"
              type="button"
              onClick={onSwitch}
              initial={reduced ? false : { opacity: 0, x: -20, scale: 0.82 }}
              animate={{ opacity: 1, x: 0, scale: 1 }}
              exit={reduced ? undefined : { opacity: 0, x: 12, scale: 0.85 }}
              transition={SPRING.island}
              style={{ ...BUBBLE_SHELL_STYLE, borderRadius: 21 }}
              className="flex h-[42px] cursor-pointer items-center gap-2 border border-jn-warning/55 pl-3.5 pr-2 text-xs font-semibold"
            >
              <Icon name="shuffle" size="sm" className="text-jn-warning" />
              <span className="whitespace-nowrap">{t("同分组推荐 Codex · 余 76%")}</span>
              <span className="inline-flex h-6 items-center rounded-full bg-jn-primary px-2.5 text-[11px] font-bold text-jn-on-primary">
                {t("改用")}
              </span>
            </m.button>
          )}
        </Presence>
      </div>

      <DemoCursor
        show={cursorOnFallback}
        x={switched ? 154 : 168}
        y={subPhase === 1 ? 8 : 14}
        pressing={subPhase === 1}
        rippleKey={subPhase === 1 ? 1 : 0}
        label={subPhase === 1 ? t("点击「改用」") : t("已切至余量来源")}
        reduced={reduced}
      />
    </div>
  )
}
