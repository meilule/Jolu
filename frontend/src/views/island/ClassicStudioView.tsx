import type { AppSettings, IslandLinkageDto, IslandStyle } from "@/lib/api"
import { ClassicStudioStage, SectionCard, type ClassicStudioState } from "@/components/island/demo"
import { IslandActionButton, IslandClonesTable, MAX_ISLANDS } from "@/components/island/IslandClonesCard"
import { SculptedOpacitySlider, SmartFollowBody, TactileToggleTile } from "@/components/island/IslandSettingsControls"
import { Icon } from "@/icons"
import { Collapse } from "@/motion"
import { Button, Select, StatusPill } from "@/ui"
import { REFRESH_OPTIONS, ScaleSegmentedBar } from "./islandViewControls"

export interface ClassicStudioViewProps {
  settings: AppSettings
  linkage: IslandLinkageDto
  activeStyle: IslandStyle
  ready: boolean
  disabled: boolean
  savingKey: (key: string) => boolean
  previewState: ClassicStudioState
  clonesOpen: boolean
  ignoredCount: number
  onBack: () => void
  onPreviewStateChange: (next: ClassicStudioState) => void
  onToggleClones: () => void
  onGoCapsule: () => void
  onActivateClassic: () => void
  onDisplayPatch: (
    patch: Partial<Pick<AppSettings, "island_opacity" | "island_scale" | "island_shrink_scale" | "refresh_minutes">>,
  ) => void
  onTopmost: (on: boolean) => void
  onDock: (on: boolean) => void
  onDnd: (on: boolean) => void
  onLinkagePatch: (patch: Partial<IslandLinkageDto>) => void
  onClearIgnored: () => void
}

/** 二级页：经典卡片极简设置页（I-04） */
export function ClassicStudioView({
  settings,
  linkage,
  activeStyle,
  ready,
  disabled,
  savingKey,
  previewState,
  clonesOpen,
  ignoredCount,
  onBack,
  onPreviewStateChange,
  onToggleClones,
  onGoCapsule,
  onActivateClassic,
  onDisplayPatch,
  onTopmost,
  onDock,
  onDnd,
  onLinkagePatch,
  onClearIgnored,
}: ClassicStudioViewProps) {
  const linkageSaving = savingKey("island_linkage")
  const islandCount = 1 + settings.island_clones.length

  return (
    <div className="flex flex-col gap-3.5">
      {/* 融合二级顶栏 */}
      <header className="flex flex-wrap items-center gap-3">
        <button
          type="button"
          aria-label="返回灵动岛"
          onClick={onBack}
          className="jn-interactive inline-flex h-9 cursor-pointer items-center gap-1.5 rounded-full border border-jn-line bg-jn-surface pl-2.5 pr-3.5 text-[12.5px] font-semibold text-jn-text-2 shadow-jn-surface hover:text-jn-text"
        >
          <Icon name="arrowLeft" size="sm" />
          灵动岛
        </button>

        <div className="flex items-center gap-2.5">
          <span className="grid size-8 shrink-0 place-items-center rounded-[11px] border border-jn-line bg-jn-well text-jn-text-2">
            <Icon name="panelTop" size="sm" />
          </span>
          <h1 className="text-[17px] font-bold text-jn-text">经典卡片</h1>
          <StatusPill tone={activeStyle === "classic" ? "success" : "neutral"}>
            {activeStyle === "classic" ? "使用中" : "备选样式"}
          </StatusPill>
        </div>

        <span className="flex-1" />

        {activeStyle !== "classic" ? (
          <Button
            kind="primary"
            size="sm"
            icon="check"
            disabled={disabled || savingKey("island_style")}
            onClick={onActivateClassic}
          >
            切换为经典样式
          </Button>
        ) : (
          <button
            type="button"
            onClick={onGoCapsule}
            className="jn-interactive inline-flex h-[34px] cursor-pointer items-center gap-1.5 rounded-full bg-jn-well px-3 text-xs font-medium text-jn-text-2 hover:bg-jn-track/70 hover:text-jn-text"
          >
            <Icon name="bot" size="xs" />
            胶囊灵动岛
          </button>
        )}
      </header>

      {/* 顶部宽幅经典舞台 */}
      <ClassicStudioStage
        settings={settings}
        previewState={previewState}
        onPreviewStateChange={onPreviewStateChange}
      />

      {/* 下方双栏 Bento */}
      <div className="grid grid-cols-1 gap-3.5 @[820px]:grid-cols-2">
        {/* 左卡：双档缩放、透明度与窗口三磁贴 */}
        <SectionCard
          neutralIcon
          icon="sliders"
          title="双档缩放与窗口行为"
          subtitle="分别调整展开卡片与贴边停靠条尺寸"
          className="gap-5"
        >
          <div className="grid grid-cols-1 gap-2.5 @[420px]:grid-cols-2">
            <div className="flex flex-col gap-2 rounded-2xl bg-jn-well p-3">
              <span className="text-xs font-semibold text-jn-text">展开卡片大小</span>
              <ScaleSegmentedBar
                ariaLabel="展开卡片大小"
                values={[85, 100, 115]}
                value={settings.island_scale}
                disabled={disabled || savingKey("island_scale")}
                onChange={(val) => onDisplayPatch({ island_scale: val })}
              />
            </div>

            <div className="flex flex-col gap-2 rounded-2xl bg-jn-well p-3">
              <div className="flex items-center gap-1.5">
                <span className="text-xs font-semibold text-jn-text">停靠条缩小尺寸</span>
                <span className="rounded-full bg-jn-surface px-1.5 py-0.5 text-[9.5px] font-semibold text-jn-text-3">
                  经典专属
                </span>
              </div>
              <ScaleSegmentedBar
                ariaLabel="停靠条缩小尺寸"
                values={[75, 100, 125]}
                value={settings.island_shrink_scale}
                disabled={disabled || savingKey("island_shrink_scale")}
                onChange={(val) => onDisplayPatch({ island_shrink_scale: val })}
              />
            </div>
          </div>

          <SculptedOpacitySlider
            value={settings.island_opacity}
            disabled={disabled || savingKey("island_opacity")}
            caption="不透明度（菜单保持清晰）"
            onCommit={(v) => onDisplayPatch({ island_opacity: v })}
          />

          <div className="grid grid-cols-1 gap-2.5 @[420px]:grid-cols-3">
            <TactileToggleTile
              compact
              icon="pin"
              title="灵动岛置顶"
              desc="始终浮于窗口最前"
              checked={settings.always_on_top}
              disabled={disabled || savingKey("always_on_top")}
              onChange={onTopmost}
            />
            <TactileToggleTile
              compact
              icon="dock"
              title="贴边停靠"
              desc="拖至边缘自动吸附"
              checked={settings.dock_enabled}
              disabled={disabled || savingKey("dock_enabled")}
              onChange={onDock}
            />
            <TactileToggleTile
              compact
              icon="dark"
              title="免打扰模式"
              desc="暂停跳动继续采集"
              checked={settings.dnd}
              disabled={disabled || savingKey("dnd")}
              onChange={onDnd}
            />
          </div>

          <div className="mt-auto flex items-center gap-2 border-t border-jn-line pt-3 text-xs text-jn-text-3">
            <Icon name="info" size="sm" className="shrink-0" />
            <span>改动即时生效，切换回胶囊样式时保留各自缩放比例</span>
          </div>
        </SectionCard>

        {/* 右卡：智能跟随与多岛刷新 */}
        <SectionCard
          icon="navProviders"
          title="智能跟随与多岛刷新"
          subtitle="与胶囊共用同一套账号监听和分身数据"
        >
          <SmartFollowBody
            linkage={linkage}
            disabled={disabled || linkageSaving}
            ignoredCount={ignoredCount}
            onClearIgnored={onClearIgnored}
            onPatch={onLinkagePatch}
            footer={
              <div className="flex flex-wrap items-center gap-2 border-t border-jn-line pt-3">
                <Icon name="refresh" size="sm" className="text-jn-text-2" />
                <span className="text-xs font-semibold text-jn-text-2">刷新间隔</span>
                <Select
                  variant="field"
                  width="full"
                  className="h-8 w-[90px]"
                  label="自动刷新间隔"
                  disabled={disabled || savingKey("refresh_minutes")}
                  value={String(settings.refresh_minutes)}
                  options={REFRESH_OPTIONS}
                  onChange={(v) => onDisplayPatch({ refresh_minutes: Number(v) })}
                />
                <span className="flex-1" />
                <IslandActionButton action="refresh" icon="refresh" label="立即刷新" done="已开始刷新" />
                <Button kind="soft" size="sm" icon="copy" onClick={onToggleClones}>
                  {clonesOpen ? "收起分身" : `分身 ${islandCount}/${MAX_ISLANDS}`}
                </Button>
              </div>
            }
          />
        </SectionCard>
      </div>

      {/* 按需展开的完整分身管理表 */}
      <Collapse open={clonesOpen}>
        <IslandClonesTable settings={settings} ready={ready} />
      </Collapse>
    </div>
  )
}
