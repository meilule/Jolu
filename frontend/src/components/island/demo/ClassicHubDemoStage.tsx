import { useMemo, useState } from "react"
import { i18nKey, useI18n } from "@/i18n"
import type { AppSettings } from "@/lib/api"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { Icon } from "@/icons"
import { Collapse, m, Presence, SPRING, useEffectiveReducedMotion } from "@/motion"
import {
  CAPSULE_SHELL_STYLE,
  CONTENT_SWAP,
  DemoTimeline,
  FALLBACK_DEMO_SETTINGS,
  QuotaProgressBar,
  useDemoCycle,
} from "./demoShared"

const CLASSIC_DEMO_SCENES = [
  { id: "bars", num: "1", label: i18nKey("进度条直读") },
  { id: "expand", num: "2", label: i18nKey("双击展开") },
  { id: "dock", num: "3", label: i18nKey("贴边探出") },
] as const

/** 一级页左大卡：经典卡片克制动效演示舞台（实时反映不透明度、停靠开关与停靠条缩放） */
export function ClassicHubDemoStage({
  settings,
}: {
  settings?: Pick<AppSettings, "dock_enabled" | "island_opacity" | "island_shrink_scale" | "refresh_minutes">
}) {
  const { t, locale } = useI18n()
  const effectiveSettings = settings ?? FALLBACK_DEMO_SETTINGS
  const reduced = useEffectiveReducedMotion()
  const [hovered, setHovered] = useState(false)
  const [dockPeek, setDockPeek] = useState(false)

  const classicScenes = useMemo(() => {
    const base = effectiveSettings.dock_enabled
      ? CLASSIC_DEMO_SCENES
      : CLASSIC_DEMO_SCENES.filter((item) => item.id !== "dock")
    return base.map((item, idx) => ({ ...item, num: String(idx + 1), label: t(item.label) }))
  }, [effectiveSettings.dock_enabled, locale, t])

  const { index, setIndex, running } = useDemoCycle(classicScenes.length, hovered, reduced)
  const scene = (classicScenes[index] ?? classicScenes[0]).id
  const showDockedBar = scene === "dock" && !dockPeek
  const dockWidth = effectiveSettings.island_shrink_scale === 75 ? 84 : effectiveSettings.island_shrink_scale === 125 ? 128 : 108
  const opacityFactor = Math.max(0.65, Math.min(1, effectiveSettings.island_opacity / 100))

  return (
    <div
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => {
        setHovered(false)
        setDockPeek(false)
      }}
      className="relative flex h-[296px] w-full flex-col justify-between overflow-hidden rounded-[20px] border border-jn-line bg-gradient-to-br from-jn-well via-jn-surface/75 to-jn-well p-3.5"
    >
      <div className="flex items-center gap-2">
        <span className="inline-flex h-6 items-center gap-1.5 rounded-full border border-jn-line bg-jn-surface px-2.5 text-[10.5px] font-semibold text-jn-text-2">
          <Icon name={running ? "play" : "pause"} size="xs" />
          {t("动效演示 · 悬停可交互")}
        </span>
        <span className="flex-1" />
        <span className="inline-flex h-6 items-center gap-1.5 rounded-full border border-jn-line bg-jn-surface px-2 text-[10px] text-jn-text-3">
          <span
            style={{ backgroundColor: "var(--pn-capsule-fill)" }}
            className="flex h-1.5 w-8 items-center gap-0.5 rounded-full px-0.5"
          >
            <i className="h-1 w-3 rounded-full bg-jn-primary" />
            <i className="h-1 flex-1 rounded-full bg-jn-info" />
          </span>
          {effectiveSettings.dock_enabled ? t("停靠条 {scale}%", { scale: effectiveSettings.island_shrink_scale }) : t("贴边已关闭")}
        </span>
      </div>

      <div className="flex flex-1 flex-col items-center justify-center gap-2.5" style={{ opacity: opacityFactor }}>
        <Presence mode="popLayout" initial={false}>
          {showDockedBar ? (
            <m.div
              key="classic-dock"
              initial={reduced ? false : { y: 10, opacity: 0, scale: 0.92, filter: "blur(4px)" }}
              animate={{ y: 0, opacity: 1, scale: 1, filter: "blur(0px)" }}
              exit={reduced ? undefined : { y: -8, opacity: 0, scale: 0.92, filter: "blur(4px)" }}
              transition={SPRING.liquidSettle}
              onMouseEnter={() => setDockPeek(true)}
              className="flex cursor-pointer flex-col items-center gap-3"
            >
              <m.div
                animate={{ width: dockWidth }}
                transition={SPRING.liquidSettle}
                style={CAPSULE_SHELL_STYLE}
                className="flex h-3.5 items-center gap-1 rounded-full border px-1"
              >
                <span className="h-1.5 w-[38%] rounded-full bg-jn-primary" />
                <span className="h-1.5 flex-1 rounded-full bg-jn-info" />
              </m.div>
              <span className="inline-flex h-6 items-center gap-1 rounded-full border border-jn-line bg-jn-surface px-3 text-[11px] font-medium text-jn-text-2">
                <Icon name="expand" size="xs" className="text-jn-text-3" />
                {t("悬停停靠条 150ms 优雅探出卡片")}
              </span>
            </m.div>
          ) : (
            <m.div
              key="classic-card"
              layout={!reduced}
              initial={reduced ? false : { opacity: 0, y: 8, scale: 0.96, filter: "blur(4px)" }}
              animate={{ opacity: 1, y: 0, scale: 1, filter: "blur(0px)" }}
              exit={reduced ? undefined : { opacity: 0, y: -6, scale: 0.96, filter: "blur(4px)" }}
              transition={SPRING.liquidSettle}
              className="flex w-full max-w-[336px] flex-col items-center gap-2.5"
            >
              <m.div
                layout={!reduced}
                transition={{ layout: SPRING.liquidSettle }}
                style={{ ...CAPSULE_SHELL_STYLE, borderRadius: 16 }}
                className="flex w-full flex-col gap-2.5 border px-4 py-3.5"
              >
                <div className="flex items-center gap-2">
                  <PlatformLogo platform="claude" size={16} />
                  <span className="text-[13px] font-semibold">Claude · Momo</span>
                  <Presence initial={false}>
                    {scene === "bars" && (
                      <m.span
                        key="delta"
                        initial={reduced ? false : { opacity: 0, scale: 0.85 }}
                        animate={{ opacity: 1, scale: 1 }}
                        exit={reduced ? undefined : { opacity: 0, scale: 0.85 }}
                        transition={CONTENT_SWAP}
                        className="tnum rounded-full bg-jn-primary/20 px-2 py-0.5 font-mono text-[10.5px] font-bold text-jn-primary"
                      >
                        +4.2K
                      </m.span>
                    )}
                  </Presence>
                  <span className="flex-1" />
                  <span className="tnum font-mono text-[11px] opacity-65">
                    {scene === "expand" ? t("每 {minutes}m 刷新", { minutes: effectiveSettings.refresh_minutes }) : t("今日 1.86M")}
                  </span>
                </div>

                <div className="flex flex-col gap-2">
                  <QuotaProgressBar label={t("5h 额度")} percent={38} barClass="bg-jn-primary" reduced={reduced} />
                  <QuotaProgressBar label={t("7d 额度")} percent={62} barClass="bg-jn-info" reduced={reduced} />
                </div>

                <Collapse open={scene === "expand"}>
                  <div className="grid grid-cols-3 gap-1.5 border-t border-white/10 pt-2">
                    {[
                      { k: t("5h 余量"), v: "62%" },
                      { k: t("7d 余量"), v: "38%" },
                      { k: t("刷新间隔"), v: `${effectiveSettings.refresh_minutes}m` },
                    ].map((item) => (
                      <span
                        key={item.k}
                        className="flex flex-col items-center rounded-lg bg-white/10 px-2 py-1 text-center"
                      >
                        <span className="text-[9.5px] opacity-65">{item.k}</span>
                        <span className="tnum font-mono text-[11px] font-semibold">{item.v}</span>
                      </span>
                    ))}
                  </div>
                </Collapse>
              </m.div>

              <Collapse open={scene !== "expand"}>
                <span className="inline-flex h-6 items-center gap-1.5 rounded-full border border-jn-line bg-jn-surface px-3 text-[10.5px] text-jn-text-2">
                  <Icon name="expand" size="xs" className="text-jn-text-3" />
                  {t("进度条平滑充能 · 双击可展开完整账号详情")}
                </span>
              </Collapse>
            </m.div>
          )}
        </Presence>
      </div>

      <DemoTimeline
        id="classic-hub-timeline"
        tone="neutral"
        items={classicScenes}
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
