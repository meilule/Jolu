import { useEffect, useMemo, useRef, type KeyboardEvent } from "react"
import { useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import { listTime, sessionKey, sessionTitle, statusLabel, visibleRows, type ProjectGroup, type TreeRow } from "@/lib/sessionThreads"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { providerName } from "@/lib/providerCatalog"
import { Card } from "@/components/usage/usageControls"
import { VirtualList, type VirtualListHandle } from "@/components/ui/VirtualList"
import type { PlatformId } from "@/types"
import { Icon } from "@/icons"
import { Button } from "@/ui"

/**
 * 项目 → 会话两级列表（R1-05）。左右键展开收起，上下键移动，Enter 查看。
 * 列表独立滚动并虚拟化渲染；切换会话不改变筛选与展开状态。
 */
export function SessionTree({ groups, expanded, selected, searching, total, onToggle, onSelect, onClear }: {
  groups: ProjectGroup[]
  expanded: ReadonlySet<string>
  selected: string | null
  searching: boolean
  total: number
  onToggle: (project: string, open?: boolean) => void
  onSelect: (key: string) => void
  onClear: () => void
}) {
  const { t } = useI18n()
  const virtualRef = useRef<VirtualListHandle>(null)
  const lastScrolledSelected = useRef<string | null>(null)

  const rows = useMemo(() => visibleRows(groups, expanded), [groups, expanded])
  const shown = useMemo(() => rows.reduce((n, r) => (r.kind === "session" ? n + 1 : n), 0), [rows])
  const groupMap = useMemo(() => new Map(groups.map((g) => [g.key, g])), [groups])
  const sessionMap = useMemo(() => {
    const map = new Map<string, ProjectGroup["sessions"][number]>()
    for (const g of groups) for (const s of g.sessions) map.set(sessionKey(s), s)
    return map
  }, [groups])

  useEffect(() => {
    if (!selected || selected === lastScrolledSelected.current) return
    const index = rows.findIndex((r) => r.kind === "session" && r.key === selected)
    if (index < 0) return
    lastScrolledSelected.current = selected
    virtualRef.current?.scrollToIndex(index, { align: "nearest" })
  }, [selected, rows])

  const focusRow = (index: number) => {
    const clamped = Math.min(rows.length - 1, Math.max(0, index))
    virtualRef.current?.scrollToIndex(clamped, { align: "nearest" })
    const find = () => virtualRef.current?.scrollElement?.querySelector<HTMLElement>(`[data-tree-index="${clamped}"]`)
    const immediate = find()
    if (immediate) immediate.focus()
    else requestAnimationFrame(() => find()?.focus())
  }

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const rawIndex = (document.activeElement as HTMLElement | null)?.getAttribute("data-tree-index")
    const index = rawIndex !== null && rawIndex !== undefined ? Number(rawIndex) : -1
    if (index < 0 || index >= rows.length) return
    const row = rows[index]
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault()
      focusRow(index + (event.key === "ArrowDown" ? 1 : -1))
    } else if (event.key === "ArrowRight" && row.kind === "project") {
      event.preventDefault()
      onToggle(row.key, true)
    } else if (event.key === "ArrowLeft") {
      event.preventDefault()
      if (row.kind === "project") onToggle(row.key, false)
      else {
        const parentIdx = rows.findIndex((r) => r.kind === "project" && r.key === row.project)
        if (parentIdx >= 0) focusRow(parentIdx)
      }
    } else if (event.key === "Enter") {
      event.preventDefault()
      if (row.kind === "session") onSelect(row.key)
      else onToggle(row.key)
    }
  }

  const getItemKey = (row: TreeRow) => (row.kind === "project" ? `p:${row.key}` : `s:${row.key}`)
  const estimateSize = (row: TreeRow) => (row.kind === "project" ? 36 : 42)

  return (
    <Card className="flex h-full w-[320px] shrink-0 flex-col gap-1.5 p-3">
      <div className="flex items-center justify-between px-1 pb-1">
        <h3 className="text-sm font-semibold text-jn-text">{searching ? t("匹配的项目与会话") : t("项目与会话")}</h3>
        <span className="tnum text-[11px] text-jn-text-3">{t("{projects} 项目 · {total} 条", { projects: groups.length, total })}</span>
      </div>
      <VirtualList
        ref={virtualRef}
        items={rows}
        getItemKey={getItemKey}
        estimateSize={estimateSize}
        overscan={8}
        role="tree"
        ariaLabel={t("项目与会话")}
        onKeyDown={onKeyDown}
        className="-mx-1 min-h-0 flex-1 px-1"
        renderItem={(row, index) => {
          if (row.kind === "project") {
            const g = groupMap.get(row.key)
            if (!g) return null
            const open = expanded.has(g.key)
            return (
              <div className="pb-1">
                <button
                  type="button"
                  data-tree-row
                  data-tree-index={index}
                  role="treeitem"
                  aria-level={1}
                  aria-expanded={open}
                  onClick={() => onToggle(g.key)}
                  className="jn-interactive flex h-8 w-full shrink-0 items-center gap-1.5 rounded-[10px] px-2 text-left outline-none hover:bg-jn-well"
                >
                  <Icon name={open ? "expand" : "next"} size="xs" className="shrink-0 text-jn-text-3" />
                  <Icon name={open ? "openFolder" : "folder"} size="sm" className="shrink-0 text-jn-text-3" />
                  <span className="min-w-0 flex-1 truncate text-xs font-semibold text-jn-text" title={g.path ?? undefined}>{g.name}</span>
                  <span className="tnum rounded-full bg-jn-well px-1.5 py-0.5 text-[10.5px] font-medium text-jn-text-3">{g.sessions.length}</span>
                </button>
              </div>
            )
          }
          const s = sessionMap.get(row.key)
          if (!s) return null
          const active = row.key === selected
          return (
            <div className="ml-2.5 border-l border-jn-line pb-0.5 pl-2">
              <button
                type="button"
                data-tree-row
                data-tree-index={index}
                role="treeitem"
                aria-level={2}
                aria-selected={active}
                onClick={() => onSelect(row.key)}
                className={cn(
                  "jn-interactive flex h-10 w-full shrink-0 flex-col justify-center gap-0.5 rounded-[10px] px-2 text-left outline-none [.density-compact_&]:h-9",
                  active ? "bg-jn-primary-wash" : "hover:bg-jn-well",
                )}
              >
                <span className="flex w-full items-center gap-1.5">
                  <PlatformLogo platform={s.platform as PlatformId} size={13} />
                  <span className={cn("min-w-0 flex-1 truncate text-xs", active ? "font-semibold text-jn-primary-ink" : "text-jn-text")}>{sessionTitle(s)}</span>
                  <span className="tnum shrink-0 text-[10px] text-jn-text-3">{listTime(s.last_ts)}</span>
                </span>
                <span className="flex gap-2 pl-[19px] text-[10.5px]">
                  <span className="text-jn-text-3">{providerName(s.platform)}</span>
                  <span className={s.status === "running" ? "text-jn-primary-ink" : s.status === "failed" ? "text-jn-danger" : "text-jn-text-3"}>{statusLabel(s.status)}</span>
                </span>
              </button>
            </div>
          )
        }}
      />
      {searching ? (
        <div className="flex flex-col items-start gap-2 pt-1">
          <span className="text-[11px] text-jn-text-3">{t("仅显示匹配会话，自动展开对应项目。")}</span>
          <Button kind="ghost" size="sm" icon="retry" onClick={onClear}>{t("清除搜索与筛选")}</Button>
        </div>
      ) : (
        <span className="px-1 pt-1 text-[10.5px] text-jn-text-3">{t("已展开 {shown} 条会话 · 点击项目展开更多", { shown })}</span>
      )}
    </Card>
  )
}
