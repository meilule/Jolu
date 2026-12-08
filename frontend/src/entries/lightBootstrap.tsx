import { Suspense, useEffect, type ReactNode } from "react"
import { createRoot } from "react-dom/client"
import { useSyncLanguage } from "@/i18n"
import { useSettings } from "@/hooks/useSettings"
import { useSystemDark } from "@/hooks/useSystemDark"
import { isTauri } from "@/lib/api"
import { resolveDarkTheme } from "@/lib/displayPreferences"
import { installContextMenuGuard } from "@/lib/contextMenuGuard"
import "./light.css"

function LightWindowShell({ children }: { children: ReactNode }) {
  const cfg = useSettings()
  useSyncLanguage(cfg.settings.language)
  const systemDark = useSystemDark()
  const previewDark = !isTauri && new URLSearchParams(window.location.search).get("theme") === "dark"
  const dark = isTauri ? resolveDarkTheme(cfg.settings.theme, systemDark) : (previewDark || resolveDarkTheme(cfg.settings.theme, systemDark))

  useEffect(() => {
    const root = document.documentElement
    const changed = root.classList.contains("dark") !== dark
    if (changed) root.classList.add("theme-transition")
    root.classList.toggle("dark", dark)
    const timer = window.setTimeout(() => root.classList.remove("theme-transition"), 200)
    return () => {
      window.clearTimeout(timer)
      root.classList.remove("theme-transition")
    }
  }, [dark])

  return <Suspense fallback={null}>{children}</Suspense>
}

export function mountLightWindow(render: () => ReactNode): void {
  installContextMenuGuard()
  document.documentElement.classList.add("island-window")
  createRoot(document.getElementById("root")!).render(
    <LightWindowShell>{render()}</LightWindowShell>,
  )
}
