import { i18nKey, t } from "../../i18n/core.ts"

/**
 * 从本机导入（P4.3 + Magpie 一/二期）的纯逻辑：按来源分类、类型子分组、去重、按来源勾选与汇总文案。
 *
 * 后端 `providers_import_scan` 的 drafts 里，单来源失败以 `{source, error}` 条目出现，
 * 不拖垮其它来源；键与令牌均不出后端，草稿只带掩码，落库由 `providers_import_apply` 重读原文或取后端暂存接管。
 */

export interface ImportDraft {
  /** 稳定引用：`<source>:<条目键>`，apply 原样回传给后端 */
  reference: string
  source: string
  /** 来源里的位置（如 settings.json 的 env、config.toml、Magpie 目录） */
  from: string
  name: string
  baseUrl: string
  protocol: "openai" | "anthropic"
  keyMasked: string
  /** 后端比对已存连接（secret + baseUrl 或账号身份）是否已存在 */
  alreadyExists?: boolean
  kind?: "api" | "auth"
  platform?: string
  edition?: string | null
  account?: string | null
  handoverWarning?: string | null
}

export interface ImportApplyFailure {
  reference: string
  name: string
  reason: string
}

export interface ImportApplyResult {
  created: string[]
  failed: ImportApplyFailure[]
}

/** 单来源读取失败的错误条目（不可勾选） */
export interface ImportSourceError {
  source: string
  error: string
}

/** 暂不支持直接迁移的条目说明（如社区插件账号、无 Key 云端鉴权等） */
export interface ImportSkipped {
  source: string
  name: string
  reason: string
}

export type ImportScanItem = ImportDraft | ImportSourceError

/** 错误条目没有 reference；草稿一定有 */
export function isImportSourceError(item: ImportScanItem): item is ImportSourceError {
  return !("reference" in item)
}

export const SOURCE_LABELS: Record<string, string> = {
  magpie: "Magpie",
  "cc-switch": "CC Switch",
  "claude-code": "Claude Code",
  codex: "Codex",
}

const SOURCE_ORDER: readonly string[] = ["magpie", "cc-switch", "claude-code", "codex"]

export const SOURCE_DEFAULT_HINTS: Record<string, string> = {
  magpie: "~/.config/magpie",
  "cc-switch": "~/.cc-switch",
  "claude-code": "~/.claude/settings.json",
  codex: "~/.codex/config.toml",
}

export function sourceLabel(source: string): string {
  return SOURCE_LABELS[source] ?? source
}

export const PROTOCOL_LABELS: Record<string, string> = {
  openai: "OpenAI",
  anthropic: "Anthropic",
}

export function protocolLabel(protocol: string): string {
  return PROTOCOL_LABELS[protocol] ?? protocol
}

export interface ImportGroup {
  source: string
  label: string
  drafts: ImportDraft[]
  errors: string[]
}

function sourceRank(source: string): number {
  const index = SOURCE_ORDER.indexOf(source)
  return index >= 0 ? index : SOURCE_ORDER.length
}

/** 按来源分组，优先按固定来源顺序（Magpie → CC Switch → Claude Code → Codex），未知来源保持扫描顺序 */
export function groupImportDrafts(items: readonly ImportScanItem[]): ImportGroup[] {
  const groups = new Map<string, ImportGroup>()
  for (const item of items) {
    const group = groups.get(item.source) ?? { source: item.source, label: sourceLabel(item.source), drafts: [], errors: [] }
    if (isImportSourceError(item)) group.errors.push(item.error)
    else group.drafts.push(item)
    groups.set(item.source, group)
  }
  return [...groups.values()].sort((a, b) => sourceRank(a.source) - sourceRank(b.source))
}

/** 将来源分为「有可导入项」与「未检出/读取失败」两组，避免无条目报错混在可导入列表中 */
export function splitSourceGroups(groups: readonly ImportGroup[]): {
  active: ImportGroup[]
  unavailable: ImportGroup[]
} {
  const active: ImportGroup[] = []
  const unavailable: ImportGroup[] = []
  for (const group of groups) {
    if (group.drafts.length > 0) active.push(group)
    else if (group.errors.length > 0) unavailable.push(group)
  }
  return { active, unavailable }
}

export interface ImportSourceTab {
  key: string
  label: string
  count: number
}

/** 顶部分类页签：全部 + 所有有可导入草稿或跳过项的来源 */
export function buildSourceTabs(
  groups: readonly ImportGroup[],
  skipped: readonly ImportSkipped[],
): ImportSourceTab[] {
  const draftCountBySource = new Map<string, number>()
  const knownSources = new Set<string>()
  let totalDrafts = 0
  for (const group of groups) {
    if (group.drafts.length > 0) {
      knownSources.add(group.source)
      draftCountBySource.set(group.source, group.drafts.length)
      totalDrafts += group.drafts.length
    }
  }
  for (const item of skipped) {
    knownSources.add(item.source)
  }
  const ordered = [...knownSources].sort((a, b) => sourceRank(a) - sourceRank(b))
  return [
    { key: "all", label: t("全部"), count: totalDrafts },
    ...ordered.map((source) => ({
      key: source,
      label: sourceLabel(source),
      count: draftCountBySource.get(source) ?? 0,
    })),
  ]
}

/** 分组头部的来源路径副说明：手选 Magpie 目录/备份时显示真实位置，其余显示默认配置位置 */
export function groupLocationHint(group: ImportGroup): string {
  if (group.source === "magpie") {
    const customFrom = group.drafts.find((d) => d.from && d.from !== "Magpie")?.from
    if (customFrom) return customFrom
  }
  return SOURCE_DEFAULT_HINTS[group.source] ?? group.label
}

/** 只读关联本机客户端登录（如 ZCode 本机账号）：不修改或轮换原客户端令牌，无双开互踢风险 */
export function isLocalClientLink(draft: ImportDraft): boolean {
  return draft.kind === "auth" && !draft.handoverWarning
}

/** 订阅或插件会话需要接管式迁入（导入时刷新或验证会话，默认不自动勾选） */
export function isSubscriptionHandover(draft: ImportDraft): boolean {
  return Boolean(draft.handoverWarning)
}

export interface DraftSections {
  api: ImportDraft[]
  subscription: ImportDraft[]
}

/** 来源内部再按「API 密钥 / 中转站」与「订阅与插件账号」细分 */
export function partitionGroupDrafts(drafts: readonly ImportDraft[]): DraftSections {
  const api: ImportDraft[] = []
  const subscription: ImportDraft[] = []
  for (const draft of drafts) {
    if (draft.kind === "auth" || isSubscriptionHandover(draft)) subscription.push(draft)
    else api.push(draft)
  }
  return { api, subscription }
}

/** 提取行内来源子标签（如 CC Switch 的 claude / codex 应用维度），避免重复展示来源名 */
export function draftOriginSubTag(draft: ImportDraft): string | null {
  const prefix = `${sourceLabel(draft.source)} · `
  if (draft.from.startsWith(prefix)) {
    const rest = draft.from.slice(prefix.length).trim()
    return rest || null
  }
  return null
}

/** 行内第二行副文案：API 连接显示地址；订阅与本机关联显示清晰说明，避免与主标题重复账号 */
export function draftSubtitle(draft: ImportDraft): string {
  if (draft.baseUrl) return draft.baseUrl
  const account = draft.account?.trim() || ""
  const accountRepeated = Boolean(account) && draft.name.includes(account)
  if (isLocalClientLink(draft)) {
    return account && !accountRepeated
      ? t("{account} · 只读关联本机客户端登录", { account })
      : t("只读关联本机客户端登录（不修改原客户端）")
  }
  if (isSubscriptionHandover(draft)) {
    const modeNote = draft.platform === "qoder"
      ? t("设备令牌接管（导入时在线核验并按需刷新）")
      : draft.platform === "codex"
        ? t("OAuth 订阅接管（导入时刷新并轮换令牌）")
        : t("订阅会话接管（导入时在线验证身份）")
    return account && !accountRepeated ? `${account} · ${modeNote}` : modeNote
  }
  return account && !accountRepeated ? account : draft.from
}

/** 默认自动勾选的单批次过滤规则：跳过已存在条目与订阅接管账号；本机只读关联可默认勾选 */
export function defaultSelectedDraftReferences(drafts: readonly ImportDraft[]): string[] {
  return drafts
    .filter((draft) => !draft.alreadyExists && !isSubscriptionHandover(draft))
    .map((draft) => draft.reference)
}

/** 可勾选的引用：全部草稿；错误条目不参与 */
export function selectableReferences(groups: readonly ImportGroup[]): string[] {
  return groups.flatMap((group) => group.drafts.map((draft) => draft.reference))
}

/** 默认自动勾选的引用：跳过已在 Jolu 存在的条目与订阅接管账号 */
export function initialSelectedReferences(groups: readonly ImportGroup[]): string[] {
  return groups.flatMap((group) => defaultSelectedDraftReferences(group.drafts))
}

/** 当前勾选条目中包含多少个订阅/会话接管账号 */
export function selectedHandoverCount(groups: readonly ImportGroup[], selected: ReadonlySet<string>): number {
  let count = 0
  for (const group of groups) {
    for (const draft of group.drafts) {
      if (selected.has(draft.reference) && isSubscriptionHandover(draft)) count += 1
    }
  }
  return count
}

/** 按来源汇总当前已勾选数量（用于弹窗底栏清晰告知将从哪些来源导入） */
export function selectedSourceBreakdown(
  groups: readonly ImportGroup[],
  selected: ReadonlySet<string>,
): { source: string; label: string; count: number }[] {
  const result: { source: string; label: string; count: number }[] = []
  for (const group of groups) {
    let count = 0
    for (const draft of group.drafts) {
      if (selected.has(draft.reference)) count += 1
    }
    if (count > 0) result.push({ source: group.source, label: group.label, count })
  }
  return result
}

/** 弹窗底部左侧的已选汇总文案（带按来源拆分） */
export function formatSelectionFooter(
  groups: readonly ImportGroup[],
  selected: ReadonlySet<string>,
  total: number,
): string {
  if (selected.size === 0) return t("勾选要导入的条目")
  const parts = selectedSourceBreakdown(groups, selected).map((item) => `${item.label} ${item.count}`)
  const head = t("已选 {selected} / {total}", { selected: selected.size, total })
  return parts.length > 0 ? t("{head}（{parts}）", { head, parts: parts.join(" · ") }) : head
}

/** 切换某个草稿集合的全部勾选状态，不影响集合之外的已选项 */
export function setScopeSelection(
  selected: ReadonlySet<string>,
  drafts: readonly ImportDraft[],
  checked: boolean,
): Set<string> {
  const next = new Set(selected)
  for (const draft of drafts) {
    if (checked) next.add(draft.reference)
    else next.delete(draft.reference)
  }
  return next
}

/** 仅选中指定草稿范围内的「新增非接管」项，不影响范围之外的已选项 */
export function selectFreshInScope(
  selected: ReadonlySet<string>,
  drafts: readonly ImportDraft[],
): Set<string> {
  const next = new Set(selected)
  for (const draft of drafts) next.delete(draft.reference)
  for (const ref of defaultSelectedDraftReferences(drafts)) next.add(ref)
  return next
}

/** 将手动选择的 Magpie 目录或解密备份结果并入当前列表（替换旧的 Magpie 条目或报错，置顶展示） */
export function mergeCustomMagpieItems(
  current: readonly ImportScanItem[],
  incoming: readonly ImportDraft[],
): ImportScanItem[] {
  const rest = current.filter((item) => item.source !== "magpie")
  return [...incoming, ...rest]
}

export function toggleReference(selected: ReadonlySet<string>, reference: string): Set<string> {
  const next = new Set(selected)
  if (next.has(reference)) next.delete(reference)
  else next.add(reference)
  return next
}

/** 后端返回的创建结果带 id（「名称（id）」）；提示里只显示名称 */
export function connectionDisplayName(created: string): string {
  return created.replace(/（[^（）]*）$/, "")
}

export function importToastTitle(created: readonly string[]): string {
  return t("已导入 {count} 个连接", { count: created.length })
}

export function importToastDetail(created: readonly string[]): string | undefined {
  const names = created.map(connectionDisplayName)
  return names.length > 0 ? names.join(t("、")) : undefined
}

/** 空状态引导：各来源的配置文件位置；Jolu 只读原文，不改写这些文件 */
export const SOURCE_PATHS: readonly { source: string; label: string; path: string }[] = [
  { source: "magpie", label: "Magpie", path: i18nKey("~/.config/magpie（含 providers / logins / plugin-auth，便携版可手选目录或 .magpie-backup）") },
  { source: "cc-switch", label: "CC Switch", path: i18nKey("~/.cc-switch/cc-switch.db（旧版为 config.json）") },
  { source: "claude-code", label: "Claude Code", path: i18nKey("~/.claude/settings.json 的 env") },
  { source: "codex", label: "Codex", path: i18nKey("~/.codex/config.toml 与 auth.json") },
]
