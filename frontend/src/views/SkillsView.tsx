import { queryCache } from "@/lib/queryCache"
import { useContentMotion } from "@/lib/motion"
import { LoadingSurface } from "@/components/ui/LoadingSurface"
import { useCallback, useEffect, useMemo, useState } from "react"
import { useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import { isTauri } from "@/lib/api"
import { skillsApi, type SkillItemDto, type SkillsOverviewDto } from "@/lib/skillsApi"
import {
  EMPTY_FILTERS, STATUS_OPTIONS, filterSkills, hasFilters, scanLocation, scannedLabel, scannedProjects, scopeOptions, skillStats, targetProjects,
  toggleBlocked, type ScopeFilter, type SkillFilters, type StatusFilter,
} from "@/lib/skillsManager"
import { demoSkillsOverview } from "@/mock/skills"
import { useToast } from "@/components/ui/Toast"
import { MenuFilter } from "@/components/usage/usageControls"
import { Icon, type IconName } from "@/icons"
import { BatchAction, BatchBar, Button, Input, PageActions } from "@/ui"
import { SkillDetail } from "@/components/skills/SkillDetail"
import { SkillEditor, type EditorTarget } from "@/components/skills/SkillEditor"
import { SkillsTable, skillKey } from "@/components/skills/SkillsTable"
import { CopyDialog, DirectoryDialog, ImportDialog, RemoveDialog } from "@/components/skills/skillDialogs"
import { ProviderMenu } from "@/components/skills/skillParts"

type Mode = { kind: "list" } | { kind: "detail"; item: SkillItemDto } | { kind: "editor"; target: EditorTarget; back: SkillItemDto | null }

function errorText(reason: unknown): string {
  return reason instanceof Error ? reason.message : String(reason)
}

/**
 * Skills 管理（R1-11 / R1-30 / R1-31）：按供应商浏览本机 Skills，查看详情与文件、新建 / 编辑、导入、复制、启停与移除。
 */
export function SkillsView({ active, visible: pageVisible = active }: { active: boolean; visible?: boolean }) {
  const { t } = useI18n()
  const toast = useToast()
  const [platform, setPlatform] = useState("claude")
  const [data, setData] = useState<SkillsOverviewDto | null>(() => queryCache.get("skills:claude"))
  const [scanning, setScanning] = useState(false)
  const [loading, setLoading] = useState(() => !queryCache.get("skills:claude"))
  const [error, setError] = useState<string | null>(null)
  const [tick, setTick] = useState(0)
  const [force, setForce] = useState(false)
  const [filters, setFilters] = useState<SkillFilters>(EMPTY_FILTERS)
  const [searchDraft, setSearchDraft] = useState("")
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [busy, setBusy] = useState<Set<string>>(new Set())
  const [mode, setMode] = useState<Mode>({ kind: "list" })
  const [dialog, setDialog] = useState<null | { kind: "import" } | { kind: "dirs" } | { kind: "copy"; items: SkillItemDto[] } | { kind: "remove"; item: SkillItemDto }>(null)
  const [batch, setBatch] = useState<string | null>(null)
  const [now, setNow] = useState(() => Date.now())

  const refresh = useCallback(() => setTick((t) => t + 1), [])
  const rescan = () => {
    setScanning(true)
    setForce(true)
    refresh()
  }

  useEffect(() => {
    if (!active) return
    let stale = false
    const cached = queryCache.get<SkillsOverviewDto>(`skills:${platform}`)
    if (!cached) setLoading(true)
    const load = isTauri ? skillsApi.overview(platform, force) : Promise.resolve(demoSkillsOverview(platform))
    setForce(false)
    load.then((value) => {
      if (stale) return
      queryCache.set(`skills:${platform}`, value)
      setData(value)
      setError(null)
      if (isTauri && value.platforms.length > 0) {
        for (const p of value.platforms) {
          if (p.id !== platform && !queryCache.get(`skills:${p.id}`)) {
            void skillsApi.overview(p.id, false).then((other) => queryCache.set(`skills:${p.id}`, other)).catch(() => {})
          }
        }
      }
    }, (reason: unknown) => !stale && setError(errorText(reason))).finally(() => { if (!stale) { setLoading(false); setScanning(false) } })
    return () => { stale = true }
  }, [platform, tick, active])

  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 30_000)
    return () => window.clearInterval(timer)
  }, [])

  const items = useMemo(() => data?.items ?? [], [data])
  const visible = useMemo(() => filterSkills(items, filters), [items, filters])
  const stats = skillStats(items)
  const filtered = hasFilters(filters)
  const selectedItems = items.filter((i) => selected.has(skillKey(i)))
  const scanned = useMemo(() => scannedProjects(data?.projects ?? [], platform), [data, platform])
  const targets = useMemo(() => targetProjects(data?.projects ?? []), [data])

  const contentMotion = useContentMotion(`${mode.kind}-${platform}-${!!data}`)

  const changePlatform = (next: string) => {
    const cached = queryCache.get<SkillsOverviewDto>(`skills:${next}`)
    setData(cached)
    setLoading(!cached)
    setError(null)
    setPlatform(next)
    setSelected(new Set())
    setFilters((f) => ({ ...f, scope: "all" }))
  }

  const clearFilters = () => {
    setFilters(EMPTY_FILTERS)
    setSearchDraft("")
  }

  const toggle = async (item: SkillItemDto, enabled: boolean) => {
    const key = skillKey(item)
    if (!isTauri) {
      setData((d) => d && { ...d, items: d.items.map((i) => (skillKey(i) === key ? { ...i, enabled, status: enabled ? "enabled" : "disabled" } : i)) })
      return
    }
    setBusy((b) => new Set(b).add(key))
    try {
      await skillsApi.setEnabled(item, enabled)
      const note = item.platform === "claude"
        ? enabled ? t("已从 Jolu 停用区移回原目录") : t("已先备份，再移到 Jolu 停用区；同名副本不受影响")
        : t("按这份 SKILL.md 的路径写入 config.toml，修改前已备份")
      toast.success(enabled ? t("已启用 {name}", { name: item.name }) : t("已停用 {name}", { name: item.name }), note)
    } catch (reason) {
      toast.danger(enabled ? t("启用失败") : t("停用失败"), errorText(reason))
    } finally {
      setBusy((b) => {
        const next = new Set(b)
        next.delete(key)
        return next
      })
      refresh()
    }
  }

  const batchToggle = async (enabled: boolean) => {
    const targets = selectedItems.filter((i) => !toggleBlocked(i))
    const skipped = selectedItems.length - targets.length
    const failed: string[] = []
    for (const item of targets) {
      if (!isTauri) continue
      try {
        await skillsApi.setEnabled(item, enabled)
      } catch (reason) {
        failed.push(t("{name}：{reason}", { name: item.name, reason: errorText(reason) }))
      }
    }
    if (!isTauri) {
      setData((d) => d && { ...d, items: d.items.map((i) => (targets.some((t) => skillKey(t) === skillKey(i)) ? { ...i, enabled, status: enabled ? "enabled" : "disabled" } : i)) })
    }
    const done = targets.length - failed.length
    const msg = [
      enabled ? t("结果：{count} 项已启用", { count: done }) : t("结果：{count} 项已停用", { count: done }),
      ...(skipped ? [t("{count} 项不可切换未修改", { count: skipped })] : []),
      ...(failed.length ? [t("{count} 项失败", { count: failed.length })] : []),
    ].join(t("，"))
    setBatch(t("{msg}。", { msg }))
    if (failed.length) toast.warn(t("部分项目未能修改"), failed.join(t("；")))
    refresh()
  }

  const openDir = async (item: SkillItemDto) => {
    if (!isTauri) return toast.info(t("浏览器预览无法打开目录"))
    try {
      await skillsApi.openDir(item.path)
    } catch (reason) {
      toast.danger(t("打开目录失败"), errorText(reason))
    }
  }

  const edit = async (item: SkillItemDto) => {
    if (!isTauri) {
      const { demoSkillDetail } = await import("@/mock/skills")
      return setMode({ kind: "editor", target: { mode: "edit", item, detail: demoSkillDetail(item) }, back: null })
    }
    try {
      const detail = await skillsApi.detail(item)
      // 超过预览上限时编辑器只拿到前 512 KB，保存会截断原文件（深测 D5）
      if (detail.truncated) return toast.warn(t("无法编辑 {name}", { name: item.name }), t("SKILL.md 超过 512 KB，Jolu 只能读取前 512 KB，为避免截断保存不能在这里编辑；请用外部编辑器修改"))
      setMode({ kind: "editor", target: { mode: "edit", item: detail.item, detail }, back: null })
    } catch (reason) {
      toast.danger(t("读取失败"), errorText(reason))
    }
  }

  const dialogs = (
    <>
      {dialog?.kind === "import" && <ImportDialog platform={platform} platforms={data?.platforms ?? []} projects={targets} onClose={() => setDialog(null)} onDone={() => { setDialog(null); refresh() }} />}
      {dialog?.kind === "dirs" && data && (
        <DirectoryDialog platform={platform} roots={data.roots} projects={data.projects} onClose={() => setDialog(null)} onSaved={() => { setDialog(null); refresh() }} />
      )}
      {dialog?.kind === "copy" && <CopyDialog items={dialog.items} projects={targets} onClose={() => setDialog(null)} onDone={() => { setDialog(null); refresh() }} />}
      {dialog?.kind === "remove" && (
        <RemoveDialog item={dialog.item} onClose={() => setDialog(null)} onDone={() => { setDialog(null); setMode({ kind: "list" }); refresh() }} />
      )}
    </>
  )

  if (mode.kind === "detail") {
    return (
      <div ref={contentMotion} className="min-w-0">
        <SkillDetail
          item={mode.item}
          onBack={() => setMode({ kind: "list" })}
          onEdit={(item, detail) => setMode({ kind: "editor", target: { mode: "edit", item, detail }, back: item })}
          onCopy={(item) => setDialog({ kind: "copy", items: [item] })}
          onOpenDir={(item) => void openDir(item)}
        />
        {dialogs}
      </div>
    )
  }

  if (mode.kind === "editor") {
    return (
      <div ref={contentMotion} className="min-w-0">
        <SkillEditor
          key={mode.target.mode === "edit" ? mode.target.item.path : "new"}
          target={mode.target}
          items={items}
          platforms={data?.platforms ?? []}
          projects={targets}
          onCancel={() => setMode(mode.back ? { kind: "detail", item: mode.back } : { kind: "list" })}
          onSaved={(path, savedPlatform) => {
            refresh()
            const back = mode.back
            if (back && back.path === path) setMode({ kind: "detail", item: { ...back } })
            else {
              if (platform !== "all" && savedPlatform !== platform) setPlatform(savedPlatform)
              setMode({ kind: "list" })
            }
          }}
        />
      </div>
    )
  }

  const nothingDetected = !!data && !data.roots.some((r) => r.exists) && items.length === 0

  return (
    <div ref={contentMotion} className="flex w-full flex-col gap-3.5">
      <PageActions active={pageVisible}>
        <Button kind="ghost" size="sm" icon="refresh" loading={scanning} disabled={scanning} onClick={rescan}>
          {t("扫描目录")}
        </Button>
        <Button kind="ghost" size="sm" icon="download" onClick={() => setDialog({ kind: "import" })}>
          {t("导入 Skill")}
        </Button>
        <Button kind="primary" size="sm" icon="add" onClick={() => setMode({ kind: "editor", target: { mode: "new", platform }, back: null })}>
          {t("新建 Skill")}
        </Button>
      </PageActions>

      <div className="flex flex-wrap items-center gap-2">
        <ProviderMenu value={platform} platforms={data?.platforms ?? []} onChange={changePlatform} />
        <MenuFilter trailingChevron label={t("作用范围筛选")} value={filters.scope} options={scopeOptions(items, scanned)} onChange={(v) => setFilters((f) => ({ ...f, scope: v as ScopeFilter }))} />
        <MenuFilter trailingChevron label={t("状态筛选")} value={filters.status} options={STATUS_OPTIONS.map((o) => ({ ...o, label: t(o.label) }))} onChange={(v) => setFilters((f) => ({ ...f, status: v as StatusFilter }))} />
        <div className="relative min-w-[200px] flex-1">
          <Input
            size="md"
            icon="search"
            value={searchDraft}
            onChange={(e) => {
              setSearchDraft(e.target.value)
              setFilters((f) => ({ ...f, search: e.target.value }))
            }}
            placeholder={t("搜索名称、描述或路径")}
            aria-label={t("搜索 Skills")}
            className="bg-jn-surface shadow-jn-surface"
          />
          {searchDraft && (
            <button
              type="button"
              aria-label={t("清除搜索")}
              onClick={() => { setSearchDraft(""); setFilters((f) => ({ ...f, search: "" })) }}
              className="absolute top-1/2 right-2.5 grid size-5 -translate-y-1/2 place-items-center rounded-full text-jn-text-3 hover:bg-jn-well hover:text-jn-text"
            >
              <Icon name="close" size="xs" />
            </button>
          )}
        </div>
        <Button kind="ghost" size="sm" icon="folderConfig" disabled={!data} onClick={() => setDialog({ kind: "dirs" })}>
          {t("目录设置")}
        </Button>
      </div>

      <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-3">
        <Stat icon="blocks" value={data ? stats.installed : null} label={t("已安装")} note={platform === "all" ? t("全部供应商 · 已检测目录") : t("当前供应商 · 已检测目录")} />
        <Stat icon="success" value={data ? stats.enabled : null} label={t("已启用")} note={t("新会话可用 · 依工具加载规则")} />
        <Stat icon="warning" value={data ? stats.conflicts + stats.invalid : null} label={t("待处理")} note={data ? t("{conflicts} 项同名冲突 · {invalid} 项配置异常", { conflicts: stats.conflicts, invalid: stats.invalid }) : t("扫描完成后显示")} warn={Boolean(data && stats.conflicts + stats.invalid > 0)} />
      </div>

      <div className="flex min-h-10 items-center gap-2 rounded-[14px] border border-jn-line bg-jn-surface px-3.5 shadow-jn-surface">
        <Icon name="openFolder" size="sm" className="shrink-0 text-jn-text-3" />
        <span className="min-w-0 truncate text-xs text-jn-text">{data ? scanLocation(scanned) : t("正在读取目录…")}</span>
        {!!data?.errors.length && <span className="shrink-0 text-xs text-jn-danger" title={data.errors.map((e) => t("{path}：{reason}", { path: e.path, reason: e.reason })).join("\n")}>{t("· {count} 个目录扫描失败", { count: data.errors.length })}</span>}
        <span className="flex-1" />
        <span className="shrink-0 text-[11px] text-jn-text-3">{data ? scannedLabel(data.scanned_at, now) : ""}{!isTauri && ` · ${t("示例数据")}`}</span>
      </div>

      {error && (
        <div role="alert" className="flex items-center justify-between gap-3 rounded-[14px] bg-jn-danger-soft px-4 py-2.5 text-xs text-jn-danger">
          <span className="min-w-0 truncate">{data ? t("扫描失败，暂时显示上次结果：{error}", { error }) : t("扫描失败：{error}", { error })}</span>
          <Button size="sm" kind="danger" onClick={refresh}>{t("重试")}</Button>
        </div>
      )}

      {selectedItems.length > 0 && (
        <BatchBar
          summary={t("已选 {count} 项", { count: selectedItems.length })}
          note={batch ?? undefined}
          onClose={() => { setSelected(new Set()); setBatch(null) }}
          actions={
            <>
              <BatchAction icon="check" onClick={() => void batchToggle(true)}>{t("启用")}</BatchAction>
              <BatchAction icon="pause" onClick={() => void batchToggle(false)}>{t("停用")}</BatchAction>
              <BatchAction icon="copy" onClick={() => setDialog({ kind: "copy", items: selectedItems })}>{t("复制")}</BatchAction>
            </>
          }
        />
      )}

      {!data && loading ? (
        <LoadingSurface layout="table" label={t("正在扫描 Skills 目录")} />
      ) : nothingDetected ? (
        <section className="flex flex-col items-start gap-3 rounded-jn-card border border-jn-line bg-jn-surface p-5 shadow-jn-surface">
          <span className="text-[13px] font-semibold text-jn-text">{t("没有检测到 Skills 目录")}</span>
          <span className="text-xs text-jn-text-3">{t("可以添加项目目录，或新建 / 导入一个 Skill；未检测到目录不代表工具不支持 Skills。")}</span>
          <div className="flex gap-2">
            <Button kind="soft" size="sm" icon="openFolder" onClick={() => setDialog({ kind: "dirs" })}>{t("选择目录")}</Button>
            <Button kind="ghost" size="sm" icon="refresh" onClick={refresh}>{t("重新扫描")}</Button>
          </div>
        </section>
      ) : visible.length === 0 && data ? (
        <section className="flex flex-col items-start gap-3 rounded-jn-card border border-jn-line bg-jn-surface p-5 shadow-jn-surface">
          <span className="text-[13px] font-semibold text-jn-text">{filtered ? t("没有匹配的 Skill") : t("这个供应商还没有 Skill")}</span>
          <span className="text-xs text-jn-text-3">{filtered ? t("调整范围、状态或搜索条件后再试。") : t("新建或导入一个 Skill 开始使用。")}</span>
          {filtered && <Button kind="ghost" size="sm" icon="retry" onClick={clearFilters}>{t("清空筛选")}</Button>}
        </section>
      ) : (
        <SkillsTable
          items={visible}
          total={items.length}
          selected={selected}
          busy={busy}
          showPlatform={platform === "all"}
          onSelect={(item) => setSelected((s) => {
            const next = new Set(s)
            const key = skillKey(item)
            if (next.has(key)) next.delete(key)
            else next.add(key)
            return next
          })}
          onSelectAll={(all) => setSelected(all ? new Set(visible.map(skillKey)) : new Set())}
          onToggle={(item, enabled) => void toggle(item, enabled)}
          onOpen={(item) => setMode({ kind: "detail", item })}
          onEdit={(item) => void edit(item)}
          onCopy={(item) => setDialog({ kind: "copy", items: [item] })}
          onRemove={(item) => setDialog({ kind: "remove", item })}
          onOpenDir={(item) => void openDir(item)}
        />
      )}

      <p className="text-xs text-jn-text-3">{t("启用仅控制工具是否加载 Skill，不会立即执行；操作能力以所选工具适配结果为准。")}</p>
      {dialogs}
    </div>
  )
}

/** value 为 null 表示尚未扫描完成，显示「—」而不是 0（R1-11） */
function Stat({ icon, value, label, note, warn }: { icon: IconName; value: number | null; label: string; note: string; warn?: boolean }) {
  return (
    <section className="flex min-h-[88px] items-center gap-3.5 rounded-jn-card border border-jn-line bg-jn-surface px-[18px] py-3.5 shadow-jn-surface">
      <span aria-hidden className={cn("grid size-10 shrink-0 place-items-center rounded-[12px]", warn ? "bg-jn-warning-soft text-jn-warning" : "bg-jn-primary-wash text-jn-primary-ink")}>
        <Icon name={icon} size="lg" />
      </span>
      <span className="flex min-w-0 flex-col gap-1">
        <span className="flex items-baseline gap-2.5">
          <span className={cn("tnum font-mono text-2xl font-bold leading-none", warn ? "text-jn-warning" : "text-jn-text")}>{value ?? "—"}</span>
          <span className="text-xs font-medium text-jn-text-2">{label}</span>
        </span>
        <span className="truncate text-[11px] text-jn-text-3">{note}</span>
      </span>
    </section>
  )
}
