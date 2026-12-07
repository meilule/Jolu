import { useEffect, useState, type CSSProperties, type ReactNode } from "react"
import { t, useI18n } from "@/i18n"
import "../capsule.css"
import { cn } from "@/lib/utils"
import type { CapsuleStudioState } from "@/lib/islandDemoModel"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { Icon } from "@/icons"
import { DURATION, EASE, m, Presence, SlideIndicator, SPRING } from "@/motion"
import { Bot, type BotRing } from "../Bot"

export const SCENE_MS = 3600

export const CAPSULE_SHELL_STYLE: CSSProperties = {
  backgroundColor: "var(--pn-capsule-fill)",
  color: "var(--pn-capsule-text)",
  borderColor: "var(--pn-capsule-rim-top)",
  boxShadow:
    "inset 0 1px 0 var(--pn-capsule-rim-top), 0 4px 14px color-mix(in srgb, var(--pn-capsule-bg) 38%, transparent), 0 14px 32px color-mix(in srgb, var(--pn-capsule-bg) 26%, transparent)",
}

export const BUBBLE_SHELL_STYLE: CSSProperties = {
  backgroundColor: "var(--pn-capsule-fill)",
  color: "var(--pn-capsule-text)",
  borderColor: "var(--pn-capsule-rim-top)",
  boxShadow:
    "inset 0 1px 0 var(--pn-capsule-rim-top), 0 4px 12px color-mix(in srgb, var(--pn-capsule-bg) 28%, transparent)",
}

export const CONTENT_SWAP = { duration: DURATION.dialog, ease: EASE.standard } as const

export const FALLBACK_DEMO_SETTINGS = {
  dock_enabled: true,
  island_horizontal_dock_full: true,
  dnd: false,
  island_opacity: 100,
  island_scale: 100,
  island_shrink_scale: 100,
  refresh_minutes: 5,
} as const

export function ambientGlowColor(mode: CapsuleStudioState): string {
  if (mode === "warn") return "var(--pn-capsule-orange)"
  if (mode === "dock" || mode === "orb") return "var(--pn-capsule-cyan)"
  return "var(--pn-capsule-green)"
}

export function demoRings(warn: boolean, p5 = 38, p7 = 62): BotRing[] {
  return [
    {
      p: warn ? Math.max(80, p5) : p5,
      geometry: "arc",
      color: warn ? "var(--pn-capsule-orange)" : "var(--pn-capsule-green)",
      warn,
      aria: t("5 小时额度"),
    },
    {
      p: p7,
      geometry: "arc",
      color: "var(--pn-capsule-blue)",
      aria: t("7 天额度"),
    },
  ]
}

export function useDemoCycle(count: number, paused: boolean, reduced: boolean) {
  const [index, setIndex] = useState(0)
  const [pageHidden, setPageHidden] = useState(() => (typeof document !== "undefined" ? document.hidden : false))

  useEffect(() => {
    const sync = () => setPageHidden(document.hidden)
    document.addEventListener("visibilitychange", sync)
    return () => document.removeEventListener("visibilitychange", sync)
  }, [])

  useEffect(() => {
    setIndex((prev) => (count > 0 ? prev % count : 0))
  }, [count])

  const running = count > 1 && !paused && !pageHidden && !reduced

  useEffect(() => {
    if (!running) return
    const timer = window.setInterval(() => {
      setIndex((prev) => (prev + 1) % count)
    }, SCENE_MS)
    return () => window.clearInterval(timer)
  }, [count, running])

  return { index: count > 0 ? index % count : 0, setIndex, running }
}

/** 模拟写入态的温和 Token 递进，让静止的舞台有克制的呼吸感 */
export function useLiveTokenDemo(active: boolean) {
  const [tokens, setTokens] = useState(124)
  useEffect(() => {
    if (!active) return
    const timer = window.setInterval(() => {
      setTokens((prev) => (prev >= 148 ? 124 : prev + 3))
    }, 2200)
    return () => window.clearInterval(timer)
  }, [active])
  return tokens
}

/** 演示胶囊内的多工具叠放圆形徽章（统一收口样式类，消除重复与硬编码色值） */
export function StackedToolBadge({
  platform,
  size = "md",
  stacked = false,
  animateIn = false,
  reduced = false,
}: {
  platform: "claude" | "codex" | "gemini"
  size?: "sm" | "md"
  stacked?: boolean
  animateIn?: boolean
  reduced?: boolean
}) {
  const boxCls = size === "sm" ? "size-5" : "size-6"
  const logoSize = size === "sm" ? 13 : 14
  const logoCls = platform === "codex" ? "!text-white" : undefined
  const cls = cn(
    "demo-tool-badge inline-flex items-center justify-center rounded-full",
    boxCls,
    stacked && "-ml-1.5",
  )

  if (animateIn) {
    return (
      <m.span
        initial={reduced ? false : { scale: 0.4, opacity: 0, x: -6 }}
        animate={{ scale: 1, opacity: 1, x: 0 }}
        transition={SPRING.island}
        className={cls}
      >
        <PlatformLogo platform={platform} size={logoSize} className={logoCls} />
      </m.span>
    )
  }

  return (
    <span className={cls}>
      <PlatformLogo platform={platform} size={logoSize} className={logoCls} />
    </span>
  )
}

export function CelebrationSparks({
  show,
  reduced,
  leftClass = "left-11",
}: {
  show: boolean
  reduced: boolean
  leftClass?: string
}) {
  return (
    <Presence initial={false}>
      {show && !reduced && (
        <m.span
          key="sparks"
          aria-hidden
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: DURATION.pop, ease: EASE.standard }}
          className={cn("pointer-events-none absolute -top-3 flex gap-2.5", leftClass)}
        >
          {[
            { cls: "bg-jn-primary", dy: -6, delay: 0, dur: 1.45 },
            { cls: "bg-jn-warning", dy: -9, delay: 0.18, dur: 1.6 },
            { cls: "bg-jn-info", dy: -5, delay: 0.34, dur: 1.5 },
          ].map((dot, idx) => (
            <m.i
              key={idx}
              initial={{ y: 5, opacity: 0, scale: 0.45 }}
              animate={{ y: [3, dot.dy, 3], opacity: [0.35, 1, 0.35], scale: [0.75, 1.15, 0.75] }}
              transition={{ duration: dot.dur, delay: dot.delay, repeat: Infinity, ease: "easeInOut" }}
              className={cn("size-1.5 rounded-full", dot.cls)}
            />
          ))}
        </m.span>
      )}
    </Presence>
  )
}

export function TelemetryItem({ label, value, accent = false }: { label: string; value: string; accent?: boolean }) {
  return (
    <span className="inline-flex items-center gap-1.5">
      <span className="text-jn-text-3">{label}</span>
      <span className={cn("font-semibold", accent ? "text-jn-primary-ink" : "text-jn-text-2")}>{value}</span>
    </span>
  )
}

export function QuotaProgressBar({
  label,
  percent,
  barClass,
  reduced,
}: {
  label: string
  percent: number
  barClass: string
  reduced: boolean
}) {
  return (
    <div className="flex items-center gap-2.5">
      <span className="w-11 shrink-0 text-[11px] opacity-65">{label}</span>
      <span className="block h-1.5 flex-1 overflow-hidden rounded-full bg-white/12">
        <m.span
          initial={reduced ? false : { scaleX: 0.25 }}
          animate={{ scaleX: 1 }}
          transition={SPRING.island}
          style={{ width: `${percent}%`, transformOrigin: "left" }}
          className={cn("block h-full rounded-full", barClass)}
        />
      </span>
      <span className="tnum w-8 shrink-0 text-right font-mono text-[11px] font-semibold">{percent}%</span>
    </div>
  )
}

export function DemoTimeline({
  id,
  tone,
  items,
  activeIndex,
  running,
  onSelect,
}: {
  id: string
  tone: "primary" | "neutral"
  items: readonly { id: string; num: string; label: string }[]
  activeIndex: number
  running: boolean
  onSelect: (index: number) => void
}) {
  const colsClass =
    items.length >= 5
      ? "grid-cols-5"
      : items.length === 4
        ? "grid-cols-4"
        : items.length === 3
          ? "grid-cols-3"
          : items.length === 2
            ? "grid-cols-2"
            : "grid-cols-1"

  return (
    <div
      className={cn(
        "relative z-10 grid w-full gap-1 rounded-[14px] border bg-jn-surface p-1",
        colsClass,
        tone === "primary" ? "border-jn-mint-2" : "border-jn-line",
      )}
    >
      {items.map((item, idx) => {
        const active = idx === activeIndex
        return (
          <button
            key={item.id}
            type="button"
            onClick={(event) => {
              event.stopPropagation()
              onSelect(idx)
            }}
            className="relative flex cursor-pointer flex-col gap-1 rounded-[10px] px-1.5 py-1.5 text-center transition-colors hover:bg-jn-well/40"
          >
            {active && (
              <SlideIndicator
                layoutId={id}
                radius={10}
                className={tone === "primary" ? "bg-jn-primary-wash" : "bg-jn-well"}
              />
            )}
            <span className="relative z-10 flex items-center justify-center gap-1 text-[11px]">
              <span className={cn("tnum font-mono text-[10px] font-bold", active ? "text-jn-primary" : "text-jn-text-3")}>
                {item.num}
              </span>
              <span
                className={cn(
                  "truncate",
                  active
                    ? tone === "primary"
                      ? "font-semibold text-jn-primary-ink"
                      : "font-semibold text-jn-text"
                    : "text-jn-text-2",
                )}
              >
                {item.label}
              </span>
            </span>
            <span
              className={cn(
                "relative z-10 block h-[2.5px] w-full overflow-hidden rounded-full",
                active ? (tone === "primary" ? "bg-jn-mint-2" : "bg-jn-track") : "bg-transparent",
              )}
            >
              {active && (
                <m.span
                  key={`${item.id}-${running ? "run" : "hold"}`}
                  initial={running ? { scaleX: 0 } : { scaleX: 1 }}
                  animate={{ scaleX: 1 }}
                  transition={running ? { duration: SCENE_MS / 1000, ease: "linear" } : { duration: 0 }}
                  style={{ transformOrigin: "left" }}
                  className="block h-full w-full rounded-full bg-jn-primary"
                />
              )}
            </span>
          </button>
        )
      })}
    </div>
  )
}

export function MiniCapsuleAvatar({ happy = false }: { happy?: boolean }) {
  useI18n()
  return (
    <span
      style={CAPSULE_SHELL_STYLE}
      aria-hidden
      className="grid size-8 shrink-0 place-items-center rounded-[11px] border border-jn-mint-2"
    >
      <Bot size={26} ringWidth={2} ringGap={1} rings={demoRings(false)} expr={happy ? "happy" : "work"} reduced />
    </span>
  )
}

export function SectionCard({
  icon,
  title,
  subtitle,
  badge,
  right,
  neutralIcon = false,
  className,
  children,
}: {
  icon: Parameters<typeof Icon>[0]["name"]
  title: string
  subtitle?: string
  badge?: string
  right?: ReactNode
  neutralIcon?: boolean
  className?: string
  children: ReactNode
}) {
  return (
    <section
      className={cn(
        "flex w-full flex-col gap-3.5 rounded-jn-card border border-jn-line bg-jn-surface p-5 shadow-jn-surface",
        className,
      )}
    >
      <header className="flex items-center gap-2.5">
        <span
          className={cn(
            "grid size-8 shrink-0 place-items-center rounded-[10px]",
            neutralIcon ? "bg-jn-well text-jn-text-2" : "bg-jn-primary-wash text-jn-primary",
          )}
        >
          <Icon name={icon} size="sm" />
        </span>
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <div className="flex items-center gap-2">
            <h2 className="text-[14.5px] font-bold text-jn-text">{title}</h2>
            {badge && (
              <span className="rounded-full bg-jn-primary-soft px-2 py-0.5 text-[10.5px] font-semibold text-jn-primary-ink">
                {badge}
              </span>
            )}
          </div>
          {subtitle && <p className="text-[11.5px] text-jn-text-3">{subtitle}</p>}
        </div>
        {right && <div className="shrink-0">{right}</div>}
      </header>
      {children}
    </section>
  )
}
