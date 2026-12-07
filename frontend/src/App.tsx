import { resolveDarkTheme } from "@/lib/displayPreferences"
import { lazy, Suspense, useEffect, useState } from "react"
import { Moon, Sun } from "lucide-react"
import { cn } from "@/lib/utils"
import { AppIcon } from "@/components/brand/AppIcon"
import { isTauri } from "@/lib/api"
import { useSettings } from "@/hooks/useSettings"
import { useSystemDark } from "@/hooks/useSystemDark"
import { useI18n, useSyncLanguage } from "@/i18n"
const ContextMenuWindow = lazy(() => import("@/views/ContextMenuWindow").then((module) => ({ default: module.ContextMenuWindow })))
const TraySummaryWindow = lazy(() => import("@/views/TraySummaryWindow").then((module) => ({ default: module.TraySummaryWindow })))
const IslandWindow = lazy(() => import("@/views/IslandWindow").then((module) => ({ default: module.IslandWindow })))
const BotOrbWindow = lazy(() => import("@/views/capsule/BotOrbWindow").then((module) => ({ default: module.BotOrbWindow })))
const MainPanelWindow = lazy(() => import("@/views/MainPanelWindow").then((module) => ({ default: module.MainPanelWindow })))

/**
 * 应用外壳。
 *
 * Tauri 窗口按用途分离，用查询参数区分：
 *   ?window=island   → 灵动岛（常驻，只加载摘要）
 *   ?window=bot-orb  → 独立 Bot 圆球（懒创建，300×300 固定透明舞台）
 *   ?window=menu     → 按需创建的自绘菜单
 *   默认              → 主面板
 */

type View = "panel" | "island" | "bot-orb" | "menu" | "tray-summary"

function useTheme() {
  const cfg = useSettings()
  const [previewDark, setPreviewDark] = useState(false)
  const systemDark = useSystemDark()
  const dark = isTauri ? resolveDarkTheme(cfg.settings.theme, systemDark) : previewDark
  useEffect(() => {
    const root = document.documentElement
    const changed = root.classList.contains("dark") !== dark
    if (changed) root.classList.add("theme-transition")
    root.classList.toggle("dark", dark)
    const timer = window.setTimeout(() => root.classList.remove("theme-transition"), 200)
    return () => { window.clearTimeout(timer); root.classList.remove("theme-transition") }
  }, [dark])
  return { dark, setDark: setPreviewDark }
}

function AppContent() {
  const cfg = useSettings()
  useSyncLanguage(cfg.settings.language)
  const { t, isEn } = useI18n()
  const { dark, setDark } = useTheme()
  const params = new URLSearchParams(window.location.search)
  const initial = (params.get("window") as View) ?? "panel"
  const [view, setView] = useState<View>(initial)

  /*
   * 桌面端（Tauri）直接渲染窗口本体，**不套预览外壳**。
   * 顶部那条「前端预览 / 主面板 / 灵动岛 / 画布对照」只在浏览器里用于对照设计，
   * 放进真实窗口会把灵动岛挤没。
   */
  if (initial === "menu") return <ContextMenuWindow />
  if (initial === "tray-summary") return <TraySummaryWindow />

  if (isTauri) {
    if (initial === "island") {
      // 灵动岛窗口 400×92、无边框、透明：背景必须透明，由岛自己画圆角与阴影
      return (
        <div className="flex h-full w-full items-start justify-start overflow-hidden bg-transparent">
          <IslandWindow />
        </div>
      )
    }
    if (initial === "bot-orb") {
      return (
        <div className="flex h-full w-full items-start justify-start overflow-hidden bg-transparent">
          <BotOrbWindow />
        </div>
      )
    }
    // 主面板窗口：铺满整个窗口，不要预览里的固定宽度与外边距
    return (
      <div className="h-dvh w-full overflow-hidden bg-jn-stage">
        <MainPanelWindow embedded />
      </div>
    )
  }

  return (
    <div className="min-h-full w-full bg-jn-well">
      <header className="sticky top-0 z-20 flex w-full items-center gap-3 border-b border-jn-line bg-jn-surface px-5 py-2.5">
        <AppIcon size={18} />
        <span className="text-sm font-semibold text-jn-text">Jolu</span>
        <span className="text-[12px] text-jn-text-3">{t("前端预览 · 数据均为设计示例")}</span>
        <span className="flex-1" />
        {(
          [
            ["panel", t("主面板")],
            ["island", t("灵动岛")],
            ["bot-orb", t("独立圆球")],
          ] as [View, string][]
        ).map(([v, l]) => (
          <button
            key={v}
            type="button"
            onClick={() => setView(v)}
            className={cn(
              "jn-interactive rounded-full border px-3 py-1.5 text-xs font-medium",
              view === v ? "border-jn-primary bg-jn-primary-soft font-semibold text-jn-primary-ink" : "border-jn-line bg-jn-surface text-jn-text-2 hover:bg-jn-well",
            )}
          >
            {l}
          </button>
        ))}
        <button
          type="button"
          onClick={() => void cfg.setLanguage(isEn ? "zh-CN" : "en")}
          className="jn-interactive flex h-8 items-center justify-center rounded-full border border-jn-line bg-jn-surface px-2.5 text-xs font-medium text-jn-text-2 hover:bg-jn-well"
          aria-label={t("切换语言")}
        >
          {isEn ? "中文" : "EN" /* i18n-ignore */}
        </button>
        <button
          type="button"
          onClick={() => setDark(!dark)}
          className="jn-interactive grid size-8 place-items-center rounded-full border border-jn-line bg-jn-surface text-jn-text-2 hover:bg-jn-well"
          aria-label={t("切换主题")}
        >
          {dark ? <Sun className="size-3.5" /> : <Moon className="size-3.5" />}
        </button>
      </header>

      <main className="flex w-full justify-center p-8">
        {view === "panel" && <MainPanelWindow />}
        {view === "island" && (
          <div className="flex min-h-[70vh] items-start justify-center pt-20">
            <IslandWindow />
          </div>
        )}
        {view === "bot-orb" && (
          <div className="flex min-h-[70vh] items-start justify-center pt-6">
            <BotOrbWindow />
          </div>
        )}
      </main>
    </div>
  )
}

export default function App() {
  return <Suspense fallback={null}><AppContent /></Suspense>
}
