import { useEffect, useMemo, useRef, useState } from "react"
import { i18nKey, useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import type { AppSettings, IslandLinkageDto } from "@/lib/api"
import { capsulePresetLabel, detectCapsulePreset } from "@/lib/islandPresets"
import {
  buildEnabledCapsuleScenes,
  buildSceneFeatureChips,
  buildSceneTutorialBeats,
  type CapsuleStudioState,
  type DemoSpotlightCue,
} from "@/lib/islandDemoModel"
import { Icon } from "@/icons"
import { m, Presence, SlideIndicator, useEffectiveReducedMotion, useGlidePill } from "@/motion"
import { IslandTutorialCanvas } from "./IslandTutorialCanvas"

const STUDIO_PREVIEW_TABS: readonly { id: CapsuleStudioState; label: string }[] = [
  { id: "route", label: i18nKey("写入流向") },
  { id: "warn", label: i18nKey("额度预警") },
  { id: "dock", label: i18nKey("贴边停靠") },
  { id: "theater", label: i18nKey("小剧场") },
  { id: "orb", label: i18nKey("独立圆球") },
]

/** 二级页顶部宽幅沉浸交互教程舞台：分步虚拟光标演示 + 拨动开关精准跳转具体步骤 + 已开功能全流程连播 */
export function CapsuleStudioStage({
  settings,
  linkage,
  previewState,
  onPreviewStateChange,
  spotlight,
}: {
  settings: AppSettings
  linkage: IslandLinkageDto
  previewState: CapsuleStudioState
  onPreviewStateChange: (next: CapsuleStudioState) => void
  spotlight?: DemoSpotlightCue | null
}) {
  const { t, locale } = useI18n()
  const previewGlide = useGlidePill({ selector: "button", background: "var(--jn-well)", skipActive: true })
  const reduced = useEffectiveReducedMotion()
  const [autoPlay, setAutoPlay] = useState(true)
  const [stageHovered, setStageHovered] = useState(false)
  const [beatIndex, setBeatIndex] = useState(0)
  const [replayKey, setReplayKey] = useState(0)
  const [interactToast, setInteractToast] = useState<string | null>(null)
  const [activeSpotlight, setActiveSpotlight] = useState<DemoSpotlightCue | null>(null)
  const interactTimer = useRef(0)
  const spotlightTimer = useRef(0)

  const enabledScenes = useMemo(
    () => buildEnabledCapsuleScenes(settings, linkage),
    [settings, linkage, locale],
  )
  const enabledStateSet = useMemo(() => new Set(enabledScenes.map((s) => s.id)), [enabledScenes])
  const beats = useMemo(
    () => buildSceneTutorialBeats(previewState, settings, linkage),
    [previewState, settings, linkage, locale],
  )
  const featureChips = useMemo(
    () => buildSceneFeatureChips(previewState, settings, linkage),
    [previewState, settings, linkage, locale],
  )

  useEffect(() => () => {
    window.clearTimeout(interactTimer.current)
    window.clearTimeout(spotlightTimer.current)
  }, [])

  const pendingSpotlightBeat = useRef<string | null>(null)
  useEffect(() => {
    if (pendingSpotlightBeat.current) {
      const targetIdx = beats.findIndex((b) => b.id === pendingSpotlightBeat.current)
      pendingSpotlightBeat.current = null
      setBeatIndex(targetIdx >= 0 ? targetIdx : 0)
      setReplayKey((k) => k + 1)
      return
    }
    setBeatIndex(0)
    setReplayKey((k) => k + 1)
  }, [previewState]) // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (!spotlight) return
    setActiveSpotlight(spotlight)
    pendingSpotlightBeat.current = spotlight.beatId
    const targetIdx = beats.findIndex((b) => b.id === spotlight.beatId)
    if (targetIdx >= 0) {
      pendingSpotlightBeat.current = null
      setBeatIndex(targetIdx)
    }
    setReplayKey((k) => k + 1)
    window.clearTimeout(spotlightTimer.current)
    spotlightTimer.current = window.setTimeout(() => setActiveSpotlight(null), 3200)
  }, [spotlight]) // eslint-disable-line react-hooks/exhaustive-deps

  const safeBeatIndex = beats.length > 0 ? Math.min(beatIndex, beats.length - 1) : 0
  const currentBeat = beats[safeBeatIndex] ?? beats[0]

  const isRunning = autoPlay && !stageHovered && !reduced && !activeSpotlight
  useEffect(() => {
    if (!isRunning || !currentBeat) return
    const timer = window.setTimeout(() => {
      if (safeBeatIndex + 1 < beats.length) {
        setBeatIndex(safeBeatIndex + 1)
        setReplayKey((k) => k + 1)
      } else if (enabledScenes.length > 1) {
        const sceneIdx = enabledScenes.findIndex((s) => s.id === previewState)
        const nextScene = enabledScenes[(sceneIdx + 1) % enabledScenes.length]
        if (nextScene && nextScene.id !== previewState) {
          onPreviewStateChange(nextScene.id)
        } else {
          setBeatIndex(0)
          setReplayKey((k) => k + 1)
        }
      } else {
        setBeatIndex(0)
        setReplayKey((k) => k + 1)
      }
    }, currentBeat.durationMs)
    return () => window.clearTimeout(timer)
  }, [isRunning, currentBeat, safeBeatIndex, beats.length, enabledScenes, previewState, onPreviewStateChange])

  const stepPrev = () => {
    setActiveSpotlight(null)
    if (safeBeatIndex > 0) {
      setBeatIndex(safeBeatIndex - 1)
      setReplayKey((k) => k + 1)
      return
    }
    const idx = STUDIO_PREVIEW_TABS.findIndex((t) => t.id === previewState)
    const prevTab = STUDIO_PREVIEW_TABS[(idx - 1 + STUDIO_PREVIEW_TABS.length) % STUDIO_PREVIEW_TABS.length]
    if (prevTab) onPreviewStateChange(prevTab.id)
  }

  const stepNext = () => {
    setActiveSpotlight(null)
    if (safeBeatIndex + 1 < beats.length) {
      setBeatIndex(safeBeatIndex + 1)
      setReplayKey((k) => k + 1)
      return
    }
    const idx = STUDIO_PREVIEW_TABS.findIndex((t) => t.id === previewState)
    const nextTab = STUDIO_PREVIEW_TABS[(idx + 1) % STUDIO_PREVIEW_TABS.length]
    if (nextTab) onPreviewStateChange(nextTab.id)
  }

  const presetId = detectCapsulePreset(linkage)
  const statusBanner = interactToast
    ? { text: interactToast, active: true }
    : activeSpotlight
      ? { text: activeSpotlight.badge, active: activeSpotlight.enabled }
      : null

  const beatColsClass = beats.length >= 4 ? "grid-cols-4" : "grid-cols-3"

  return (
    <section
      onMouseEnter={() => setStageHovered(true)}
      onMouseLeave={() => setStageHovered(false)}
      className="@container relative flex w-full flex-col overflow-hidden rounded-[22px] border border-jn-line bg-jn-surface shadow-jn-surface"
    >
      <header className="flex flex-wrap items-center justify-between gap-2 border-b border-jn-line/70 px-4 py-2.5">
        <div
          ref={previewGlide}
          role="tablist"
          aria-label={t("胶囊交互教程分幕")}
          className="relative inline-flex h-[30px] items-center gap-0.5 rounded-full bg-jn-well/80 p-[3px]"
        >
          {STUDIO_PREVIEW_TABS.map(({ id, label }) => {
            const active = previewState === id
            const enabledInCurrentConfig = enabledStateSet.has(id)
            return (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={active}
                onClick={() => {
                  setActiveSpotlight(null)
                  onPreviewStateChange(id)
                }}
                className={cn(
                  "jn-interactive jn-no-press relative isolate inline-flex h-6 cursor-pointer items-center rounded-full px-3 text-[11.5px] font-medium transition-colors",
                  active
                    ? "font-semibold text-jn-on-primary"
                    : enabledInCurrentConfig
                      ? "text-jn-text-2 hover:text-jn-text"
                      : "text-jn-text-3/60 hover:text-jn-text-2",
                )}
              >
                {active && (
                  <SlideIndicator
                    layoutId="capsule-studio-preview-tab"
                    radius={999}
                    className="-z-10 bg-jn-primary shadow-sm"
                  />
                )}
                <span>{t(label)}</span>
              </button>
            )
          })}
        </div>

        <div className="inline-flex h-[30px] items-center gap-0.5 rounded-full border border-jn-line/80 bg-jn-well/55 p-0.5 text-jn-text-2">
          <button
            type="button"
            aria-label={t("上一步")}
            title={t("上一步")}
            onClick={stepPrev}
            className="jn-interactive grid size-6 cursor-pointer place-items-center rounded-full hover:bg-jn-surface hover:text-jn-text"
          >
            <Icon name="prev" size="xs" />
          </button>
          <button
            type="button"
            aria-label={autoPlay ? t("暂停连播") : t("播放教程")}
            title={autoPlay ? t("暂停自动连播") : t("自动连播所有已开启功能")}
            onClick={() => {
              setActiveSpotlight(null)
              setAutoPlay((on) => !on)
            }}
            className={cn(
              "jn-interactive inline-flex h-6 cursor-pointer items-center gap-1 rounded-full px-2 text-[11px] font-medium transition-colors",
              autoPlay
                ? "bg-jn-surface font-semibold text-jn-primary-ink shadow-xs"
                : "hover:bg-jn-surface hover:text-jn-text",
            )}
          >
            <Icon name={autoPlay ? "pause" : "play"} size="xs" />
            <span>{autoPlay ? t("连播") : t("播放")}</span>
          </button>
          <button
            type="button"
            aria-label={t("下一步")}
            title={t("下一步")}
            onClick={stepNext}
            className="jn-interactive grid size-6 cursor-pointer place-items-center rounded-full hover:bg-jn-surface hover:text-jn-text"
          >
            <Icon name="next" size="xs" />
          </button>
          <span className="mx-0.5 h-3.5 w-px bg-jn-line" aria-hidden />
          <button
            type="button"
            aria-label={t("重播本步")}
            title={t("重播本步动画")}
            onClick={() => setReplayKey((k) => k + 1)}
            className="jn-interactive grid size-6 cursor-pointer place-items-center rounded-full hover:bg-jn-surface hover:text-jn-text"
          >
            <Icon name="retry" size="xs" />
          </button>
        </div>
      </header>

      {currentBeat && (
        <IslandTutorialCanvas
          settings={settings}
          linkage={linkage}
          scene={previewState}
          beatId={currentBeat.id}
          replayKey={replayKey}
          spotlight={activeSpotlight}
          statusBanner={statusBanner}
          onUserInteract={(msg) => {
            setInteractToast(msg)
            window.clearTimeout(interactTimer.current)
            interactTimer.current = window.setTimeout(() => setInteractToast(null), 1600)
          }}
        />
      )}

      {currentBeat && (
        <footer className="flex flex-col gap-3 border-t border-jn-line/70 bg-jn-surface px-4 py-3">
          <div className={cn("grid gap-3", beatColsClass)}>
            {beats.map((beat, idx) => {
              const active = idx === safeBeatIndex
              return (
                <button
                  key={beat.id}
                  type="button"
                  onClick={() => {
                    setActiveSpotlight(null)
                    setBeatIndex(idx)
                    setReplayKey((k) => k + 1)
                  }}
                  className="group flex min-w-0 cursor-pointer flex-col gap-1.5 text-left"
                >
                  <span className="block h-[3px] w-full overflow-hidden rounded-full bg-jn-track/80">
                    {active ? (
                      <m.span
                        key={`${previewState}-${beat.id}-${replayKey}-${isRunning ? "run" : "hold"}`}
                        initial={isRunning ? { scaleX: 0 } : { scaleX: 1 }}
                        animate={{ scaleX: 1 }}
                        transition={isRunning ? { duration: beat.durationMs / 1000, ease: "linear" } : { duration: 0 }}
                        style={{ transformOrigin: "left" }}
                        className="block h-full w-full rounded-full bg-jn-primary"
                      />
                    ) : idx < safeBeatIndex ? (
                      <span className="block h-full w-full rounded-full bg-jn-primary/45" />
                    ) : null}
                  </span>
                  <span className="flex h-[14px] items-center gap-1.5 text-[11px] leading-none">
                    <span
                      className={cn(
                        "tnum font-mono text-[10px] font-semibold",
                        active ? "text-jn-primary" : "text-jn-text-3",
                      )}
                    >
                      {beat.stepNum}
                    </span>
                    <span
                      className={cn(
                        "truncate transition-colors",
                        active ? "font-semibold text-jn-text" : "text-jn-text-3 group-hover:text-jn-text-2",
                      )}
                    >
                      {beat.title}
                    </span>
                    {!beat.active && (
                      <span className="ml-auto shrink-0 text-[10px] text-jn-text-3/70">{t("关")}</span>
                    )}
                  </span>
                </button>
              )
            })}
          </div>

          <div className="flex flex-col gap-2 @[820px]:flex-row @[820px]:items-center @[820px]:justify-between @[820px]:gap-4">
            <div className="flex h-[38px] min-w-0 flex-1 items-center overflow-hidden">
              <Presence mode="wait" initial={false}>
                <p
                  key={`${previewState}-${currentBeat.id}-${currentBeat.active ? "on" : "off"}`}
                  title={`${currentBeat.gesture} · ${currentBeat.detail}`}
                  className="line-clamp-2 text-[12px] leading-[19px] text-jn-text-2"
                >
                  <span className="font-semibold text-jn-text">{currentBeat.gesture}</span>
                  <span className="mx-1.5 text-jn-text-3">·</span>
                  <span>{currentBeat.detail}</span>
                </p>
              </Presence>
            </div>

            <div className="flex h-[18px] shrink-0 items-center gap-x-3 overflow-hidden whitespace-nowrap text-[11px] text-jn-text-3">
              {featureChips.map((chip) => (
                <span
                  key={chip.key}
                  className={cn(
                    "inline-flex shrink-0 items-center gap-1",
                    chip.on ? "font-medium text-jn-text-2" : "opacity-45 line-through",
                  )}
                >
                  <i className={cn("size-1.5 rounded-full", chip.on ? "bg-jn-primary" : "bg-jn-text-3")} />
                  {chip.label}
                </span>
              ))}
              <span className="h-3 w-px shrink-0 bg-jn-line" aria-hidden />
              <span className="shrink-0 font-medium text-jn-primary-ink">
                {capsulePresetLabel(presetId)} · {settings.island_scale}%
              </span>
            </div>
          </div>
        </footer>
      )}
    </section>
  )
}
