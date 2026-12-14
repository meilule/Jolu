import { useState } from "react"
import { CircleCheck, MessageSquare, Monitor, Moon, Palette, Sparkles, Sun, TextCursorInput, type LucideIcon } from "lucide-react"
import { cn } from "@/lib/utils"
import { isTauri } from "@/lib/api"
import { settingsApi } from "@/lib/settingsApi"
import { i18nKey, useI18n } from "@/i18n"
import { useSettings } from "@/hooks/useSettings"
import { useSystemReducedMotion } from "@/hooks/useSystemReducedMotion"
import { useToast } from "@/components/ui/Toast"
import { DENSITY_LABEL, ZOOM_STEPS, normalizeDensity, normalizeZoom, reduceMotionHint, type Density } from "@/lib/appearance"
import { ActionButton, Segmented, SettingsGroup, SettingsRow, Switch } from "./settingsUi"

type Cfg = ReturnType<typeof useSettings>
type Theme = "light" | "dark" | "system"

/** 缩略界面配色取自画板 88（固定色，不随当前主题变化） */
const THEMES: { value: Theme; label: string; icon: LucideIcon; bg: string; side: string; line: string }[] = [
  { value: "light", label: i18nKey("浅色"), icon: Sun, bg: "#FFFFFF", side: "#F3F4F5", line: "#F3F4F5" },
  { value: "dark", label: i18nKey("深色"), icon: Moon, bg: "#181A19", side: "#2A2D2B", line: "#2A2D2B" },
  { value: "system", label: i18nKey("跟随系统"), icon: Monitor, bg: "#FFFFFF", side: "#2A2D2B", line: "#2A2D2B" },
]

/** 外观（画板 88）：界面主题、界面缩放、列表密度与减少动效；后三项只作用于主窗口 */
export function AppearanceSection({ cfg }: { cfg: Cfg }) {
  const { t } = useI18n()
  const toast = useToast()
  const theme = cfg.settings.theme as Theme
  const disabled = !cfg.ready
  const zoom = normalizeZoom(cfg.settings.main_zoom)
  const density = normalizeDensity(cfg.settings.list_density)
  const motionHint = reduceMotionHint(useSystemReducedMotion())
  const [resettingSize, setResettingSize] = useState(false)

  const handleResetWindowSize = () => {
    if (!isTauri || resettingSize) return
    setResettingSize(true)
    void settingsApi
      .resetMainWindowSize()
      .then(([width, height]) => {
        toast.success(t("已重置为默认尺寸（{width} × {height}）", { width, height }))
      })
      .catch((error) => {
        toast.danger(t("重置窗口尺寸失败"), String(error))
      })
      .finally(() => setResettingSize(false))
  }

  return (
    <>
      <SettingsGroup icon={Palette} title={t("界面主题")}>
        <div role="radiogroup" aria-label={t("界面主题")} className="grid grid-cols-3 gap-3 pb-4">
          {THEMES.map((item) => {
            const active = theme === item.value
            const Icon = item.icon
            return (
              <button
                key={item.value}
                type="button"
                role="radio"
                aria-checked={active}
                disabled={disabled || cfg.isSaving("theme")}
                onClick={() => void cfg.setTheme(item.value)}
                className={cn(
                  "flex min-w-0 flex-col gap-2.5 rounded-[10px] border p-2.5 text-left outline-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-jn-primary disabled:cursor-not-allowed",
                  active ? "border-jn-primary bg-jn-primary-wash" : "border-jn-line bg-jn-surface hover:bg-jn-stage",
                )}
              >
                <span aria-hidden className="flex h-[72px] gap-2 rounded-md p-2" style={{ background: item.bg }}>
                  <span className="w-6 rounded-[3px]" style={{ background: item.side }} />
                  <span className="flex flex-1 flex-col gap-[7px]">
                    <span className="h-4 rounded-[3px] bg-jn-primary" />
                    <span className="h-2 rounded-sm" style={{ background: item.line }} />
                    <span className="h-2 rounded-sm" style={{ background: item.line }} />
                  </span>
                </span>
                <span className="flex items-center gap-[7px]">
                  <Icon aria-hidden className={cn("size-4", active ? "text-jn-primary-ink" : "text-jn-text-3")} />
                  <span className="flex-1 text-xs text-jn-text">{t(item.label)}</span>
                  <CircleCheck aria-hidden className={cn("size-[15px]", active ? "text-jn-primary-ink" : "text-transparent")} />
                </span>
              </button>
            )
          })}
        </div>
      </SettingsGroup>

      <SettingsGroup icon={TextCursorInput} title={t("阅读与布局")}>
        <SettingsRow
          title={t("界面缩放")}
          desc={t("灵动岛保持独立大小")}
          control={
            <Segmented<string>
              label={t("界面缩放")}
              value={String(zoom)}
              disabled={disabled || cfg.isSaving("main_zoom")}
              onChange={(value) => void cfg.setAppearance({ main_zoom: Number(value) })}
              items={ZOOM_STEPS.map((step) => ({ value: String(step), label: `${step}%` }))}
            />
          }
        />
        <SettingsRow
          title={t("列表密度")}
          desc={t("会话、用量记录与 Skills 列表")}
          control={
            <Segmented<Density>
              label={t("列表密度")}
              value={density}
              disabled={disabled || cfg.isSaving("list_density")}
              onChange={(value) => void cfg.setAppearance({ list_density: value })}
              items={[
                { value: "comfortable", label: t(DENSITY_LABEL.comfortable) },
                { value: "compact", label: t(DENSITY_LABEL.compact) },
              ]}
            />
          }
        />
        <SettingsRow
          title={t("窗口尺寸")}
          desc={t("默认与启动画面一致（1280 × 720），手动调整后会自动保留")}
          control={
            <ActionButton disabled={!isTauri || resettingSize} onClick={handleResetWindowSize}>
              {t("重置为默认尺寸")}
            </ActionButton>
          }
        />
        <div className="mb-4 flex flex-col rounded-[14px] bg-jn-well px-3.5 py-3">
          <div className="flex h-[26px] items-center justify-between text-[11px] text-jn-text-3">
            <span>{t("效果预览")}</span>
            <span>{`${zoom}% · ${t(DENSITY_LABEL[density])}`}</span>
          </div>
          {/* 紧凑态行高 40px → 32px（D-22，画板 88 未画紧凑态，待确认） */}
          {[[t("优化登录流程"), "12.8K Token"], [t("整理接口文档"), "8.4K Token"]].map(([title, tokens]) => (
            <div key={title} className="flex h-10 items-center gap-2 border-t border-jn-line [.density-compact_&]:h-8">
              <MessageSquare aria-hidden className="size-3.5 text-jn-text-3" />
              <span className="flex-1 text-xs text-jn-text">{title}</span>
              <span className="text-[12px] text-jn-primary-ink">{tokens}</span>
            </div>
          ))}
        </div>
      </SettingsGroup>

      <SettingsGroup icon={Sparkles} title={t("动效偏好")}>
        <SettingsRow
          title={t("减少动效")}
          /* 只在系统偏好生效时给提示（画板 88 未画此状态，D-23） */
          desc={motionHint ? t(motionHint) : undefined}
          control={<Switch liquid label={t("减少动效")} on={cfg.settings.reduce_motion} disabled={disabled || cfg.isSaving("reduce_motion")} onChange={(on) => void cfg.setAppearance({ reduce_motion: on })} />}
        />
      </SettingsGroup>
    </>
  )
}
