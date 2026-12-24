/**
 * 会话线程页（Jolu.pen 模块 D，画板 40–57）的纯逻辑：项目分组、时间文案、状态与顶部统计。
 */
import { i18nKey, t } from "../i18n/core.ts"
import type { SessionItemDto, SessionStatus } from "./api.ts"

export const UNKNOWN_PROJECT = i18nKey("未识别项目")

/** ZCode 草稿会话的分组名与键：没有项目时 ZCode 为每个会话在 `~/.zcode/workspace/` 下自建一个目录
 * （`draft-<id>`、`<毫秒>-<uuid>` 等），它们不是用户的项目，逐个成组只会刷出一堆单会话「项目」。
 * 参照 magpie `a39b63e` / `7cabf0d`（ZCode 3.17.2 的 workspaceDirectory）。 */
export const ZCODE_DRAFTS = i18nKey("ZCode 草稿会话")
export const ZCODE_DRAFTS_KEY = "zcode:drafts"

export function isZcodeDraft(cwd: string | null): boolean {
  return !!cwd && /[\\/]\.zcode[\\/]workspace[\\/][^\\/]+[\\/]*$/i.test(cwd)
}

/** 项目名取目录最后一段：D:/develop/jolu → jolu */
export function projectName(cwd: string | null): string {
  if (!cwd) return t(UNKNOWN_PROJECT)
  if (isZcodeDraft(cwd)) return t(ZCODE_DRAFTS)
  const parts = cwd.split(/[\\/]+/).filter(Boolean)
  return parts[parts.length - 1] ?? cwd
}

/**
 * 项目分组键：Windows 路径不区分大小写，`\` 与 `/` 视为同一分隔符，去掉末尾分隔符；
 * 未识别项目为 ""。同一目录的 `d:\x` 与 `D:/x` 归入同一项目。
 */
export function projectKey(cwd: string | null): string {
  if (!cwd) return ""
  if (isZcodeDraft(cwd)) return ZCODE_DRAFTS_KEY
  return cwd.replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase()
}

export interface ProjectGroup {
  /** 规范化后的项目键（[`projectKey`]）；未识别项目为 "" */
  key: string
  /** 组内第一条会话的目录原值，用于悬浮提示；未识别项目为 null */
  path: string | null
  name: string
  sessions: SessionItemDto[]
  lastTs: number
}

/** 按项目分组：组内按最近更新排序，组按最近会话排序，「未识别项目」放最后 */
export function groupByProject(sessions: readonly SessionItemDto[], sort: SessionSort = "recent"): ProjectGroup[] {
  const map = new Map<string, ProjectGroup>()
  for (const s of sessions) {
    const key = projectKey(s.cwd)
    const group = map.get(key) ?? { key, path: s.cwd, name: projectName(s.cwd), sessions: [], lastTs: 0 }
    group.sessions.push(s)
    group.lastTs = Math.max(group.lastTs, s.last_ts)
    map.set(key, group)
  }
  const groups = [...map.values()]
  for (const g of groups) g.sessions.sort(sorter(sort))
  // 真实项目 → ZCode 草稿会话 → 未识别项目
  const rank = (g: ProjectGroup) => (!g.key ? 2 : g.key === ZCODE_DRAFTS_KEY ? 1 : 0)
  return groups.sort((a, b) => {
    if (rank(a) !== rank(b)) return rank(a) - rank(b)
    if (sort === "tokens") return groupTokens(b) - groupTokens(a)
    return b.lastTs - a.lastTs
  })
}

export type SessionSort = "recent" | "tokens"

export function consumption(s: Pick<SessionItemDto, "fresh_input" | "cache_read" | "cache_write" | "output">): number {
  return (s.fresh_input ?? 0) + (s.cache_read ?? 0) + (s.cache_write ?? 0) + (s.output ?? 0)
}

function groupTokens(g: ProjectGroup): number {
  return g.sessions.reduce((sum, s) => sum + consumption(s), 0)
}

function sorter(sort: SessionSort) {
  return sort === "tokens"
    ? (a: SessionItemDto, b: SessionItemDto) => consumption(b) - consumption(a)
    : (a: SessionItemDto, b: SessionItemDto) => b.last_ts - a.last_ts
}

function sameDay(a: Date, b: Date): boolean {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate()
}

const pad = (n: number) => String(n).padStart(2, "0")
const hm = (d: Date) => `${pad(d.getHours())}:${pad(d.getMinutes())}`
const md = (d: Date) => `${pad(d.getMonth() + 1)}/${pad(d.getDate())}`

function dayWord(d: Date, now: Date): string {
  if (sameDay(d, now)) return t("今天")
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1)
  if (sameDay(d, yesterday)) return t("昨天")
  return d.getFullYear() === now.getFullYear() ? md(d) : `${d.getFullYear()}/${md(d)}`
}

/** 列表右侧时间：今天写时刻，昨天写「昨天」，更早写日期 */
export function listTime(ts: number, now: Date = new Date()): string {
  const d = new Date(ts)
  return sameDay(d, now) ? hm(d) : dayWord(d, now)
}

/** 详情副标题里的时间段：今天 12:12—12:38；跨天时两端都写日期 */
export function spanLabel(first: number, last: number, now: Date = new Date()): string {
  const a = new Date(first)
  const b = new Date(last)
  if (sameDay(a, b)) return `${dayWord(a, now)} ${hm(a)}—${hm(b)}`
  return `${dayWord(a, now)} ${hm(a)}—${dayWord(b, now)} ${hm(b)}`
}

const STATUS_LABELS: Record<SessionStatus, string> = {
  running: i18nKey("运行中"),
  done: i18nKey("已完成"),
  failed: i18nKey("失败"),
  recent: i18nKey("最近活跃"),
  usage_only: i18nKey("仅用量"),
}

/** 状态文案：运行中 / 已完成 / 失败需要来源事件支持；只有写入时间时写「最近活跃」（画板 46） */
export function statusLabel(status: SessionStatus): string {
  return t(STATUS_LABELS[status])
}

export function sessionTitle(s: Pick<SessionItemDto, "title" | "session_id">): string {
  if (s.title) return s.title
  const bare = s.session_id.startsWith("native:")
    ? s.session_id.split(":").filter(Boolean).pop() ?? s.session_id
    : s.session_id
  return t("会话 {id}", { id: bare.slice(0, 8) })
}

/** 长 ID 中间省略：session_demo_82ac…91f0 */
export function middleEllipsis(id: string, head = 12, tail = 4): string {
  return id.length <= head + tail + 1 ? id : `${id.slice(0, head)}…${id.slice(-tail)}`
}

/**
 * 顶部统计（画板 40）：输入含缓存输入，消耗 = 输入 + 输出，缓存命中 = 缓存读取 ÷ 输入。
 * 任一会话缺某个分项，对应统计显示「—」。
 */
/**
 * 顶部统计只汇总 Token 四项都已知的会话，`unknown` 是被排除的会话数；
 * 全部未知时各项为 null（显示「—」），没有会话时为真实的 0。
 */
export function sessionTotals(sessions: readonly SessionItemDto[]) {
  // 部分平台（如 Antigravity / Codex / Qoder）原生不单列缓存写入，cache_write 为 null 时按 0 计入汇总，
  // 仅当核心三项（fresh_input / cache_read / output）缺失时才归入未知，避免筛选单平台时整行变「—」。
  const known = sessions.filter((s) => s.fresh_input !== null && s.cache_read !== null && s.output !== null)
  const unknown = sessions.length - known.length
  const sum = (pick: (s: SessionItemDto) => number | null) =>
    sessions.length > 0 && known.length === 0 ? null : known.reduce((total, s) => total + (pick(s) ?? 0), 0)
  const fresh = sum((s) => s.fresh_input)
  const read = sum((s) => s.cache_read)
  const write = sum((s) => s.cache_write ?? 0)
  const output = sum((s) => s.output)
  const cache = read === null || write === null ? null : read + write
  const input = fresh === null || cache === null ? null : fresh + cache
  return {
    threads: sessions.length,
    unknown,
    input,
    cache,
    output,
    consumption: input === null || output === null ? null : input + output,
    hitRate: input && read !== null ? read / input : null,
  }
}

export type TimePreset = "all" | "today" | "7d" | "30d"

export const TIME_PRESETS: { value: TimePreset; label: string }[] = [
  { value: "all", label: i18nKey("全部时间") },
  { value: "today", label: i18nKey("今天") },
  { value: "7d", label: i18nKey("近 7 天") },
  { value: "30d", label: i18nKey("近 30 天") },
]

export function sinceFor(preset: TimePreset, now: Date = new Date()): number | null {
  if (preset === "all") return null
  const midnight = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime()
  return preset === "today" ? midnight : midnight - (preset === "7d" ? 6 : 29) * 86_400_000
}

/** 只有这三个来源有可靠的命令行续聊入口 */
export function canContinue(platform: string): boolean {
  return platform === "claude" || platform === "codex" || platform === "antigravity"
}

/**
 * 压缩会话与本地交接导出的读取链路只支持这两家（后端 `session_threads::parse_detail`）。
 * 以前按钮对所有平台可点，ZCode 等会话点进去提示「源文件不可读」，原因写错了（P4 审计 §3.2）。
 */
export function canCompress(platform: string): boolean {
  return platform === "claude" || platform === "codex"
}

/** 键盘导航用的可见行：项目行与展开项目下的会话行 */
export type TreeRow = { kind: "project"; key: string } | { kind: "session"; key: string; project: string }

export function sessionKey(s: Pick<SessionItemDto, "platform" | "session_id">): string {
  return `${s.platform}:${s.session_id}`
}

export function visibleRows(groups: readonly ProjectGroup[], expanded: ReadonlySet<string>): TreeRow[] {
  const rows: TreeRow[] = []
  for (const g of groups) {
    rows.push({ kind: "project", key: g.key })
    if (expanded.has(g.key)) for (const s of g.sessions) rows.push({ kind: "session", key: sessionKey(s), project: g.key })
  }
  return rows
}
