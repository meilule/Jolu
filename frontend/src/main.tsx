import { StrictMode } from "react"
import { createRoot } from "react-dom/client"
import App from "./App"
import { installContextMenuGuard } from "./lib/contextMenuGuard"
import "./index.css"

installContextMenuGuard()

// 在首帧之前标记灵动岛与独立圆球窗口，避免白色背景闪一下
if (["island", "bot-orb", "menu", "tray-summary"].includes(new URLSearchParams(window.location.search).get("window") ?? "")) {
  document.documentElement.classList.add("island-window")
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
)
