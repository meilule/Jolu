import { useI18n } from "@/i18n"
import type { IslandLinkageDto } from "@/lib/api"
import type { BotExpr, BotProp } from "@/lib/botExpression"
import type { TutorialBeatId } from "@/lib/islandDemoModel"
import { Icon } from "@/icons"
import { m, Presence, SPRING } from "@/motion"
import { Bot } from "../Bot"
import { BUBBLE_SHELL_STYLE, CAPSULE_SHELL_STYLE, demoRings } from "./demoShared"
import { ConfettiBurst, DemoCursor } from "./tutorialPrimitives"

/** 幕 4：小剧场（props / confetti / poke / recap） */
export function TutorialSceneTheater({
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
  const propsOn = Boolean(linkage.props_theater)
  const confettiOn = Boolean(linkage.milestone_confetti)
  const pokeOn = Boolean(linkage.poke_reaction)
  const recapOn = Boolean(linkage.daily_recap)

  const showCoffee = beatId === "props" && propsOn && subPhase >= 1
  const showConfetti = beatId === "confetti" && confettiOn && subPhase >= 1
  const isPokeBeat = beatId === "poke"
  const pokeStageExpr: BotExpr | null =
    isPokeBeat && pokeOn ? (subPhase === 1 ? "happy" : subPhase === 2 ? "drag" : null) : null
  const showRecapCard = beatId === "recap" && recapOn && subPhase >= 1

  const expr: BotExpr =
    manualPokeExpr ??
    pokeStageExpr ??
    (showCoffee || showConfetti || showRecapCard ? "happy" : "idle")
  const botProp: BotProp = showCoffee ? "coffee" : "none"

  return (
    <div className="relative flex w-full flex-col items-center justify-center gap-3">
      <div className="relative flex flex-wrap items-center justify-center gap-3">
        <m.div
          layout={!reduced}
          onClick={onPoke}
          animate={{
            y: isPokeBeat && pokeOn && subPhase >= 1 && !calmMode ? -5 : 0,
          }}
          transition={{ layout: SPRING.island, y: SPRING.tactile }}
          style={CAPSULE_SHELL_STYLE}
          className="relative flex h-[56px] cursor-pointer items-center gap-2.5 rounded-full border border-jn-primary/50 pl-1.5 pr-5"
        >
          <ConfettiBurst show={showConfetti} reduced={calmMode} />

          <Bot
            size={42}
            ringWidth={2.8}
            ringGap={1.6}
            rings={demoRings(false)}
            expr={expr}
            prop={botProp}
            reduced={calmMode}
            pokeable={pokeOn}
          />

          <div className="flex items-center gap-2 whitespace-nowrap">
            {beatId === "props" ? (
              <>
                <Icon name="coffee" size="sm" className={propsOn ? "text-jn-warning" : "opacity-45"} />
                <span className="text-[13px] font-bold">
                  {propsOn ? (showCoffee ? t("深夜加班 · 递上热咖啡") : t("23:10 持续编码中…")) : t("道具小剧场已关闭")}
                </span>
              </>
            ) : beatId === "confetti" ? (
              <>
                <Icon name="celebrate" size="sm" className={confettiOn ? "text-jn-warning" : "opacity-45"} />
                <span className="tnum font-mono text-[13px] font-bold">
                  {subPhase === 0 ? t("今日 998K Token") : t("今日突破 1.00M Token")}
                </span>
                {showConfetti && (
                  <span className="rounded-full bg-jn-primary/20 px-2 py-0.5 text-[10.5px] font-semibold text-jn-primary">
                    {t("1M 勋章")}
                  </span>
                )}
              </>
            ) : beatId === "poke" ? (
              <>
                <Icon name="smile" size="sm" className={pokeOn ? "text-jn-primary" : "opacity-45"} />
                <span className="text-[13px] font-bold">
                  {!pokeOn
                    ? t("戳一戳反应已关闭")
                    : subPhase === 0
                      ? t("空闲待命中 · 试着戳我")
                      : subPhase === 1
                        ? t("单击 1× · 眨眼回应！")
                        : t("连戳 3× · 害羞挤眼 > <")}
                </span>
              </>
            ) : (
              <>
                <Icon name="trophy" size="sm" className={recapOn ? "text-jn-warning" : "opacity-45"} />
                <span className="text-[13px] font-bold">
                  {recapOn ? t("18:30 空闲 · 今日回顾已就绪") : t("今日回顾已关闭")}
                </span>
              </>
            )}
          </div>
        </m.div>

        {/* 剧场伴随气泡 */}
        <Presence mode="popLayout" initial={false}>
          {showCoffee && (
            <m.div
              key="coffee-bubble"
              initial={reduced ? false : { opacity: 0, x: -16, scale: 0.82 }}
              animate={{ opacity: 1, x: 0, scale: 1 }}
              exit={reduced ? undefined : { opacity: 0, x: -16, scale: 0.82 }}
              transition={SPRING.island}
              style={{ ...BUBBLE_SHELL_STYLE, borderRadius: 20 }}
              className="flex h-[42px] items-center gap-2 border border-white/15 px-3.5 text-xs font-semibold"
            >
              <Icon name="coffee" size="sm" className="text-jn-primary" />
              <span>{t("深夜写码辛苦啦 · 记得喝口水")}</span>
            </m.div>
          )}
        </Presence>
      </div>

      {/* 傍晚今日回顾迷你浮卡 */}
      <Presence initial={false}>
        {showRecapCard && (
          <m.div
            key="recap-card"
            initial={reduced ? false : { opacity: 0, y: -10, scale: 0.92 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={reduced ? undefined : { opacity: 0, y: -8, scale: 0.92 }}
            transition={SPRING.island}
            style={{ ...BUBBLE_SHELL_STYLE, borderRadius: 16 }}
            className="flex items-center gap-4 border border-jn-primary/45 px-4 py-2 text-xs"
          >
            <span className="inline-flex items-center gap-1.5 font-bold text-jn-primary">
              <Icon name="trophy" size="sm" />
              {t("今日回顾卡")}
            </span>
            <span className="tnum font-mono opacity-90">{t("总计 1.86M")}</span>
            <span className="opacity-70">{t("· 连续活跃 5 天")}</span>
            <span className="rounded-full bg-jn-warning/20 px-2 py-0.5 text-[10.5px] font-semibold text-jn-warning">
              {t("解锁 3 项成就")}
            </span>
          </m.div>
        )}
      </Presence>

      <DemoCursor
        show={isPokeBeat}
        x={-88}
        y={subPhase === 0 ? 18 : 6}
        pressing={subPhase >= 1}
        rippleKey={subPhase}
        label={!pokeOn ? t("点击无彩蛋") : subPhase === 0 ? t("准备戳 Bot") : subPhase === 1 ? t("单击眨眼") : t("连戳 3 次！")}
        reduced={reduced}
      />
    </div>
  )
}
