import { api, isTauri } from "./api"
import { automationApi } from "./automationApi"
import { DIRECT_CAPABLE_AGENTS } from "./directWiringApi"
import { gatewayApi } from "./gatewayApi"
import type { MainPage } from "./mainNavigation"
import { mcpApi } from "./mcpApi"
import { pageSnapshotsApi } from "./pageSnapshotsApi"
import { queryCache } from "./queryCache"
import { settingsApi } from "./settingsApi"
import { skillsApi } from "./skillsApi"
import { rangeToMillis, todayRange } from "./usageStats"

const PREFETCH_COOLDOWN_MS = 12_000
const lastPrefetchedAt = new Map<MainPage, number>()

export const SNAPSHOT_CACHE_KEYS = {
  agents: "snapshot:agents-core",
  agentsDiscovery: "snapshot:agents-discovery",
  gateway: "snapshot:gateway-page",
  providers: "snapshot:providers-routing",
} as const

/**
 * 侧栏悬停 / 主窗口空闲时的轻量 Rust 数据预热：
 * 全部走 SQLite WAL 并发只读或短缓存命令，12s 内去重，让首次点击每个主页面都能帧 0 秒开。
 */
export function prefetchPageData(page: MainPage) {
  if (!isTauri) return
  const now = Date.now()
  const prev = lastPrefetchedAt.get(page) ?? 0
  if (now - prev < PREFETCH_COOLDOWN_MS) return
  lastPrefetchedAt.set(page, now)

  switch (page) {
    case "agents":
      if (!queryCache.get(SNAPSHOT_CACHE_KEYS.agents)) {
        void pageSnapshotsApi
          .agentsCore(DIRECT_CAPABLE_AGENTS)
          .then((snap) => queryCache.set(SNAPSHOT_CACHE_KEYS.agents, snap))
          .catch(() => {})
      }
      if (!queryCache.get(SNAPSHOT_CACHE_KEYS.agentsDiscovery)) {
        void gatewayApi
          .agentDiscovery(false)
          .then((list) => queryCache.set(SNAPSHOT_CACHE_KEYS.agentsDiscovery, list))
          .catch(() => {})
      }
      return
    case "gateway":
      if (!queryCache.get(SNAPSHOT_CACHE_KEYS.gateway)) {
        const statsWindow = rangeToMillis(todayRange(new Date()))
        void pageSnapshotsApi
          .gatewayPage("today", 240, statsWindow.start, statsWindow.end)
          .then((snap) => queryCache.set(SNAPSHOT_CACHE_KEYS.gateway, { snap, updatedAt: Date.now() }))
          .catch(() => {})
      }
      return
    case "providers":
      if (!queryCache.get(SNAPSHOT_CACHE_KEYS.providers)) {
        void pageSnapshotsApi
          .providersRouting()
          .then((snap) => queryCache.set(SNAPSHOT_CACHE_KEYS.providers, snap))
          .catch(() => {})
      }
      return
    case "sessions": {
      const key = `sessions:${JSON.stringify([null, null, "all", ""])}`
      if (!queryCache.get(key)) {
        void api
          .sessionsList({ platform: null, connection: null, project: null, since: null, search: null })
          .then((res) => queryCache.set(key, res))
          .catch(() => {})
      }
      return
    }
    case "automation":
      if (!queryCache.get("automation:overview")) {
        void automationApi
          .overview()
          .then((res) => queryCache.set("automation:overview", res))
          .catch(() => {})
      }
      return
    case "skills":
      if (!queryCache.get("skills:claude")) {
        void skillsApi
          .overview("claude", false)
          .then((res) => queryCache.set("skills:claude", res))
          .catch(() => {})
      }
      if (!queryCache.get("mcp:overview")) {
        void mcpApi
          .overview()
          .then((res) => queryCache.set("mcp:overview", res))
          .catch(() => {})
      }
      return
    case "settings":
      if (queryCache.get("settings:autostart") === null) {
        void api.autostartStatus().then((on) => queryCache.set("settings:autostart", on)).catch(() => {})
      }
      if (!queryCache.get("settings:dataInfo")) {
        void api.dataInfo().then((info) => queryCache.set("settings:dataInfo", info)).catch(() => {})
      }
      if (!queryCache.get("settings:storageCounts")) {
        void settingsApi.storageCounts().then((c) => queryCache.set("settings:storageCounts", c)).catch(() => {})
      }
      return
    default:
      return
  }
}
