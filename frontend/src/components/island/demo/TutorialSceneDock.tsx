import { useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import type { AppSettings, IslandLinkageDto } from "@/lib/api"
import type { TutorialBeatId } from "@/lib/islandDemoModel"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { Icon } from "@/icons"
import { m, Presence, SPRING } from "@/motion"
import { Bot } from "../Bot"
import { BUBBLE_SHELL_STYLE, CAPSULE_SHELL_STYLE, demoRings } from "./demoShared"
import { DemoCursor } from "./tutorialPrimitives"

/** 幕 3：贴边停靠（drag_to_edge / dock_state / automation） */
export function TutorialSceneDock({
  settings,
  linkage,
  beatId,
  subPhase,
  reduced,
  calmMode,
}: {
  settings: AppSettings
  linkage: IslandLinkageDto
  beatId: TutorialBeatId
  subPhase: 0 | 1 | 2
  reduced: boolean
  calmMode: boolean
}) {
  const { t } = useI18n()
  const dockOn = Boolean(settings.dock_enabled)
  const fullOn = dockOn && settings.island_horizontal_dock_full !== false
  const autoOn = Boolean(linkage.automation_bubble)

  const dockedAtTop =
    dockOn &&
    (beatId === "dock_state" || beatId === "automation" || (beatId === "drag_to_edge" && subPhase >= 1))

  const collapsedToEar =
    dockOn &&
    !fullOn &&
    beatId === "dock_state" &&
    subPhase < 2

  const capsuleY =
    beatId === "drag_to_edge"
      ? !dockOn
        ? subPhase === 0
          ? 18
          : subPhase === 1
            ? -10
            : 4
        : subPhase === 0
          ? 28
          : -58
      : dockedAtTop
        ? -58
        : 0

  const capsuleX = beatId === "drag_to_edge" && !dockOn && subPhase === 1 ? 36 : 0
  const showCursor = beatId === "drag_to_edge" || (beatId === "dock_state" && dockOn && !fullOn)
  const cursorX =
    beatId === "drag_to_edge"
      ? capsuleX + 38
      : subPhase === 0
        ? 84
        : 12
  const cursorY =
    beatId === "drag_to_edge"
      ? capsuleY + 14
      : subPhase === 0
        ? -10
        : -48

  const cursorLabel =
    beatId === "drag_to_edge"
      ? !dockOn
        ? t("自由悬浮（不吸附）")
        : subPhase === 0
          ? t("按住拖向顶边")
          : subPhase === 1
            ? t("靠近边缘磁吸！")
            : t("松手已贴边")
      : subPhase === 0
        ? t("已缩成小耳")
        : subPhase === 1
          ? t("悬停 150ms")
          : t("弹性探出完整胶囊")

  return (
    <div className="relative flex h-[170px] w-full items-center justify-center">
      <m.div
        layout={!reduced}
        animate={{ x: capsuleX, y: capsuleY }}
        transition={{ layout: SPRING.island, x: SPRING.island, y: SPRING.island }}
        className="flex items-center gap-3"
      >
        <m.div
          layout={!reduced}
          animate={{
            borderTopLeftRadius: dockedAtTop ? 8 : 28,
            borderTopRightRadius: dockedAtTop ? 8 : 28,
            borderBottomLeftRadius: 28,
            borderBottomRightRadius: 28,
          }}
          transition={{ layout: SPRING.island }}
          style={CAPSULE_SHELL_STYLE}
          className={cn(
            "flex items-center border border-jn-primary/50",
            collapsedToEar ? "h-[46px] w-[46px] justify-center p-1" : "h-[52px] gap-2.5 pl-1.5 pr-4",
          )}
        >
          <Bot
            size={collapsedToEar ? 34 : 38}
            ringWidth={2.5}
            ringGap={1.5}
            rings={demoRings(false)}
            expr={beatId === "automation" && autoOn ? "wait" : dockedAtTop ? "peek" : "work"}
            reduced={calmMode}
          />
          {!collapsedToEar && (
            <div className="flex items-center gap-2 whitespace-nowrap">
              <PlatformLogo platform="claude" size={16} />
              <span className="text-xs font-semibold">{t("主力分组 · Momo")}</span>
              <span className="tnum font-mono text-xs font-bold text-jn-primary">+12.4K</span>
            </div>
          )}
        </m.div>

        {/* 自动化等额度气泡 */}
        <Presence mode="popLayout" initial={false}>
          {beatId === "automation" && autoOn && subPhase >= 1 && (
            <m.div
              key="dock-auto-bubble"
              initial={reduced ? false : { opacity: 0, x: -18, scale: 0.8 }}
              animate={{ opacity: 1, x: 0, scale: 1 }}
              exit={reduced ? undefined : { opacity: 0, x: -18, scale: 0.8 }}
              transition={SPRING.island}
              style={{ ...BUBBLE_SHELL_STYLE, borderRadius: 20 }}
              className="flex h-[40px] items-center gap-2 border border-jn-warning/50 px-3 text-xs font-semibold"
            >
              <Icon name="clock" size="sm" className="text-jn-warning" />
              <span className="whitespace-nowrap">{t("自动化等额度 · 14m 后续跑")}</span>
            </m.div>
          )}
        </Presence>
      </m.div>

      {/* 贴边模式提示字幕 */}
      {!dockOn && (
        <span className="pointer-events-none absolute bottom-1 rounded-full border border-jn-line bg-jn-surface/90 px-3 py-1 text-[11px] font-medium text-jn-text-3">
          {t("贴边停靠已关闭 · 胶囊保持桌面自由悬浮")}
        </span>
      )}
      {dockOn && beatId === "automation" && !autoOn && (
        <span className="pointer-events-none absolute bottom-1 rounded-full border border-jn-line bg-jn-surface/90 px-3 py-1 text-[11px] font-medium text-jn-text-3">
          {t("自动化等额度气泡已关闭 · 任务后台静默排队")}
        </span>
      )}

      <DemoCursor
        show={showCursor}
        x={cursorX}
        y={cursorY}
        pressing={beatId === "drag_to_edge" && subPhase < 2}
        rippleKey={beatId === "dock_state" && subPhase === 1 ? 2 : 0}
        label={cursorLabel}
        reduced={reduced}
      />
    </div>
  )
}
