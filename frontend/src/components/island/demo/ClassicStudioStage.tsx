import { useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import type { AppSettings } from "@/lib/api"
import type { ClassicStudioState } from "@/lib/islandDemoModel"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { Icon } from "@/icons"
import { Collapse, m, Presence, SlideIndicator, SPRING, useEffectiveReducedMotion, useGlidePill } from "@/motion"
import { CAPSULE_SHELL_STYLE, CONTENT_SWAP, QuotaProgressBar, TelemetryItem } from "./demoShared"

/** 二级页顶部宽幅舞台：经典卡片形态实时预览（I-04） */
export function ClassicStudioStage({
  settings,
  previewState,
  onPreviewStateChange,
}: {
  settings: AppSettings
  previewState: ClassicStudioState
  onPreviewStateChange: (next: ClassicStudioState) => void
}) {
  const { t } = useI18n()
  const previewGlide = useGlidePill({ selector: "button", background: "var(--jn-well)", skipActive: true })
  const reduced = useEffectiveReducedMotion()
  const scaleFactor = settings.island_scale === 85 ? 0.9 : settings.island_scale === 115 ? 1.08 : 1
  const dockWidth = settings.island_shrink_scale === 75 ? 72 : settings.island_shrink_scale === 125 ? 112 : 90
  const opacityFactor = Math.max(0.6, Math.min(1, settings.island_opacity / 100))

  return (
    <section className="@container flex w-full flex-col justify-between gap-4 rounded-[26px] border border-jn-line bg-gradient-to-br from-jn-well via-jn-surface/80 to-jn-well px-5 py-4 shadow-jn-surface">
      <div className="flex flex-wrap items-center gap-2">
        <span className="inline-flex h-7 items-center gap-1.5 rounded-full border border-jn-line bg-jn-surface px-3 text-[11.5px] font-semibold text-jn-text-2">
          <Icon name="eye" size="xs" />
          {t("经典卡片形态预览 · 进度条与停靠条对照")}
        </span>
        <span className="flex-1" />
        <div
          ref={previewGlide}
          role="tablist"
          aria-label={t("经典卡片预览形态")}
          className="relative inline-flex h-[30px] items-center gap-0.5 rounded-full border border-jn-line bg-jn-surface p-[3px]"
        >
          {(
            [
              ["collapsed", t("收缩卡片")],
              ["expanded", t("展开面板")],
              ["docked", t("边缘停靠条")],
            ] as const
          ).map(([id, label]) => {
            const active = previewState === id
            return (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={active}
                onClick={() => onPreviewStateChange(id)}
                className={cn(
                  "jn-interactive jn-no-press relative isolate h-6 cursor-pointer rounded-full px-2.5 text-[11px] font-medium transition-colors",
                  active ? "font-semibold text-jn-on-primary" : "text-jn-text-2 hover:text-jn-text",
                )}
              >
                {active && (
                  <SlideIndicator
                    layoutId="classic-studio-preview-tab"
                    radius={999}
                    className="-z-10 bg-jn-primary shadow-sm"
                  />
                )}
                <span>{label}</span>
              </button>
            )
          })}
        </div>
      </div>

      <div className="flex min-h-[192px] flex-wrap items-center justify-center gap-6 py-1.5 @[600px]:h-[192px] @[600px]:flex-nowrap">
        <Presence mode="popLayout" initial={false}>
          {previewState !== "docked" && (
            <m.div
              key="classic-studio-card"
              layout={!reduced}
              initial={reduced ? false : { opacity: 0, scale: 0.94, filter: "blur(4px)" }}
              animate={{ scale: scaleFactor, opacity: opacityFactor, filter: "blur(0px)" }}
              exit={reduced ? undefined : { opacity: 0, scale: 0.92, filter: "blur(4px)" }}
              transition={{ layout: SPRING.liquidSettle, scale: SPRING.liquidSettle, opacity: CONTENT_SWAP }}
              style={{ ...CAPSULE_SHELL_STYLE, borderRadius: 18 }}
              className="flex w-full max-w-[344px] flex-col gap-2.5 border px-4 py-3.5"
            >
              <div className="flex items-center gap-2">
                <PlatformLogo platform="claude" size={16} />
                <span className="text-[13px] font-semibold">Claude · Momo</span>
                <span className="flex-1" />
                <span className="tnum font-mono text-[11.5px] opacity-65">{t("今日 1.86M")}</span>
              </div>
              <QuotaProgressBar label={t("5h 额度")} percent={38} barClass="bg-jn-primary" reduced={reduced} />
              <QuotaProgressBar label={t("7d 额度")} percent={62} barClass="bg-jn-info" reduced={reduced} />
              <Collapse open={previewState === "expanded"}>
                <div className="grid grid-cols-3 gap-1.5 border-t border-white/10 pt-2">
                  {[
                    { k: t("5h 余量"), v: "62%" },
                    { k: t("7d 余量"), v: "38%" },
                    { k: t("刷新间隔"), v: `${settings.refresh_minutes}m` },
                  ].map((item) => (
                    <span key={item.k} className="flex flex-col items-center rounded-lg bg-white/10 py-1">
                      <span className="text-[10px] opacity-60">{item.k}</span>
                      <span className="tnum font-mono text-[11px] font-semibold">{item.v}</span>
                    </span>
                  ))}
                </div>
              </Collapse>
            </m.div>
          )}
        </Presence>

        <m.div
          layout={!reduced}
          transition={{ layout: SPRING.liquidSettle }}
          className="flex flex-col items-center justify-center gap-2.5 rounded-2xl border border-jn-line bg-jn-surface px-5 py-3.5 shadow-jn-surface"
        >
          <m.div
            animate={{ width: dockWidth, opacity: opacityFactor }}
            transition={SPRING.liquidSettle}
            style={CAPSULE_SHELL_STYLE}
            className="flex h-3 items-center gap-1 rounded-full border px-1"
          >
            <span className="h-1.5 w-[38%] rounded-full bg-jn-primary" />
            <span className="h-1.5 flex-1 rounded-full bg-jn-info" />
          </m.div>
          <span className="text-[11.5px] font-medium text-jn-text-2">
            {settings.dock_enabled ? t("贴边双色停靠条 · {scale}%", { scale: settings.island_shrink_scale }) : t("边缘停靠已关闭")}
          </span>
        </m.div>
      </div>

      <div className="flex flex-wrap items-center justify-center gap-x-5 gap-y-1 text-[11.5px]">
        <TelemetryItem label={t("展开尺寸")} value={`${settings.island_scale}%`} />
        <TelemetryItem label={t("停靠条尺寸")} value={`${settings.island_shrink_scale}%`} />
        <TelemetryItem label={t("不透明度")} value={`${Math.round(settings.island_opacity)}%`} />
        <TelemetryItem label={t("边缘停靠")} value={settings.dock_enabled ? t("已开启") : t("已关闭")} />
      </div>
    </section>
  )
}
