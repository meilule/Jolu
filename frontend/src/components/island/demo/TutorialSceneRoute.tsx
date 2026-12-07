import { useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import type { IslandLinkageDto } from "@/lib/api"
import type { BotExpr } from "@/lib/botExpression"
import type { TutorialBeatId } from "@/lib/islandDemoModel"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { Icon } from "@/icons"
import { AnimatedNumber, m, Presence, SPRING } from "@/motion"
import { Bot } from "../Bot"
import { BUBBLE_SHELL_STYLE, CAPSULE_SHELL_STYLE, CONTENT_SWAP, demoRings, StackedToolBadge } from "./demoShared"

/** 幕 1：写入流向（stream / stack / reroute） */
export function TutorialSceneRoute({
  linkage,
  beatId,
  subPhase,
  reduced,
  calmMode,
  manualPokeExpr,
  onPoke,
}: {
  linkage: IslandLinkageDto
  beatId: TutorialBeatId
  subPhase: 0 | 1 | 2
  reduced: boolean
  calmMode: boolean
  manualPokeExpr: BotExpr | null
  onPoke: () => void
}) {
  const { t } = useI18n()
  const flowOn = Boolean(linkage.show_route_flow)
  const stackOn = flowOn && Boolean(linkage.multi_tool_stack)
  const feedbackOn = Boolean(linkage.route_feedback)
  const isRerouting = beatId === "reroute" && feedbackOn && subPhase === 1
  const isRecovered = beatId === "reroute" && feedbackOn && subPhase === 2
  const tokenVal = subPhase === 0 ? 124 : subPhase === 1 ? 186 : 242
  const stackCount = beatId === "stack" && stackOn ? (subPhase === 0 ? 1 : subPhase === 1 ? 2 : 3) : stackOn ? 2 : 1

  const expr: BotExpr =
    manualPokeExpr ??
    (isRerouting ? "relay" : isRecovered ? "happy" : flowOn ? "work" : "idle")

  return (
    <div className="relative flex w-full flex-col items-center justify-center gap-3">
      <div className="flex flex-wrap items-center justify-center gap-3">
        <m.div
          layout={!reduced}
          onClick={onPoke}
          whileHover={reduced ? undefined : { scale: 1.02 }}
          whileTap={reduced ? undefined : { scale: 0.97 }}
          transition={{ layout: SPRING.island }}
          style={CAPSULE_SHELL_STYLE}
          className={cn(
            "relative flex h-[56px] cursor-pointer items-center gap-2.5 rounded-full border pl-1.5 pr-5 transition-colors duration-300",
            isRerouting ? "border-jn-warning/80" : "border-jn-primary/50",
          )}
        >
          <Bot
            size={42}
            ringWidth={2.8}
            ringGap={1.6}
            rings={demoRings(false, 42, 64)}
            expr={expr}
            reduced={calmMode}
            pokeable={linkage.poke_reaction}
          />

          <Presence mode="popLayout" initial={false}>
            <m.div
              key={`${isRerouting ? "rr" : isRecovered ? "rec" : flowOn ? `flow-${stackCount}` : "min"}`}
              initial={reduced ? false : { opacity: 0, filter: "blur(4px)", x: 6 }}
              animate={{ opacity: 1, filter: "blur(0px)", x: 0 }}
              exit={reduced ? undefined : { opacity: 0, filter: "blur(4px)", x: -6 }}
              transition={CONTENT_SWAP}
              className="flex items-center gap-2 whitespace-nowrap"
            >
              {isRerouting ? (
                <>
                  <Icon name="warning" size="sm" className="text-jn-warning" />
                  <span className="text-[13px] font-bold text-jn-warning">{t("上游 429 限流 · 已自动改道")}</span>
                  <span className="inline-flex items-center gap-1 rounded-full bg-jn-primary/20 px-2.5 py-0.5 text-[11px] font-semibold text-jn-primary">
                    <PlatformLogo platform="codex" size={13} className="!text-white" />
                    Codex
                  </span>
                </>
              ) : isRecovered ? (
                <>
                  <Icon name="check" size="sm" className="text-jn-primary" />
                  <PlatformLogo platform="codex" size={16} className="!text-white" />
                  <span className="text-[13px] font-semibold">{t("已稳定切至 Codex 通道")}</span>
                  <AnimatedNumber
                    value={tokenVal}
                    format={(v) => `+${(v / 10).toFixed(1)}K`}
                    className="tnum font-mono text-sm font-bold text-jn-primary"
                  />
                </>
              ) : flowOn ? (
                <>
                  <div className="flex items-center">
                    <StackedToolBadge platform="claude" size="md" />
                    {stackCount >= 2 && <StackedToolBadge platform="codex" size="md" stacked animateIn reduced={reduced} />}
                    {stackCount >= 3 && <StackedToolBadge platform="gemini" size="md" stacked animateIn reduced={reduced} />}
                  </div>

                  {/* 流动数据脉冲箭头 */}
                  <span className="relative inline-flex w-7 items-center justify-center overflow-hidden">
                    <Icon name="arrowRight" size="sm" className="opacity-55" />
                    {!calmMode && (
                      <m.i
                        aria-hidden
                        animate={{ x: [-12, 12], opacity: [0, 1, 0] }}
                        transition={{ duration: 1.1, repeat: Infinity, ease: "easeInOut" }}
                        className="absolute size-1.5 rounded-full bg-jn-primary shadow-[0_0_6px_var(--pn-capsule-green)]"
                      />
                    )}
                  </span>

                  <span className="inline-flex h-7 items-center gap-1.5 rounded-full bg-white/12 px-2.5 text-xs font-semibold">
                    <i className="size-1.5 rounded-full bg-jn-primary" />
                    {t("主力分组 · Momo")}
                  </span>
                  <AnimatedNumber
                    value={tokenVal}
                    format={(v) => `+${(v / 10).toFixed(1)}K`}
                    className="tnum font-mono text-sm font-bold"
                  />
                </>
              ) : (
                <>
                  <span className="text-[13px] font-semibold">Momo</span>
                  <span className="tnum font-mono text-xs opacity-70">{t("今日 1.86M")}</span>
                </>
              )}
            </m.div>
          </Presence>
        </m.div>

        {/* 右侧伴随信息泡 */}
        <Presence mode="popLayout" initial={false}>
          {!isRerouting && (
            <m.div
              key="route-bubble"
              initial={reduced ? false : { opacity: 0, x: -16, scale: 0.85 }}
              animate={{ opacity: 1, x: 0, scale: 1 }}
              exit={reduced ? undefined : { opacity: 0, x: -16, scale: 0.85 }}
              transition={SPRING.island}
              style={{ ...BUBBLE_SHELL_STYLE, borderRadius: 21 }}
              className="flex h-[40px] items-center gap-2 border border-white/15 px-3.5 text-xs font-semibold"
            >
              <Icon
                name={beatId === "stack" && stackOn ? "layers" : "spark"}
                size="sm"
                className="text-jn-primary"
              />
              <span>
                {beatId === "stack" && stackOn
                  ? t("{count} 个 AI 工具并发写入中", { count: stackCount })
                  : beatId === "reroute" && !feedbackOn
                    ? t("改道变形已关 · 静默切换")
                    : t("今日 1.86M · 5h 余 58%")}
              </span>
            </m.div>
          )}
        </Presence>
      </div>
    </div>
  )
}
