import { useI18n } from "@/i18n"
import { isTauri, type AppSettings, type IslandLinkageDto, type IslandStyle } from "@/lib/api"
import { capsulePresetLabel, detectCapsulePreset } from "@/lib/islandPresets"
import { cn } from "@/lib/utils"
import { CapsuleHubDemoStage, ClassicHubDemoStage } from "@/components/island/demo"
import { IslandClonesStrip } from "@/components/island/IslandClonesCard"
import { Icon } from "@/icons"
import { Button, StatusPill, Switch } from "@/ui"

export interface IslandHubViewProps {
  settings: AppSettings
  linkage: IslandLinkageDto
  activeStyle: IslandStyle
  ready: boolean
  disabled: boolean
  savingKey: (key: string) => boolean
  onVisibleChange: (on: boolean) => void
  onDndChange: (on: boolean) => void
  onActivateStyle: (style: IslandStyle) => void
  onEnterCapsule: () => void
  onEnterClassic: () => void
  onManageClones: () => void
}

/** 一级页（I-01）：顶部精简总控条 + 双大卡片活体动效选择 + 底部共享分身条 */
export function IslandHubView({
  settings,
  linkage,
  activeStyle,
  ready,
  disabled,
  savingKey,
  onVisibleChange,
  onDndChange,
  onActivateStyle,
  onEnterCapsule,
  onEnterClassic,
  onManageClones,
}: IslandHubViewProps) {
  const { t } = useI18n()
  const cloneCount = settings.island_clones.length
  const presetName = capsulePresetLabel(detectCapsulePreset(linkage))
  const styleLabel = activeStyle === "capsule" ? t("胶囊") : t("经典")
  const cloneStatus = cloneCount > 0
    ? t("本体 + {count} 分身", { count: cloneCount })
    : t("本体已显示")
  const statusText = !settings.island_visible
    ? t("已隐藏")
    : t("{style}运行中 · {detail}", { style: styleLabel, detail: cloneStatus })

  return (
    <div className="flex flex-col gap-4">
      {/* 顶部总控条 */}
      <section className="flex flex-wrap items-center gap-3.5 rounded-[22px] border border-jn-line bg-jn-surface px-5 py-4 shadow-jn-surface">
        <span className="grid size-[42px] shrink-0 place-items-center rounded-[14px] bg-jn-primary-wash text-jn-primary">
          <Icon name="spark" size="lg" />
        </span>
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="text-[15px] font-bold text-jn-text">{t("显示桌面灵动岛")}</span>
          <span className="text-xs text-jn-text-3">{t("控制本体与全部分身；与右上角按钮、系统托盘实时同步")}</span>
        </div>

        <StatusPill tone={settings.island_visible ? "success" : "neutral"}>{statusText}</StatusPill>

        <button
          type="button"
          role="switch"
          aria-checked={settings.dnd}
          disabled={disabled || savingKey("dnd")}
          onClick={() => onDndChange(!settings.dnd)}
          className={cn(
            "jn-interactive inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-full border px-3 text-xs font-medium",
            settings.dnd
              ? "border-jn-primary bg-jn-primary-wash text-jn-primary-ink"
              : "border-transparent bg-jn-well text-jn-text-2 hover:bg-jn-track/70",
          )}
        >
          <Icon name="dark" size="xs" />
          {settings.dnd ? t("免打扰 · 开") : t("免打扰 · 关")}
        </button>

        <Switch
          checked={settings.island_visible}
          disabled={disabled || savingKey("island_visible") || !isTauri}
          label={t("显示桌面灵动岛")}
          onChange={onVisibleChange}
        />
      </section>

      {/* 双大卡片形态选择区 */}
      <div className="grid grid-cols-1 gap-4 @[860px]:grid-cols-2">
        {/* 左大卡：经典卡片 */}
        <article
          onClick={onEnterClassic}
          className={cn(
            "jn-interactive flex cursor-pointer flex-col gap-3.5 rounded-jn-card border bg-jn-surface p-6",
            activeStyle === "classic"
              ? "border-2 border-jn-primary shadow-[0_6px_20px_var(--jn-glow)]"
              : "border-jn-line shadow-jn-surface hover:border-jn-mint",
          )}
        >
          <header className="flex items-center gap-3">
            <span
              className={cn(
                "grid size-10 shrink-0 place-items-center rounded-[13px]",
                activeStyle === "classic" ? "bg-jn-primary-soft text-jn-primary-ink" : "bg-jn-well text-jn-text-2",
              )}
            >
              <Icon name="panelTop" size="md" />
            </span>
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              <h3 className="text-[18px] font-bold text-jn-text">{t("经典卡片")}</h3>
              <p className="text-[12.5px] text-jn-text-3">{t("方正信息卡 · 5h / 7d 进度条一目了然")}</p>
            </div>
            <StatusPill tone={activeStyle === "classic" ? "success" : "neutral"}>
              {activeStyle === "classic" ? t("当前使用") : t("备选样式")}
            </StatusPill>
          </header>

          <ClassicHubDemoStage settings={settings} />

          <div className="flex flex-wrap items-center gap-2">
            {[t("进度条直读"), t("停靠条双档缩放"), t("零动画低打扰")].map((tag) => (
              <span
                key={tag}
                className={cn(
                  "inline-flex h-6 items-center rounded-full px-2.5 text-xs font-medium",
                  activeStyle === "classic" ? "bg-jn-primary-soft text-jn-primary-ink" : "bg-jn-well text-jn-text-2",
                )}
              >
                {tag}
              </span>
            ))}
          </div>

          <p className="text-[13px] leading-relaxed text-jn-text-2">
            {t("适合偏好传统方正卡片、希望一眼看清精确额度百分比的用户。配置项极简，不含 Bot 动画与剧场干扰。")}
          </p>

          <div className="mt-auto flex flex-wrap items-center gap-2.5 border-t border-jn-line pt-4">
            <span className={cn("text-xs", activeStyle === "classic" ? "font-medium text-jn-primary-ink" : "text-jn-text-3")}>
              {activeStyle === "classic"
                ? t("展开 {scale}% · 停靠条 {shrink}% · 透明度 {opacity}%", {
                    scale: settings.island_scale,
                    shrink: settings.island_shrink_scale,
                    opacity: Math.round(settings.island_opacity),
                  })
                : t("仅 6 项核心设置 · 极简清爽")}
            </span>
            <span className="flex-1" />
            {activeStyle !== "classic" && (
              <Button
                kind="ghost"
                size="md"
                icon="check"
                disabled={disabled || savingKey("island_style")}
                onClick={(event) => {
                  event.stopPropagation()
                  onActivateStyle("classic")
                }}
              >
                {t("启用经典")}
              </Button>
            )}
            <Button
              kind={activeStyle === "classic" ? "primary" : "soft"}
              size="md"
              icon={activeStyle === "classic" ? "sliders" : "arrowRight"}
              onClick={(event) => {
                event.stopPropagation()
                onEnterClassic()
              }}
            >
              {activeStyle === "classic" ? t("进入经典设置") : t("进入设置")}
            </Button>
          </div>
        </article>

        {/* 右大卡：胶囊灵动岛 */}
        <article
          onClick={onEnterCapsule}
          className={cn(
            "jn-interactive flex cursor-pointer flex-col gap-3.5 rounded-jn-card border bg-jn-surface p-6",
            activeStyle === "capsule"
              ? "border-2 border-jn-primary shadow-[0_6px_20px_var(--jn-glow)]"
              : "border-jn-line shadow-jn-surface hover:border-jn-mint",
          )}
        >
          <header className="flex items-center gap-3">
            <span
              className={cn(
                "grid size-10 shrink-0 place-items-center rounded-[13px]",
                activeStyle === "capsule" ? "bg-jn-primary-soft text-jn-primary-ink" : "bg-jn-well text-jn-text-2",
              )}
            >
              <Icon name="bot" size="md" />
            </span>
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              <h3 className="text-[18px] font-bold text-jn-text">{t("胶囊灵动岛")}</h3>
              <p className="text-[12.5px] text-jn-text-3">{t("灵动小药丸 · Bot 表情、双环额度与实时流向")}</p>
            </div>
            <StatusPill tone={activeStyle === "capsule" ? "success" : "neutral"}>
              {activeStyle === "capsule" ? t("当前使用") : t("备选样式")}
            </StatusPill>
          </header>

          <CapsuleHubDemoStage settings={settings} linkage={linkage} />

          <div className="flex flex-wrap items-center gap-2">
            {[t("Bot 表情与双环"), t("实时路由流向"), t("一键风格预设")].map((tag) => (
              <span
                key={tag}
                className={cn(
                  "inline-flex h-6 items-center rounded-full px-2.5 text-xs font-medium",
                  activeStyle === "capsule" ? "bg-jn-primary-soft text-jn-primary-ink" : "bg-jn-well text-jn-text-2",
                )}
              >
                {tag}
              </span>
            ))}
          </div>

          <p className="text-[13px] leading-relaxed text-jn-text-2">
            {t("占地极小的胶囊形态，Bot 视线与双色外环实时反映写入与额度水位；点进卡片可按胶囊主题预览并分组调整设置。")}
          </p>

          <div className="mt-auto flex flex-wrap items-center gap-2.5 border-t border-jn-line pt-4">
            <span className={cn("text-xs", activeStyle === "capsule" ? "font-medium text-jn-primary-ink" : "text-jn-text-3")}>
              {t("预设：{preset} · 透明度 {opacity}% · {topmost}", {
                preset: presetName,
                opacity: Math.round(settings.island_opacity),
                topmost: settings.always_on_top ? t("置顶") : t("不置顶"),
              })}
            </span>
            <span className="flex-1" />
            {activeStyle !== "capsule" && (
              <Button
                kind="ghost"
                size="md"
                icon="check"
                disabled={disabled || savingKey("island_style")}
                onClick={(event) => {
                  event.stopPropagation()
                  onActivateStyle("capsule")
                }}
              >
                {t("启用胶囊")}
              </Button>
            )}
            <Button
              kind={activeStyle === "capsule" ? "primary" : "soft"}
              size="md"
              icon={activeStyle === "capsule" ? "sliders" : "arrowRight"}
              onClick={(event) => {
                event.stopPropagation()
                onEnterCapsule()
              }}
            >
              {t("进入胶囊设置")}
            </Button>
          </div>
        </article>
      </div>

      {/* 底部共享分身与刷新条 */}
      <IslandClonesStrip settings={settings} ready={ready} onManage={onManageClones} />
    </div>
  )
}
