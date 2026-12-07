import { useEffect, useMemo, useRef, useState } from "react"
import { useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import { DEFAULT_ISLAND_LINKAGE, type AppSettings, type IslandLinkageDto } from "@/lib/api"
import type { BotExpr, BotProp } from "@/lib/botExpression"
import { buildEnabledCapsuleScenes } from "@/lib/islandDemoModel"
import { Icon } from "@/icons"
import { AnimatedNumber, DURATION, EASE, m, Presence, SPRING, useEffectiveReducedMotion } from "@/motion"
import { Bot } from "../Bot"
import {
  ambientGlowColor,
  BUBBLE_SHELL_STYLE,
  CAPSULE_SHELL_STYLE,
  CelebrationSparks,
  CONTENT_SWAP,
  demoRings,
  DemoTimeline,
  FALLBACK_DEMO_SETTINGS,
  StackedToolBadge,
  useDemoCycle,
  useLiveTokenDemo,
} from "./demoShared"
import { OrbDemoShowcase } from "./OrbDemoShowcase"

/** 一级页右大卡：胶囊活体动效演示舞台（按用户真实开启的开关动态编排演示幕 + 光标眼神跟随 + 点 Bot 试戳） */
export function CapsuleHubDemoStage({
  settings,
  linkage,
}: {
  settings?: Pick<AppSettings, "dock_enabled" | "island_horizontal_dock_full" | "dnd" | "island_opacity">
  linkage?: IslandLinkageDto
}) {
  const { t, locale } = useI18n()
  const effectiveSettings = settings ?? FALLBACK_DEMO_SETTINGS
  const effectiveLinkage = linkage ?? DEFAULT_ISLAND_LINKAGE
  const reduced = useEffectiveReducedMotion()
  const calmMode = Boolean(effectiveSettings.dnd) || reduced

  const scenes = useMemo(
    () => buildEnabledCapsuleScenes(effectiveSettings, effectiveLinkage),
    [effectiveSettings, effectiveLinkage, locale],
  )

  const [hovered, setHovered] = useState(false)
  const [dockPeek, setDockPeek] = useState(false)
  const [pokeToast, setPokeToast] = useState<string | null>(null)
  const [pokedExpr, setPokedExpr] = useState<BotExpr | null>(null)
  const [poking, setPoking] = useState(false)
  const pokeCount = useRef(0)
  const pokeTimer = useRef(0)
  const hopTimer = useRef(0)

  const { index, setIndex, running } = useDemoCycle(scenes.length, hovered, reduced)
  const currentScene = scenes[index] ?? scenes[0]
  const scene = currentScene.id
  const liveTokens = useLiveTokenDemo(
    !calmMode &&
      Boolean(effectiveLinkage.show_route_flow) &&
      (scene === "route" || (scene === "dock" && dockPeek)),
  )

  useEffect(() => () => {
    window.clearTimeout(pokeTimer.current)
    window.clearTimeout(hopTimer.current)
  }, [])

  const showQuickHint = (text: string, durationMs = 1300) => {
    setPokeToast(text)
    window.clearTimeout(pokeTimer.current)
    pokeTimer.current = window.setTimeout(() => setPokeToast(null), durationMs)
  }

  const triggerPoke = (event: React.MouseEvent) => {
    event.stopPropagation()
    if (!effectiveLinkage.poke_reaction) {
      showQuickHint(t("戳一戳已关闭"), 1100)
      return
    }
    pokeCount.current += 1
    const triple = pokeCount.current >= 3
    if (triple) pokeCount.current = 0
    setPokedExpr(triple ? "drag" : "happy")
    setPokeToast(triple ? t("连戳挤眼 > <") : t("眨眼回应！"))
    setPoking(true)
    window.clearTimeout(hopTimer.current)
    hopTimer.current = window.setTimeout(() => setPoking(false), 160)
    window.clearTimeout(pokeTimer.current)
    pokeTimer.current = window.setTimeout(() => {
      setPokedExpr(null)
      setPokeToast(null)
    }, triple ? 1800 : 950)
  }

  const warnAt = effectiveLinkage.quota_warn_percent ?? 80
  const isCompactEar =
    scene === "dock" &&
    Boolean(effectiveSettings.dock_enabled) &&
    effectiveSettings.island_horizontal_dock_full === false &&
    !dockPeek

  const showDetachedBubble =
    scene !== "orb" &&
    !isCompactEar &&
    ((scene === "route" && Boolean(effectiveLinkage.show_route_flow)) ||
      (scene === "warn" && Boolean(effectiveLinkage.quota_suggest_fallback)) ||
      (scene === "dock" && Boolean(effectiveLinkage.automation_bubble)) ||
      (scene === "theater" && Boolean(effectiveLinkage.props_theater || effectiveLinkage.daily_recap)))

  const expr: BotExpr =
    pokedExpr ??
    (scene === "warn"
      ? "worry"
      : scene === "theater"
        ? "happy"
        : isCompactEar
          ? "peek"
          : effectiveLinkage.show_route_flow
            ? "work"
            : "idle")

  const botProp: BotProp = scene === "theater" && effectiveLinkage.props_theater ? "coffee" : "none"
  const contentKey = isCompactEar
    ? "ear"
    : scene === "dock"
      ? effectiveLinkage.show_route_flow
        ? "route"
        : "minimal"
      : scene === "route" && !effectiveLinkage.show_route_flow
        ? "minimal"
        : scene

  const opacityFactor = Math.max(0.65, Math.min(1, effectiveSettings.island_opacity / 100))

  const capabilityBadges = useMemo(() => {
    const list: { dot: string; text: string }[] = []
    if (effectiveLinkage.show_route_flow) {
      list.push({
        dot: "bg-jn-primary",
        text: effectiveLinkage.multi_tool_stack ? t("多工具路由流向") : t("实时路由流向"),
      })
    } else {
      list.push({ dot: "bg-jn-primary", text: t("极简双环 Token") })
    }
    if (effectiveLinkage.bot_orb_enabled) {
      list.push({ dot: "bg-jn-info", text: t("可拖出独立圆球") })
    } else if (effectiveSettings.dock_enabled) {
      list.push({
        dot: "bg-jn-info",
        text: effectiveSettings.island_horizontal_dock_full !== false ? t("贴边常显胶囊") : t("贴边缩成小耳"),
      })
    }
    if (effectiveLinkage.quota_suggest_fallback) {
      list.push({ dot: "bg-jn-warning", text: t("{percent}% 预警接替泡", { percent: warnAt }) })
    } else if (effectiveLinkage.props_theater || effectiveLinkage.milestone_confetti) {
      list.push({ dot: "bg-jn-warning", text: t("Bot 道具与彩带") })
    } else if (effectiveSettings.dnd) {
      list.push({ dot: "bg-jn-text-3", text: t("免打扰低噪模式") })
    }
    return list.slice(0, 3)
  }, [effectiveLinkage, effectiveSettings, warnAt, locale, t])

  return (
    <div
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => {
        setHovered(false)
        setDockPeek(false)
      }}
      className="relative flex h-[296px] w-full flex-col justify-between overflow-hidden rounded-[20px] border border-jn-mint-2 bg-gradient-to-br from-jn-primary-wash via-jn-surface/80 to-jn-primary-soft/60 p-3.5"
    >
      <div className="relative z-10 flex items-center gap-2">
        <span className="inline-flex h-6 items-center gap-1.5 rounded-full border border-jn-mint-2 bg-jn-surface px-2.5 text-[10.5px] font-semibold text-jn-primary-ink">
          <span className={cn("size-1.5 rounded-full", effectiveSettings.dnd ? "bg-jn-text-3" : "bg-jn-primary")} />
          {effectiveSettings.dnd
            ? t("免打扰预览 · 已开 {count} 项能力", { count: scenes.length })
            : t("按已开开关演示（{count} 幕）· {summary}", { count: scenes.length, summary: currentScene.summary })}
        </span>
        <span className="flex-1" />
        <button
          type="button"
          onClick={triggerPoke}
          className="jn-interactive inline-flex h-6 shrink-0 cursor-pointer items-center gap-1 rounded-full bg-jn-primary-soft px-2.5 text-[10.5px] font-semibold text-jn-primary-ink hover:bg-jn-mint-2"
        >
          <Icon name="hand" size="xs" />
          <Presence mode="wait" initial={false}>
            <m.span
              key={pokeToast ?? "idle"}
              initial={reduced ? false : { opacity: 0, y: 3 }}
              animate={{ opacity: 1, y: 0 }}
              exit={reduced ? undefined : { opacity: 0, y: -3 }}
              transition={{ duration: DURATION.feedback, ease: EASE.standard }}
            >
              {pokeToast ?? (effectiveLinkage.poke_reaction ? t("戳 Bot") : t("戳已关"))}
            </m.span>
          </Presence>
        </button>
      </div>

      <div className="relative flex flex-1 flex-col items-center justify-center gap-3.5" style={{ opacity: opacityFactor }}>
        <m.div
          aria-hidden
          animate={{
            opacity: calmMode ? 0.1 : scene === "warn" ? 0.24 : 0.18,
            x: isCompactEar ? 140 : 0,
            scale: isCompactEar ? 0.7 : 1,
          }}
          transition={SPRING.liquidSettle}
          style={{ background: `radial-gradient(circle, ${ambientGlowColor(scene)} 0%, transparent 70%)` }}
          className="pointer-events-none absolute h-28 w-72 rounded-full blur-2xl"
        />

        <Presence initial={false}>
          {isCompactEar && (
            <m.div
              key="hub-right-edge"
              aria-hidden
              initial={reduced ? false : { opacity: 0, x: 8 }}
              animate={{ opacity: 1, x: 0 }}
              exit={reduced ? undefined : { opacity: 0, x: 8 }}
              transition={{ duration: DURATION.pop, ease: EASE.standard }}
              className="pointer-events-none absolute -right-3.5 top-1/2 h-24 w-1 -translate-y-1/2 rounded-l-full bg-jn-primary/45"
            />
          )}
        </Presence>

        <div className="relative flex min-h-[68px] w-full items-center justify-center">
          <Presence mode="wait" initial={false}>
            {scene === "orb" ? (
              <m.div
                key="hub-orb-scene"
                initial={reduced ? false : { opacity: 0, scale: 0.94, filter: "blur(4px)" }}
                animate={{ opacity: 1, scale: 1, filter: "blur(0px)" }}
                exit={reduced ? undefined : { opacity: 0, scale: 0.94, filter: "blur(4px)" }}
                transition={CONTENT_SWAP}
                className="w-full"
              >
                <OrbDemoShowcase
                  linkage={effectiveLinkage}
                  calmMode={calmMode}
                  compact
                  onHint={(msg) => showQuickHint(msg, 1400)}
                />
              </m.div>
            ) : (
              <m.div
                key="hub-capsule-scene"
                layout={!reduced}
                transition={{ layout: SPRING.island }}
                className={cn(
                  "relative flex w-full items-center gap-2.5",
                  isCompactEar ? "justify-end" : "justify-center",
                )}
              >
                <Presence mode="popLayout" initial={false}>
                  {isCompactEar && (
                    <m.span
                      key="ear-hint"
                      layout="position"
                      initial={reduced ? false : { opacity: 0, x: -8, filter: "blur(4px)" }}
                      animate={{ opacity: 1, x: 0, filter: "blur(0px)" }}
                      exit={reduced ? undefined : { opacity: 0, x: -6, filter: "blur(4px)" }}
                      transition={CONTENT_SWAP}
                      className="text-[11px] font-semibold text-jn-primary-ink"
                    >
                      {t("悬停小耳弹性探出 →")}
                    </m.span>
                  )}
                </Presence>

                <m.div
                  layout={!reduced}
                  onClick={triggerPoke}
                  onMouseEnter={() => {
                    if (scene === "dock") setDockPeek(true)
                  }}
                  whileHover={reduced ? undefined : { scale: 1.02 }}
                  whileTap={reduced ? undefined : { scale: 0.96 }}
                  animate={{
                    x: isCompactEar ? 14 : 0,
                    y: poking && !reduced ? -3 : 0,
                    borderTopLeftRadius: 24,
                    borderBottomLeftRadius: 24,
                    borderTopRightRadius: isCompactEar ? 4 : 24,
                    borderBottomRightRadius: isCompactEar ? 4 : 24,
                  }}
                  transition={{
                    layout: SPRING.island,
                    x: SPRING.island,
                    y: SPRING.tactile,
                    borderTopRightRadius: SPRING.island,
                    borderBottomRightRadius: SPRING.island,
                    scale: SPRING.tactile,
                  }}
                  style={CAPSULE_SHELL_STYLE}
                  className={cn(
                    "relative flex h-12 cursor-pointer items-center border transition-colors duration-300",
                    isCompactEar ? "w-[48px] justify-center border-r-0 pl-1.5 pr-1" : "gap-2.5 pl-1.5 pr-4",
                    scene === "warn" ? "border-jn-warning/65" : "border-jn-primary/45",
                  )}
                >
                  <CelebrationSparks
                    show={scene === "theater" && Boolean(effectiveLinkage.milestone_confetti)}
                    reduced={calmMode}
                  />

                  <m.div layout="position" transition={SPRING.island} className="shrink-0">
                    <Bot
                      size={36}
                      ringWidth={2.5}
                      ringGap={1.5}
                      rings={demoRings(scene === "warn", warnAt)}
                      expr={expr}
                      prop={botProp}
                      reduced={calmMode}
                      pokeable={effectiveLinkage.poke_reaction}
                    />
                  </m.div>

                  <Presence mode="popLayout" initial={false}>
                    {!isCompactEar && (
                      <m.div
                        key={contentKey}
                        layout="position"
                        initial={reduced ? false : { opacity: 0, filter: "blur(5px)", scale: 0.94, x: 6 }}
                        animate={{ opacity: 1, filter: "blur(0px)", scale: 1, x: 0 }}
                        exit={reduced ? undefined : { opacity: 0, filter: "blur(5px)", scale: 0.94, x: -6 }}
                        transition={CONTENT_SWAP}
                        className="flex items-center gap-2 whitespace-nowrap"
                      >
                        {contentKey === "route" ? (
                          <>
                            <span className="flex items-center">
                              <StackedToolBadge platform="claude" size="sm" />
                              {effectiveLinkage.multi_tool_stack && (
                                <StackedToolBadge platform="codex" size="sm" stacked />
                              )}
                            </span>
                            <m.span
                              animate={calmMode ? undefined : { x: [0, 2, 0] }}
                              transition={{ duration: 1.6, repeat: Infinity, ease: "easeInOut" }}
                              className="inline-flex text-jn-primary"
                            >
                              <Icon name="arrowRight" size="xs" />
                            </m.span>
                            <span className="inline-flex h-6 items-center gap-1.5 rounded-full bg-white/10 px-2.5 text-xs font-semibold">
                              <i className="size-1.5 rounded-full bg-jn-primary" />
                              Momo
                            </span>
                            <AnimatedNumber
                              value={liveTokens}
                              format={(v) => `+${(v / 10).toFixed(1)}K`}
                              className="tnum font-mono text-[13px] font-bold"
                            />
                          </>
                        ) : contentKey === "minimal" ? (
                          <>
                            <span className="text-xs font-semibold">Momo</span>
                            <span className="tnum font-mono text-[11.5px] opacity-65">{t("今日 1.86M")}</span>
                          </>
                        ) : contentKey === "warn" ? (
                          <>
                            <span className="tnum font-mono text-xs font-bold text-jn-warning">
                              {t("5h 额度 {percent}%", { percent: warnAt })}
                            </span>
                            <span className="rounded-full bg-jn-warning/20 px-2 py-0.5 text-[10.5px] font-semibold text-jn-warning">
                              {t("高水位")}
                            </span>
                          </>
                        ) : (
                          <>
                            <Icon
                              name={effectiveLinkage.milestone_confetti ? "celebrate" : effectiveLinkage.daily_recap ? "trophy" : "smile"}
                              size="sm"
                              className="text-jn-warning"
                            />
                            <span className="text-xs font-bold">
                              {effectiveLinkage.milestone_confetti
                                ? t("今日突破 1.0M")
                                : effectiveLinkage.daily_recap
                                  ? t("今日回顾 · 3 成就")
                                  : t("戳一戳互动中")}
                            </span>
                          </>
                        )}
                      </m.div>
                    )}
                  </Presence>
                </m.div>

                <Presence mode="popLayout" initial={false}>
                  {showDetachedBubble && (
                    <m.div
                      key="hub-bubble"
                      layout={!reduced}
                      initial={reduced ? false : { opacity: 0, scale: 0.8, x: -18, filter: "blur(5px)" }}
                      animate={{ opacity: 1, scale: 1, x: 0, filter: "blur(0px)" }}
                      exit={reduced ? undefined : { opacity: 0, scale: 0.8, x: -18, filter: "blur(5px)" }}
                      transition={{
                        layout: SPRING.island,
                        opacity: CONTENT_SWAP,
                        scale: SPRING.island,
                        x: SPRING.island,
                        filter: CONTENT_SWAP,
                      }}
                      style={{ ...BUBBLE_SHELL_STYLE, borderRadius: 19 }}
                      className={cn(
                        "flex h-[38px] items-center overflow-hidden border px-3 text-[11.5px] font-semibold transition-colors duration-300",
                        scene === "warn" ? "border-jn-warning/50" : "border-white/15",
                      )}
                    >
                      <Presence mode="popLayout" initial={false}>
                        <m.span
                          key={`${scene}-${effectiveLinkage.props_theater ? "p" : "r"}`}
                          initial={reduced ? false : { opacity: 0, filter: "blur(4px)", y: 4 }}
                          animate={{ opacity: 1, filter: "blur(0px)", y: 0 }}
                          exit={reduced ? undefined : { opacity: 0, filter: "blur(4px)", y: -4 }}
                          transition={CONTENT_SWAP}
                          className="inline-flex items-center gap-1.5 whitespace-nowrap"
                        >
                          <Icon
                            name={
                              scene === "warn"
                                ? "shuffle"
                                : scene === "dock"
                                  ? "clock"
                                  : scene === "theater"
                                    ? effectiveLinkage.props_theater
                                      ? "coffee"
                                      : "trophy"
                                    : "spark"
                            }
                            size="xs"
                            className={scene === "theater" ? "text-jn-primary" : "text-jn-warning"}
                          />
                          <span>
                            {scene === "warn"
                              ? t("建议改用 Codex · 余 76%")
                              : scene === "dock"
                                ? t("自动化等待额度")
                                : scene === "theater"
                                  ? effectiveLinkage.props_theater
                                    ? t("深夜写码辛苦啦")
                                    : t("今日 1.86M · 3 成就")
                                  : t("今日 1.86M")}
                          </span>
                        </m.span>
                      </Presence>
                    </m.div>
                  )}
                </Presence>
              </m.div>
            )}
          </Presence>
        </div>

        <div className="relative z-10 flex flex-wrap items-center justify-center gap-2">
          {capabilityBadges.map((item) => (
            <span
              key={item.text}
              className="inline-flex h-6 items-center gap-1.5 rounded-full border border-jn-mint-2 bg-jn-surface px-2.5 text-[10.5px] font-medium text-jn-primary-ink"
            >
              <i className={cn("size-1.5 rounded-full", item.dot)} />
              {item.text}
            </span>
          ))}
        </div>
      </div>

      <DemoTimeline
        id="capsule-hub-timeline"
        tone="primary"
        items={scenes}
        activeIndex={index}
        running={running}
        onSelect={(next) => {
          setDockPeek(false)
          setIndex(next)
        }}
      />
    </div>
  )
}
