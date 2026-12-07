import { useMemo, useState } from "react"
import * as Menu from "@radix-ui/react-dropdown-menu"
import { i18nKey, useI18n } from "@/i18n"
import { api, isTauri, resolveIslandLinkage, type AppSettings, type DockEdgeDto } from "@/lib/api"
import { buildIslandConnectionOptions } from "@/lib/islandConnections"
import { cn } from "@/lib/utils"
import { useConnections } from "@/hooks/useConnections"
import { useSettings } from "@/hooks/useSettings"
import { useToast } from "@/components/ui/Toast"
import { Icon, type IconName } from "@/icons"
import { useGlidePill } from "@/motion"
import { Button, Card, CardTitle, ConfirmDialog, IconButton, Select, Tag, type SelectOption } from "@/ui"

export const MAX_ISLANDS = 8

const POSITION_OPTIONS: readonly { value: string; label: string }[] = [
  { value: "free", label: i18nKey("自由移动") },
  { value: "top", label: i18nKey("顶部停靠") },
  { value: "bottom", label: i18nKey("底部停靠") },
  { value: "left", label: i18nKey("左侧停靠") },
  { value: "right", label: i18nKey("右侧停靠") },
]

const POSITION_LABELS: Record<string, string> = {
  free: i18nKey("自由移动"),
  top: i18nKey("顶部停靠"),
  bottom: i18nKey("底部停靠"),
  left: i18nKey("左侧停靠"),
  right: i18nKey("右侧停靠"),
}

/** 立即刷新 / 重置位置按钮 */
export function IslandActionButton({
  action,
  icon,
  label,
  done,
  kind = "ghost",
}: {
  action: "refresh" | "reset_layout"
  icon: IconName
  label: string
  done: string
  kind?: "ghost" | "soft"
}) {
  const { t } = useI18n()
  const toast = useToast()
  const [busy, setBusy] = useState(false)
  const run = () => {
    setBusy(true)
    return api
      .islandAction(action)
      .then(() => toast.success(done))
      .catch((reason) =>
        toast.show({ tone: "danger", title: t("{label}失败", { label }), detail: String(reason), action: { label: t("重试"), onClick: run } }),
      )
      .finally(() => setBusy(false))
  }
  return (
    <Button kind={kind} size="sm" icon={icon} loading={busy} disabled={busy || !isTauri} onClick={() => void run()}>
      {label}
    </Button>
  )
}

/** 一级页底部共享条：保留 `<h2>连接与分身</h2>` 标题、各窗口快览、刷新与开启分身 */
export function IslandClonesStrip({
  settings,
  ready,
  onManage,
}: {
  settings: AppSettings
  ready: boolean
  onManage: () => void
}) {
  const { t, locale } = useI18n()
  const toast = useToast()
  const [creating, setCreating] = useState(false)
  const linkage = resolveIslandLinkage(settings.island_linkage)
  const count = 1 + settings.island_clones.length

  const summaryChips = useMemo(() => {
    const primaryLabel = linkage.follow_active
      ? t("自动跟随 · {name}", { name: settings.island_connection_name ?? t("活跃账号") })
      : settings.island_connection_name ?? t("未选连接")
    return [
      {
        id: "primary",
        name: t("本体"),
        conn: primaryLabel,
        edge: t(POSITION_LABELS[settings.dock.edge ?? "free"] ?? i18nKey("自由移动")),
        primary: true,
      },
      ...settings.island_clones.slice(0, 2).map((clone, idx) => ({
        id: clone.id,
        name: t("分身 {index}", { index: idx + 1 }),
        conn: clone.connection_name ?? t("沿用连接"),
        edge: t(POSITION_LABELS[clone.dock.edge ?? "free"] ?? i18nKey("自由移动")),
        primary: false,
      })),
    ]
  }, [linkage.follow_active, settings.dock.edge, settings.island_clones, settings.island_connection_name, locale, t])

  const createClone = () => {
    setCreating(true)
    void api
      .islandAction("clone_create", null)
      .then(() => toast.success(t("已开启分身"), t("沿用本体的连接")))
      .catch((reason) => toast.danger(t("开启分身失败"), String(reason)))
      .finally(() => setCreating(false))
  }

  return (
    <section className="flex flex-wrap items-center gap-3.5 rounded-[22px] border border-jn-line bg-jn-surface px-5 py-3.5 shadow-jn-surface">
      <span className="grid size-[38px] shrink-0 place-items-center rounded-[12px] bg-jn-well text-jn-text-2">
        <Icon name="copy" size="md" />
      </span>
      <div className="flex min-w-0 flex-col gap-0.5">
        <div className="flex items-center gap-2">
          <h2 className="text-sm font-bold text-jn-text">{t("连接与分身")}</h2>
          <span className="tnum font-mono text-xs font-semibold text-jn-text-3">
            {count} / {MAX_ISLANDS}
          </span>
        </div>
        <span className="text-[11.5px] text-jn-text-3">{t("两种样式共用同一份窗口与数据刷新周期")}</span>
      </div>

      <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
        {summaryChips.map((chip) => (
          <button
            key={chip.id}
            type="button"
            onClick={onManage}
            className="jn-interactive inline-flex h-9 max-w-full cursor-pointer items-center gap-2 rounded-[14px] bg-jn-well px-3 text-xs hover:bg-jn-track/70"
          >
            <i className={cn("size-[7px] shrink-0 rounded-full", chip.primary ? "bg-jn-primary" : "bg-jn-info")} />
            <span className="shrink-0 font-semibold text-jn-text">{chip.name}</span>
            <span className="truncate text-jn-text-2">{chip.conn}</span>
            <span className="shrink-0 text-[11px] text-jn-text-3">· {chip.edge}</span>
          </button>
        ))}
        {settings.island_clones.length > 2 && (
          <button
            type="button"
            onClick={onManage}
            className="jn-interactive inline-flex h-9 cursor-pointer items-center rounded-[14px] bg-jn-well px-2.5 text-xs font-medium text-jn-text-2 hover:bg-jn-track/70"
          >
            {t("+{count} 个分身", { count: settings.island_clones.length - 2 })}
          </button>
        )}
      </div>

      <div className="flex shrink-0 items-center gap-2">
        <IslandActionButton
          action="refresh"
          icon="refresh"
          label={t("刷新 · {minutes} 分钟", { minutes: settings.refresh_minutes })}
          done={t("已开始刷新")}
        />
        <Button
          kind="soft"
          size="sm"
          icon="add"
          loading={creating}
          disabled={!ready || !isTauri || creating || count >= MAX_ISLANDS}
          onClick={createClone}
        >
          {t("开启分身")}
        </Button>
      </div>
    </section>
  )
}

/** 二级页完整「连接与分身」管理表 */
export function IslandClonesTable({ settings, ready }: { settings: AppSettings; ready: boolean }) {
  const { t, locale } = useI18n()
  const conn = useConnections()
  const toast = useToast()
  const cfg = useSettings()
  const [source, setSource] = useState("")
  const [creating, setCreating] = useState(false)
  const [destroying, setDestroying] = useState<{ id: string | null; name: string } | null>(null)
  const [destroyingBusy, setDestroyingBusy] = useState(false)
  const count = 1 + settings.island_clones.length
  const hidden = !settings.island_visible

  const rows = useMemo(
    () => [
      {
        id: null as string | null,
        name: t("本体"),
        connectionId: settings.island_connection_id,
        connectionName: settings.island_connection_name,
        edge: settings.dock.edge,
      },
      ...settings.island_clones.map((clone, index) => ({
        id: clone.id as string | null,
        name: t("分身 {index}", { index: index + 1 }),
        connectionId: clone.connection_id,
        connectionName: clone.connection_name,
        edge: clone.dock.edge,
      })),
    ],
    [settings, t],
  )

  const connectionOptions = useMemo<SelectOption[]>(
    () =>
      buildIslandConnectionOptions(conn.connections).map((option) => ({
        value: option.id,
        label: option.title,
      })),
    [conn.connections, locale],
  )

  const positionOptions = useMemo<SelectOption[]>(
    () => POSITION_OPTIONS.map((opt) => ({ ...opt, label: t(opt.label) })),
    [t],
  )

  const sourceRow = rows.find((row) => (row.id ?? "") === source) ?? rows[0]
  const sourceOptions: SelectOption[] = rows.map((row) => ({ value: row.id ?? "", label: t("来源：{name}", { name: row.name }) }))

  const create = () => {
    setCreating(true)
    void api
      .islandAction("clone_create", sourceRow.id)
      .then(() => toast.success(t("已开启分身"), t("沿用{name}的连接", { name: sourceRow.name })))
      .catch((reason) => toast.danger(t("开启分身失败"), String(reason)))
      .finally(() => setCreating(false))
  }

  const confirmDestroy = async () => {
    if (!destroying) return
    setDestroyingBusy(true)
    try {
      await api.islandAction("clone_destroy", destroying.id)
      toast.success(t("已销毁{name}", { name: destroying.name }))
      setDestroying(null)
    } catch (reason) {
      toast.danger(t("销毁失败"), String(reason))
    } finally {
      setDestroyingBusy(false)
    }
  }

  return (
    <Card
      className="gap-2 px-5 pt-4 pb-3.5"
      header={
        <>
          <span className="grid size-8 shrink-0 place-items-center rounded-[10px] bg-jn-primary-wash text-jn-primary">
            <Icon name="copy" size="sm" />
          </span>
          <CardTitle>{t("连接与分身")}</CardTitle>
          <span className="tnum font-mono text-xs text-jn-text-3">
            {count} / {MAX_ISLANDS}
          </span>
          <span className="flex-1" />
          <Select
            variant="filter"
            width="full"
            className="h-8 w-[124px]"
            label={t("新分身来源")}
            disabled={!ready}
            value={sourceRow.id ?? ""}
            options={sourceOptions}
            onChange={setSource}
          />
          <Button
            kind="soft"
            size="sm"
            icon="add"
            loading={creating}
            disabled={!ready || !isTauri || creating || count >= MAX_ISLANDS}
            onClick={create}
          >
            {t("开启分身")}
          </Button>
        </>
      }
    >
      <div role="table" aria-label={t("灵动岛窗口")} className="flex flex-col gap-1">
        <div
          role="row"
          className="grid h-[30px] grid-cols-[108px_minmax(0,1fr)_120px_36px] items-center gap-3 px-2.5 text-[11.5px] font-medium text-jn-text-3"
        >
          <span role="columnheader">{t("灵动岛窗口")}</span>
          <span role="columnheader">{t("显示连接")}</span>
          <span role="columnheader">{t("显示位置")}</span>
          <span role="columnheader" className="text-right">
            {t("操作")}
          </span>
        </div>
        {rows.map((row, index) => (
          <div
            key={row.id ?? "primary"}
            role="row"
            className={cn(
              "grid min-h-[50px] grid-cols-[108px_minmax(0,1fr)_120px_36px] items-center gap-3 rounded-[14px] px-2.5 py-1.5",
              index % 2 === 0 && "bg-jn-well",
            )}
          >
            <span role="cell" className="flex min-w-0 items-center gap-1.5">
              <span className="truncate text-[13px] font-semibold text-jn-text">{row.name}</span>
              {row.id === null && <Tag>{t("本体")}</Tag>}
            </span>
            <span role="cell" className="min-w-0">
              <Select
                variant="field"
                width="full"
                className="h-9 bg-jn-surface"
                label={t("{name}的显示连接", { name: row.name })}
                disabled={!ready || hidden || conn.loading}
                value={row.connectionId}
                placeholder={row.connectionName ?? (conn.loading ? t("读取连接中…") : t("未选择连接"))}
                options={connectionOptions}
                onChange={(id) => void cfg.setIslandConnection(id, row.id)}
              />
            </span>
            <span role="cell" className="min-w-0">
              <Select
                variant="field"
                width="full"
                className="h-9 bg-jn-surface"
                label={t("{name}的显示位置", { name: row.name })}
                disabled={!ready || hidden || !isTauri}
                value={row.edge ?? "free"}
                options={positionOptions}
                onChange={(value) => {
                  void api
                    .islandPosition(value === "free" ? null : (value as DockEdgeDto), row.id)
                    .catch((reason) => toast.danger(t("调整显示位置失败"), String(reason)))
                }}
              />
            </span>
            <span role="cell" className="flex justify-end">
              <RowMenu
                name={row.name}
                canDestroy={count > 1 && isTauri}
                onDestroy={() => setDestroying({ id: row.id, name: row.name })}
              />
            </span>
          </div>
        ))}
      </div>

      {conn.error && (
        <p role="status" className="px-1 text-xs text-jn-danger">
          {t("连接列表读取失败：{error}", { error: conn.error })}
        </p>
      )}
      <p className="px-1 pt-1 text-[11.5px] text-jn-text-3">
        {t("新分身沿用来源窗口的连接；关闭显示时，连接与位置操作禁用。最多 {max} 个，最后一个不可销毁。", { max: MAX_ISLANDS })}
      </p>

      <ConfirmDialog
        open={Boolean(destroying)}
        onOpenChange={(open) => {
          if (!open && !destroyingBusy) setDestroying(null)
        }}
        title={destroying ? t("销毁「{name}」？", { name: destroying.name }) : ""}
        description={t("将关闭这个灵动岛并移除它的窗口配置。账号连接和历史统计会保留。")}
        confirmText={t("销毁灵动岛")}
        kind="danger"
        loading={destroyingBusy}
        onConfirm={() => void confirmDestroy()}
      />
    </Card>
  )
}

function RowMenu({ name, canDestroy, onDestroy }: { name: string; canDestroy: boolean; onDestroy: () => void }) {
  const { t } = useI18n()
  const glide = useGlidePill()
  return (
    <Menu.Root modal={false}>
      <Menu.Trigger asChild>
        <IconButton icon="more" label={t("{name}的更多操作", { name })} size="sm" kind="ghost" />
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content
          ref={glide}
          align="end"
          sideOffset={6}
          collisionPadding={12}
          className="jn-popover z-[140] min-w-[140px] rounded-[14px] border border-jn-line bg-jn-surface p-1.5 shadow-jn-surface"
        >
          <Menu.Item
            disabled={!canDestroy}
            onSelect={onDestroy}
            className="flex h-8 cursor-pointer select-none items-center gap-2 rounded-[10px] px-2.5 text-xs font-medium text-jn-danger outline-none data-[highlighted]:bg-jn-danger-soft data-[disabled]:pointer-events-none data-[disabled]:text-jn-text-3 data-[disabled]:opacity-50"
          >
            <Icon name="delete" size="sm" />
            {t("销毁此灵动岛")}
          </Menu.Item>
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  )
}
