import { i18nKey, t } from "../i18n/core.ts"

/**
 * 主窗口导航（Jolu.pen 模块 A：侧栏 + 内容页头）。
 *
 * 侧栏顺序与文案取自 Jolu.pen 画板 01；托盘、灵动岛菜单发来的跳转意图在这里换算成页面，
 * 便于 node --test 直接验证。
 */

export type MainPage = "island" | "providers" | "checkin" | "usage" | "sessions" | "automation" | "skills" | "agents" | "gateway" | "settings"

export interface MainPageItem {
  id: MainPage
  label: string
}

/** 侧栏上部的九个模块；「设置」固定在侧栏底部，单独列出。
 *  R2 / V5（Jolu.pen「统一网关 · R2 重设计」）：原「统一网关」拆成「Agent」（管工具）与「模型路由」（管请求怎么走），
 *  模型路由沿用页面 id `gateway`，旧的默认页面 / 上次页面设置照常可用。 */
export const PRIMARY_PAGES: readonly MainPageItem[] = [
  { id: "island", label: i18nKey("灵动岛") },
  { id: "providers", label: i18nKey("供应商") },
  { id: "checkin", label: i18nKey("一键签到") },
  { id: "usage", label: i18nKey("用量统计") },
  { id: "sessions", label: i18nKey("会话线程") },
  { id: "automation", label: i18nKey("自动化") },
  { id: "skills", label: i18nKey("扩展与工具") },
  { id: "agents", label: i18nKey("Agent") },
  { id: "gateway", label: i18nKey("模型路由") },
]

export const SETTINGS_PAGE: MainPageItem = { id: "settings", label: i18nKey("设置") }

function rawPageLabel(page: MainPage): string {
  return page === "settings" ? SETTINGS_PAGE.label : PRIMARY_PAGES.find((item) => item.id === page)?.label ?? ""
}

export function pageLabel(page: MainPage): string {
  const raw = rawPageLabel(page)
  return raw ? t(raw) : ""
}

/** 设置「默认打开页面」：上次访问的页面，或八个页面之一。 */
export type DefaultPage = "last" | MainPage

const MAIN_PAGES: readonly MainPage[] = [...PRIMARY_PAGES.map((item) => item.id), SETTINGS_PAGE.id]

/** 没有可用的上次页面、或设置值无法识别时的回退页面 */
const FALLBACK_PAGE: MainPage = "usage"

function isMainPage(value: string | null | undefined): value is MainPage {
  return typeof value === "string" && (MAIN_PAGES as readonly string[]).includes(value)
}

/** 下拉框选项：「上次访问的页面」加八个页面（侧栏顺序，设置在最后）。 */
export const DEFAULT_PAGE_OPTIONS: readonly { value: DefaultPage; label: string }[] = [
  { value: "last", label: i18nKey("上次访问的页面") },
  ...MAIN_PAGES.map((id) => ({ value: id, label: rawPageLabel(id) })),
]

/** 设置值来自后端 JSON，可能是旧版本或被手改过的值，统一按字符串校验 */
export function resolveOpenPage(defaultPage: string, lastPage: string | null): MainPage {
  if (defaultPage === "last") return isMainPage(lastPage) ? lastPage : FALLBACK_PAGE
  return isMainPage(defaultPage) ? defaultPage : FALLBACK_PAGE
}

/** 托盘 / 菜单的跳转意图；结构与后端 MainIntent 一致（关于弹窗不切页面，不在这里处理） */
export type NavigationIntent =
  | { kind: "providers"; connection_id: string }
  | { kind: "overview"; settings?: { default_page?: string; last_page?: string | null } }
  | { kind: "settings"; section: string }
  /** 点击任务通知：打开自动化页并选中对应任务。 */
  | { kind: "automation"; task_id: number }
  /** 灵动岛快捷动作「建自动化」：打开自动化页并唤起新建任务弹窗。 */
  | { kind: "automation_new"; platform: string | null; session_id: string | null }
  /** 灵动岛点会话：打开会话线程并定位。 */
  | { kind: "sessions"; platform: string; session_id: string }
  /** 灵动岛「查看用量」：打开用量统计并按今天预筛。 */
  | { kind: "usage"; platform: string | null; connection_id: string | null }

export function pageForIntent(intent: NavigationIntent): MainPage {
  if (intent.kind === "providers") return "providers"
  if (intent.kind === "overview") return resolveOpenPage(intent.settings?.default_page ?? "last", intent.settings?.last_page ?? null)
  if (intent.kind === "automation" || intent.kind === "automation_new") return "automation"
  if (intent.kind === "sessions") return "sessions"
  if (intent.kind === "usage") return "usage"
  if (intent.section === "island") return "island"
  if (intent.section === "gateway") return "gateway"
  if (intent.section === "connections") return "providers"
  if (intent.section === "checkin") return "checkin"
  if (intent.section === "sessions") return "sessions"
  if (intent.section === "automation") return "automation"
  return "settings"
}

export const SIDEBAR_KEY = "jolu:main:sidebarCollapsed"

type StorageLike = Pick<Storage, "getItem" | "setItem">

/** 侧栏收起状态只是本机偏好：读不到就按展开处理 */
export function readSidebarCollapsed(storage: StorageLike = localStorage): boolean {
  try {
    return storage.getItem(SIDEBAR_KEY) === "1"
  } catch {
    return false
  }
}

export function writeSidebarCollapsed(collapsed: boolean, storage: StorageLike = localStorage): void {
  try {
    storage.setItem(SIDEBAR_KEY, collapsed ? "1" : "0")
  } catch {
    // 存不进去只影响下次打开时的默认形态
  }
}
