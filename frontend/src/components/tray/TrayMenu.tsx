import { Icon, type IconName } from "@/icons"
import { t, translateDynamic, useI18n } from "@/i18n"
import { cn } from "@/lib/utils"

/**
 * 系统托盘右键菜单预览组件（jolu-new.pen I-06）。
 * 同步升级为 `jn-*` 圆角 18px 视觉，与真实 `ContextMenuWindow.tsx` 保持一致。
 */
export const TRAY_MENU_WIDTH = 264

type Item =
  | { sep: true }
  | {
      sep?: false
      label: string
      icon?: IconName
      check?: boolean
      sub?: boolean
      hint?: string
      danger?: boolean
      accent?: boolean
      disabled?: boolean
    }

export interface TrayState {
  refreshing?: boolean
  islandHidden?: boolean
  dnd?: boolean
}

export function trayItems(s: TrayState = {}): Item[] {
  return [
    { label: t("打开主面板"), icon: "panelOpen" },
    s.refreshing
      ? { label: t("刷新中…"), icon: "refresh", disabled: true }
      : { label: t("立即刷新"), icon: "refresh", hint: "5m" },
    { sep: true },
    { label: t("显示灵动岛"), icon: s.islandHidden ? "eyeOff" : "eye", check: !s.islandHidden },
    { label: t("切换连接"), icon: "connect", sub: true, disabled: !!s.islandHidden },
    { label: t("显示位置"), icon: "move", sub: true, disabled: !!s.islandHidden },
    { label: t("始终置顶"), icon: "pin", check: true },
    s.dnd
      ? { label: t("免打扰"), icon: "bellOff", accent: true, hint: t("已开启", undefined, "tray") }
      : { label: t("免打扰"), icon: "bellOff", hint: t("关") },
    { sep: true },
    { label: t("重置窗口位置"), icon: "scan" },
    { label: t("设置"), icon: "sliders" },
    { label: t("关于 Jolu"), icon: "info" },
    { sep: true },
    { label: t("退出 Jolu"), icon: "logOut", danger: true },
  ]
}

export function TrayMenu({ state = {} }: { state?: TrayState }) {
  useI18n()
  return (
    <div
      className="flex flex-col gap-0.5 rounded-[18px] border border-jn-line bg-jn-surface p-[7px] shadow-[0_12px_30px_var(--jn-shadow)]"
      style={{ width: TRAY_MENU_WIDTH }}
    >
      <div className="mb-1 flex h-9 items-center gap-2 rounded-[12px] bg-jn-well px-2.5">
        <i className={cn("size-[7px] shrink-0 rounded-full", state.islandHidden ? "bg-jn-text-3" : "bg-jn-primary")} />
        <span className="min-w-0 flex-1 truncate text-xs font-bold text-jn-text">Jolu</span>
        <span className="text-[11px] font-medium text-jn-primary-ink">
          {state.islandHidden ? t("已隐藏") : t("运行中 · 1 岛")}
        </span>
      </div>
      {trayItems(state).map((it, i) =>
        "sep" in it && it.sep ? (
          <div key={i} className="mx-2 my-1 h-px bg-jn-line" />
        ) : (
          <div
            key={i}
            className={cn(
              "flex h-[34px] w-full items-center gap-2.5 rounded-[10px] px-2.5",
              !it.disabled && (it.danger ? "hover:bg-jn-danger-soft" : "hover:bg-jn-well"),
              it.disabled && "pointer-events-none opacity-40",
            )}
          >
            <span className="grid size-4 shrink-0 place-items-center">
              {it.icon && (
                <Icon
                  name={it.icon}
                  size="sm"
                  className={cn(
                    it.danger ? "text-jn-danger" : it.accent || it.check ? "text-jn-primary" : "text-jn-text-2",
                  )}
                />
              )}
            </span>
            <span
              className={cn(
                "min-w-0 flex-1 truncate text-[12.5px]",
                it.danger ? "text-jn-danger" : it.accent ? "font-semibold text-jn-primary-ink" : "text-jn-text",
              )}
            >
              {it.label}
            </span>
            {it.hint && (
              <span
                className={cn(
                  "text-[11px]",
                  it.accent
                    ? "rounded-full bg-jn-primary-soft px-2 py-0.5 text-[10.5px] font-semibold text-jn-primary-ink"
                    : "text-jn-text-3",
                )}
              >
                {it.hint}
              </span>
            )}
            {it.check && <Icon name="check" size="sm" className="shrink-0 text-jn-primary" />}
            {it.sub && <Icon name="next" size="xs" className="shrink-0 text-jn-text-3" />}
          </div>
        ),
      )}
    </div>
  )
}

/** 托盘 tooltip：平台、连接、各额度窗口已用百分比、最近更新时间 */
export function TrayTooltip({
  app,
  connection,
  quotas,
  updated,
}: {
  app: string
  connection: string
  quotas: { key: string; value: string }[]
  updated: string
}) {
  useI18n()
  return (
    <div className="flex w-[230px] flex-col gap-1 rounded-[14px] border border-jn-line bg-jn-surface px-3 py-2.5 shadow-[0_8px_24px_var(--jn-shadow)]">
      <span className="text-xs font-semibold text-jn-text">{app}</span>
      <span className="break-words text-[11px] text-jn-text-2">{connection}</span>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        {quotas.map((q) => (
          <span key={q.key} className="flex items-center gap-1.5">
            <span className="tnum font-mono text-[11px] text-jn-text-3">{translateDynamic(q.key)}</span>
            <span className="tnum font-mono text-xs font-semibold text-jn-text">{q.value}</span>
          </span>
        ))}
      </div>
      <span className="text-[10px] text-jn-text-3">{updated}</span>
    </div>
  )
}
