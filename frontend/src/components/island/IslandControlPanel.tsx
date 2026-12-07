import { useEffect, useState } from "react"
import { i18nKey, useI18n } from "@/i18n"
import { api, isTauri, type AppSettings, type DockEdgeDto, type IslandStyle } from "@/lib/api"
import { cloneActions, islandCount, islandProfile } from "@/lib/islandProfile"
import { useSettings } from "@/hooks/useSettings"
import { cn } from "@/lib/utils"
import { Icon, type IconName } from "@/icons"

const DOCK_POSITIONS: { id: DockEdgeDto | "free"; label: string; icon: IconName }[] = [
  { id: "free", label: i18nKey("悬浮"), icon: "appWindow" },
  { id: "top", label: i18nKey("顶"), icon: "panelTop" },
  { id: "bottom", label: i18nKey("底"), icon: "panelBottom" },
  { id: "left", label: i18nKey("左"), icon: "panelLeft" },
  { id: "right", label: i18nKey("右"), icon: "panelRight" },
]

const SHRINK_SCALES = [75, 100, 125] as const

/**
 * 展开态内置「窗口控制面」（I-08）：
 * - 与长按 Bot 的 5 项业务快捷动作彻底零重合，仅管理灵动岛窗口自身；
 * - 由胶囊展开卡片与经典展开卡片共用，右键灵动岛或点击顶栏 ⚙ 直接原地翻切。
 */
export function IslandControlPanel({
  style,
  settings,
  cloneId,
  onBack,
  onCollapse,
  onFeedback,
  orbDetached = false,
  onToggleOrb,
}: {
  style: IslandStyle
  settings: AppSettings
  cloneId: string | null
  onBack: () => void
  onCollapse?: () => void
  onFeedback?: (text: string) => void
  orbDetached?: boolean
  onToggleOrb?: () => void
}) {
  const { t } = useI18n()
  const cfg = useSettings()
  const [busy, setBusy] = useState(false)
  const [confirmDestroy, setConfirmDestroy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!confirmDestroy) return
    const timer = window.setTimeout(() => setConfirmDestroy(false), 3500)
    return () => window.clearTimeout(timer)
  }, [confirmDestroy])

  const profile = islandProfile(settings, cloneId)
  const total = islandCount(settings)
  const { canCreate, canDestroy } = cloneActions(total)
  const currentPos: DockEdgeDto | "free" = profile.dock.edge ?? "free"
  const cloneIndex = cloneId ? settings.island_clones.findIndex((c) => c.id === cloneId) : -1
  const islandTitle = cloneId ? t("分身 {index}", { index: cloneIndex >= 0 ? cloneIndex + 1 : "" }).trim() : t("本体")

  const run = async (fn: () => Promise<unknown>, okMsg?: string) => {
    if (busy) return
    setBusy(true)
    setError(null)
    try {
      await fn()
      if (okMsg) onFeedback?.(okMsg)
    } catch (reason) {
      setError(String(reason))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div
      data-island-control-panel
      onPointerDown={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      className="cap-ctrl-panel"
    >
      {/* 顶部返回 + 身份与岛计数 */}
      <div className="cap-ctrl-head">
        <button type="button" onClick={onBack} className="cap-ctrl-back">
          <Icon name="arrowLeft" size="xs" />
          <span>{t("返回看板")}</span>
        </button>
        <span className="min-w-0 flex-1 truncate text-xs font-semibold text-[var(--pn-capsule-text)]">
          {t("{title} · 窗口控制", { title: islandTitle })}
        </span>
        <span className="tnum font-mono text-[10.5px] font-semibold text-[var(--pn-capsule-green)]">
          {t("{total}/8 岛", { total })}
        </span>
      </div>

      {/* 4 枚窗口快键磁贴（置顶 / 免打扰 / 主面板 / 隐藏岛；不重复长按 Bot 的业务动作） */}
      <div className="grid grid-cols-4 gap-1.5">
        <ControlTile
          icon="pin"
          label={settings.always_on_top ? t("已置顶") : t("未置顶")}
          active={settings.always_on_top}
          disabled={busy}
          onClick={() => void run(() => cfg.setTopmost(!settings.always_on_top), settings.always_on_top ? t("已取消置顶") : t("已置顶"))}
        />
        <ControlTile
          icon="bellOff"
          label={settings.dnd ? t("免打扰开") : t("免打扰")}
          active={settings.dnd}
          disabled={busy}
          onClick={() => void run(() => cfg.setDnd(!settings.dnd), settings.dnd ? t("已关闭免打扰") : t("已开启免打扰"))}
        />
        <ControlTile
          icon="panelOpen"
          label={t("主面板")}
          disabled={busy}
          onClick={() => {
            if (isTauri) {
              void run(() => api.openMainSection("island")).then(() => onCollapse?.())
            } else {
              onFeedback?.(t("预览：打开主面板"))
            }
          }}
        />
        <ControlTile
          icon="eyeOff"
          label={total > 1 ? t("隐藏全部") : t("隐藏岛")}
          disabled={busy || !isTauri}
          onClick={() => void run(() => cfg.setIslandVisible(false))}
        />
      </div>

      {/* 一行 5 位停靠条（消灭二级子菜单） */}
      <div className="cap-ctrl-pos" role="radiogroup" aria-label={t("停靠位置")}>
        {DOCK_POSITIONS.map((pos) => {
          const active = currentPos === pos.id
          const posLabel = t(pos.label)
          return (
            <button
              key={pos.id}
              type="button"
              role="radio"
              aria-checked={active}
              disabled={busy}
              onClick={() => {
                if (isTauri) {
                  void run(() => api.islandPosition(pos.id === "free" ? null : pos.id, cloneId))
                } else {
                  onFeedback?.(t("预览：切换至{pos}", { pos: posLabel }))
                }
              }}
              className={cn("cap-ctrl-pos-btn", active && "cap-ctrl-pos-btn-on")}
            >
              <Icon name={pos.icon} size="xs" />
              <span>{posLabel}</span>
            </button>
          )
        })}
      </div>

      {/* 经典样式专属：停靠条尺寸快调 */}
      {style === "classic" && (
        <div className="cap-ctrl-shrink">
          <span className="text-[11px] font-medium text-[var(--pn-capsule-text-2)]">{t("停靠条尺寸")}</span>
          <div className="cap-ctrl-seg">
            {SHRINK_SCALES.map((pct) => {
              const active = settings.island_shrink_scale === pct
              return (
                <button
                  key={pct}
                  type="button"
                  disabled={busy}
                  onClick={() => void run(() => cfg.setDisplayPreferences({ island_shrink_scale: pct }))}
                  className={cn("cap-ctrl-seg-btn font-mono", active && "cap-ctrl-seg-btn-on")}
                >
                  {pct}%
                </button>
              )
            })}
          </div>
        </div>
      )}

      {/* 样式快切 + 开启分身 + 灵动岛设置 */}
      <div className="flex items-center gap-1.5">
        <div className="cap-ctrl-seg" role="radiogroup" aria-label={t("灵动岛样式")}>
          {(
            [
              ["classic", t("经典")],
              ["capsule", t("胶囊")],
            ] as const
          ).map(([id, label]) => {
            const active = style === id
            return (
              <button
                key={id}
                type="button"
                role="radio"
                aria-checked={active}
                disabled={busy}
                onClick={() => {
                  if (active) return
                  void run(() => cfg.setIslandStyle(id), id === "capsule" ? t("已切至胶囊样式") : t("已切至经典样式"))
                }}
                className={cn("cap-ctrl-seg-btn", active && "cap-ctrl-seg-btn-on")}
              >
                {label}
              </button>
            )
          })}
        </div>

        <button
          type="button"
          disabled={busy || !canCreate || !isTauri}
          onClick={() => void run(() => api.islandAction("clone_create", cloneId), t("已开启新分身"))}
          className="cap-ctrl-action flex-1"
        >
          <Icon name="copyPlus" size="xs" className="text-[var(--pn-capsule-green)]" />
          <span>{t("开启分身")}</span>
        </button>

        <button
          type="button"
          disabled={busy}
          onClick={() => {
            if (isTauri) {
              void run(() => api.openMainSection("island")).then(() => onCollapse?.())
            } else {
              onFeedback?.(t("预览：打开灵动岛设置"))
            }
          }}
          className="cap-ctrl-action text-[var(--pn-capsule-green)]"
        >
          <Icon name="sliders" size="xs" />
          <span>{t("设置")}</span>
        </button>
      </div>

      {/* I-24 独立 Bot 圆球快捷入口（鼠标党与无障碍兜底） */}
      {style === "capsule" && onToggleOrb && (
        <div className="flex items-center gap-1.5 border-t border-white/10 pt-2">
          <button
            type="button"
            disabled={busy}
            onClick={() => {
              onToggleOrb()
              onCollapse?.()
            }}
            className="cap-ctrl-action flex-1 text-[var(--pn-capsule-green)]"
          >
            <Icon name={orbDetached ? "dock" : "bot"} size="xs" />
            <span>{orbDetached ? t("召回独立圆球") : t("放出独立 Bot 圆球")}</span>
          </button>
        </div>
      )}

      {/* 多岛专属行（≥2 个岛才出现，单岛零灰显占位） */}
      {total > 1 && (
        <div className="flex items-center gap-1.5 border-t border-white/10 pt-2">
          {cloneId && (
            <button
              type="button"
              disabled={busy || !isTauri}
              onClick={() => void run(() => api.islandAction("clone_promote", cloneId), t("已设为主关注"))}
              className="cap-ctrl-action flex-1 text-[var(--pn-capsule-green)]"
            >
              <Icon name="crown" size="xs" />
              <span>{t("以此分身为主")}</span>
            </button>
          )}
          {canDestroy && (
            <button
              type="button"
              disabled={busy || !isTauri}
              onClick={() => {
                if (!confirmDestroy) {
                  setConfirmDestroy(true)
                  return
                }
                setConfirmDestroy(false)
                void run(() => api.islandAction("clone_destroy", cloneId))
              }}
              className={cn("cap-ctrl-action cap-ctrl-danger", !cloneId && "flex-1")}
            >
              <Icon name="delete" size="xs" />
              <span>{confirmDestroy ? t("再点确认销毁") : cloneId ? t("销毁此分身") : t("销毁此岛")}</span>
            </button>
          )}
        </div>
      )}

      {error && (
        <p role="alert" className="text-[10.5px] text-[var(--pn-capsule-red)]">
          {error}
        </p>
      )}
    </div>
  )
}

function ControlTile({
  icon,
  label,
  active = false,
  disabled = false,
  onClick,
}: {
  icon: IconName
  label: string
  active?: boolean
  disabled?: boolean
  onClick: () => void
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className={cn("cap-ctrl-tile", active && "cap-ctrl-tile-on")}
    >
      <Icon name={icon} size="sm" className={active ? "text-[var(--pn-capsule-green)]" : "text-[var(--pn-capsule-text)]"} />
      <span>{label}</span>
    </button>
  )
}
