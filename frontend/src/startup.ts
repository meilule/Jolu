import { invoke } from "@tauri-apps/api/core"
import { listen } from "@tauri-apps/api/event"
import { installContextMenuGuard } from "./lib/contextMenuGuard"
import { EVENTS, type EventPayloads } from "./lib/events"

installContextMenuGuard()

// 主题与语言由后端经 ?theme= 与 ?lang= 传入，设好后再显示，避免深色主题或语言闪变
const params = new URLSearchParams(location.search)
const theme = params.get("theme")
document.documentElement.dataset.theme = theme === "light" || theme === "dark" ? theme : "system"
const rawLang = params.get("lang")
const isEn = rawLang === "en" || (rawLang === "system" && !navigator.language.toLowerCase().startsWith("zh"))
document.documentElement.lang = isEn ? "en" : "zh-CN"
document.title = isEn ? "Jolu · Starting" : /* i18n-ignore */ "Jolu · 启动中"
requestAnimationFrame(() => document.documentElement.classList.add("ready"))

const status = document.getElementById("status")!
const failure = document.getElementById("failure")!
const detail = document.getElementById("detail")!
const failureTitle = document.querySelector(".failure-title")
const retryBtn = document.getElementById("retry")!
const quitBtn = document.getElementById("quit")!
if (isEn) {
  status.textContent = "Starting Jolu"
  if (failureTitle) failureTitle.textContent = "Jolu failed to start"
  retryBtn.textContent = "Retry"
  quitBtn.textContent = "Quit"
}
let timeout: number | undefined

const showError = (message: string) => {
  window.clearTimeout(timeout)
  status.textContent = isEn ? "Jolu failed to start" : /* i18n-ignore */ "Jolu 未能启动"
  detail.textContent = message || (isEn ? "Please retry. If the issue persists, check the local data directory." : /* i18n-ignore */ "请重试；若问题持续，请检查本地数据目录。")
  failure.hidden = false
}

void listen<EventPayloads["startup-error"]>(EVENTS.STARTUP_ERROR, (event) => showError(event.payload))
void invoke<string | null>("startup_error").then((error) => { if (error) showError(error) }).catch(() => {})

retryBtn.addEventListener("click", () => {
  failure.hidden = true
  status.textContent = isEn ? "Restarting Jolu" : /* i18n-ignore */ "正在重新启动 Jolu"
  scheduleTimeout()
  void invoke<string>("retry_startup").catch((error) => showError(String(error || (isEn ? "Retry failed. Please quit and reopen." : /* i18n-ignore */ "重试失败，请退出后重新打开。"))))
})

quitBtn.addEventListener("click", () => { void invoke("quit_startup") })

/** 就绪即进入主窗口，不设人为等待；长时间没有就绪时才给出重试入口 */
function scheduleTimeout() {
  window.clearTimeout(timeout)
  timeout = window.setTimeout(() => {
    if (failure.hidden) showError(isEn ? "Startup is taking longer than expected. Click Retry to try again." : /* i18n-ignore */ "启动时间较长，请点击重试。")
  }, 15000)
}

scheduleTimeout()
