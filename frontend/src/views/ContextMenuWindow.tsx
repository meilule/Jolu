import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react"
import { api, isTauri, listenEvent, resolveIslandLinkage } from "@/lib/api"
import { EVENTS } from "@/lib/events"
import { i18nKey, useI18n } from "@/i18n"
import { buildIslandConnectionOptions } from "@/lib/islandConnections"
import { enableIslandFollowActive, selectIslandConnection } from "@/lib/islandConnectionActions"
import { cloneActions, islandCount, islandIdFromSearch, islandProfile } from "@/lib/islandProfile"
import { useSettings } from "@/hooks/useSettings"
import { useConnections } from "@/hooks/useConnections"
import { cn } from "@/lib/utils"
import { Icon, type IconName } from "@/icons"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { ConfirmDialog } from "@/components/ui/ConfirmDialog"
import type { ProviderId } from "@/lib/providerCatalog"

const POSITION_ITEMS: { id: "free" | "top" | "bottom" | "left" | "right"; label: string; icon: IconName }[] = [
  { id: "free", label: i18nKey("自由悬浮"), icon: "appWindow" },
  { id: "top", label: i18nKey("顶部停靠"), icon: "panelTop" },
  { id: "bottom", label: i18nKey("底部停靠"), icon: "panelBottom" },
  { id: "left", label: i18nKey("左侧停靠"), icon: "panelLeft" },
  { id: "right", label: i18nKey("右侧停靠"), icon: "panelRight" },
]

const POSITION_SHORT: Record<string, string> = {
  free: i18nKey("悬浮"),
  top: i18nKey("顶部"),
  bottom: i18nKey("底部"),
  left: i18nKey("左侧"),
  right: i18nKey("右侧"),
}

/**
 * 系统托盘与后备右键菜单窗口（jolu-new.pen I-06 / I-09）：
 * - 统一采用新版 `jn-*` 圆角 18px 视觉，随主窗口浅/深色自动切换；
 * - 根菜单分固定顶栏、中间可滚动区（溢出显细滚动条）与托盘固定吸底「退出 Jolu」，
 *   最大高度扣减 `top` 偏移，保证小屏、高缩放或自动隐藏任务栏下退出键始终可见。
 */
export function ContextMenuWindow() {
  const { t, locale } = useI18n()
  const [islandMenu, setIslandMenu] = useState(() => new URLSearchParams(window.location.search).get("source") === "island")
  const [cloneId, setCloneId] = useState<string | null>(() => islandIdFromSearch(window.location.search))
  const [active, setActive] = useState(() => !isTauri)
  const [reopenRequest, setReopenRequest] = useState(0)
  const [dprTick, setDprTick] = useState(0)
  const { settings } = useSettings()
  const { connections, loading, error: connectionError } = useConnections()
  const [page, setPage] = useState<"root" | "connections" | "position">("root")
  const [busy, setBusy] = useState(false)
  const [refreshing, setRefreshing] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [destroying, setDestroying] = useState(false)
  const [orbActive, setOrbActive] = useState(false)
  const ref = useRef<HTMLDivElement>(null)
  const listRef = useRef<HTMLDivElement>(null)
  const subRef = useRef<HTMLDivElement>(null)
  const closeTimer = useRef<number | undefined>(undefined)
  const lastFitRef = useRef<{ key: string; height: number } | null>(null)
  const [layout, setLayout] = useState<Awaited<ReturnType<typeof api.menuFit>> | null>(null)
  const [subTop, setSubTop] = useState(6)

  useEffect(() => {
    if (!isTauri) return
    let disposed = false
    let off: (() => void) | undefined
    void api.botOrbState().then((st) => {
      if (!disposed) setOrbActive(st.active)
    }).catch(() => {})
    void listenEvent(EVENTS.BOT_ORB_STATE, (st) => {
      if (!disposed) setOrbActive(st.active)
    }).then((un) => {
      if (disposed) un()
      else off = un
    })
    return () => {
      disposed = true
      off?.()
    }
  }, [])

  const cancelClose = () => window.clearTimeout(closeTimer.current)
  const closeLater = () => {
    cancelClose()
    closeTimer.current = window.setTimeout(() => setPage("root"), 180)
  }
  const openSub = (next: "connections" | "position") => {
    cancelClose()
    setPage(next)
  }
  useEffect(() => () => window.clearTimeout(closeTimer.current), [])

  useEffect(() => {
    let disposed = false
    const offs: Array<() => void> = []
    const refresh = () => {
      void api.menuRefreshing().then((v) => { if (!disposed) setRefreshing(v) }).catch(() => {})
    }
    refresh()
    const keep = (off: () => void) => { if (disposed) off(); else offs.push(off) }
    void listenEvent(EVENTS.MENU_STATE_CHANGED, refresh).then(keep)
    void listenEvent(EVENTS.MENU_REOPEN, (source) => {
      refresh()
      setIslandMenu(source.island)
      setCloneId(source.island ? source.clone : null)
      setActive(true)
      setPage("root")
      setBusy(false)
      setError(null)
      setDestroying(false)
      setReopenRequest((value) => value + 1)
    }).then(keep)
    // 预建窗口冷启动期间若 open() 早于监听注册触发，主动拉取最新来源并避免预热期误报缺少位置。
    if (isTauri) {
      void api.menuSource()
        .then((source) => {
          if (disposed) return
          setIslandMenu(source.island)
          setCloneId(source.island ? source.clone : null)
          if (source.active) {
            setActive(true)
            setReopenRequest((value) => value + 1)
          }
        })
        .catch(() => {
          if (!disposed) setActive(true)
        })
    }
    return () => { disposed = true; offs.forEach((off) => off()) }
  }, [])

  // 多屏跨不同 DPI 迁移后重新测量高度，避免缩放切换导致底部被裁。
  useEffect(() => {
    if (typeof window.matchMedia !== "function") return
    const media = window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`)
    const onChange = () => setDprTick((value) => value + 1)
    media.addEventListener("change", onChange)
    return () => media.removeEventListener("change", onChange)
  }, [dprTick])

  useLayoutEffect(() => {
    const element = ref.current
    if (!element || !active) return
    let disposed = false
    const fitKey = `${islandMenu}:${reopenRequest}:${dprTick}`
    const fit = () => {
      if (!isTauri) return
      const scrollEl = listRef.current
      const overflow = scrollEl ? Math.max(0, scrollEl.scrollHeight - scrollEl.clientHeight) : 0
      const naturalHeight = Math.ceil(element.offsetHeight + overflow + 2)
      const prev = lastFitRef.current
      if (prev && prev.key === fitKey && Math.abs(prev.height - naturalHeight) < 1) return
      lastFitRef.current = { key: fitKey, height: naturalHeight }
      void api.menuFit(naturalHeight)
        .then((next) => { if (!disposed) setLayout(next) })
        .catch((reason) => { if (!disposed) setError(String(reason)) })
    }
    const observer = new ResizeObserver(fit)
    observer.observe(element)
    if (listRef.current) observer.observe(listRef.current)
    fit()
    element.focus()
    return () => { disposed = true; observer.disconnect() }
  }, [active, islandMenu, reopenRequest, dprTick, error, locale])

  useLayoutEffect(() => {
    if (layout && isTauri) {
      ref.current?.focus()
      void api.menuShow().catch((reason) => setError(String(reason)))
    }
  }, [layout])

  useLayoutEffect(() => {
    if (page === "root") return
    const place = () => {
      const trigger = ref.current?.querySelector<HTMLElement>(`[data-submenu="${page}"]`)
      const panel = subRef.current
      if (trigger && panel) {
        setSubTop(Math.max(6, Math.min(trigger.getBoundingClientRect().top, window.innerHeight - panel.offsetHeight - 6)))
      }
    }
    place()
    const observer = new ResizeObserver(place)
    if (subRef.current) observer.observe(subRef.current)
    window.addEventListener("resize", place)
    return () => { observer.disconnect(); window.removeEventListener("resize", place) }
  }, [page, layout])

  const act = async (action: () => Promise<unknown>) => {
    if (busy) return
    setBusy(true)
    setError(null)
    try {
      await action()
    } catch (reason) {
      setError(String(reason))
      setBusy(false)
    }
  }

  const target = islandMenu ? cloneId : null
  const profile = islandProfile(settings, target)
  const linkage = resolveIslandLinkage(settings.island_linkage)
  const followActive = !target && Boolean(linkage.follow_active)
  const total = islandCount(settings)
  const { canCreate, canDestroy } = cloneActions(total)
  const connectionOptions = useMemo(() => buildIslandConnectionOptions(connections), [connections])
  const posMeta = t(POSITION_SHORT[profile.dock.edge ?? "free"] ?? i18nKey("悬浮"))
  const connMeta = followActive ? t("自动") : (profile.connection_name ?? undefined)

  const row = (
    label: string,
    action: () => void,
    options: {
      icon?: IconName
      platform?: ProviderId
      checked?: boolean
      sub?: "connections" | "position"
      radio?: boolean
      disabled?: boolean
      danger?: boolean
      accent?: boolean
      meta?: string
      badge?: string
      badgeAccent?: boolean
      subtext?: string
      spin?: boolean
      tall?: boolean
    } = {},
  ) => {
    const activeRow = Boolean(options.checked && options.accent)
    return (
      <button
        key={`${label}:${options.meta ?? ""}`}
        type="button"
        role={options.checked !== undefined ? (options.radio ? "menuitemradio" : "menuitemcheckbox") : "menuitem"}
        aria-checked={options.checked}
        aria-haspopup={options.sub ? "menu" : undefined}
        aria-expanded={options.sub ? page === options.sub : undefined}
        aria-controls={options.sub && page === options.sub ? "island-submenu" : undefined}
        data-submenu={options.sub}
        disabled={busy || options.disabled}
        onClick={action}
        onPointerEnter={(event) => {
          if (event.currentTarget.closest("#island-submenu")) cancelClose()
          else if (!busy && !options.disabled) {
            if (options.sub) openSub(options.sub)
            else closeLater()
          }
        }}
        className={cn(
          "flex w-full shrink-0 items-center gap-2.5 rounded-[9px] px-2.5 text-left text-[12.5px] outline-none transition-colors focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-jn-primary disabled:pointer-events-none",
          options.subtext ? "py-1.5" : options.tall ? "h-[32px]" : "h-[30px]",
          options.disabled && "opacity-40",
          activeRow
            ? "bg-jn-primary-wash text-jn-primary-ink hover:bg-jn-primary-soft/80"
            : options.sub === page
              ? "bg-jn-well font-semibold text-jn-text"
              : options.danger
                ? "font-medium text-jn-danger hover:bg-jn-danger-soft"
                : "text-jn-text hover:bg-jn-well",
        )}
      >
        <span className="grid size-4 shrink-0 place-items-center">
          {options.platform ? (
            <PlatformLogo platform={options.platform} size={14} />
          ) : options.icon ? (
            <Icon
              name={options.icon}
              size="sm"
              className={cn(
                options.danger
                  ? "text-jn-danger"
                  : options.accent || options.checked
                    ? "text-jn-primary"
                    : "text-jn-text-2",
                options.spin && "animate-spin",
              )}
            />
          ) : null}
        </span>

        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className={cn("truncate", activeRow && "font-semibold")}>{label}</span>
          {options.subtext && <span className="truncate text-[10.5px] text-jn-text-3">{options.subtext}</span>}
        </span>

        {options.meta && (
          <span className={cn("tnum shrink-0 text-[11px]", options.accent ? "font-medium text-jn-primary-ink" : "text-jn-text-3")}>
            {options.meta}
          </span>
        )}
        {options.badge && (
          <span
            className={cn(
              "tnum inline-flex h-5 shrink-0 items-center rounded-full px-2 font-mono text-[10.5px] font-semibold",
              options.badgeAccent ? "bg-jn-primary-soft text-jn-primary-ink" : "bg-jn-well text-jn-text-3",
            )}
          >
            {options.badge}
          </span>
        )}
        {options.checked && <Icon name="check" size="sm" className="shrink-0 text-jn-primary" />}
        {options.sub && <Icon name="next" size="xs" className="shrink-0 text-jn-text-3" />}
      </button>
    )
  }

  const command = (id: string) => () => { void act(() => api.menuAction(id)) }
  const separator = <div role="separator" className="mx-2 my-0.5 h-px shrink-0 bg-jn-line" />

  const keyDown = (event: KeyboardEvent<HTMLDivElement>, submenu = false) => {
    if (event.key === "Escape" || (submenu && event.key === "ArrowLeft")) {
      event.preventDefault()
      cancelClose()
      if (page !== "root") {
        ref.current?.querySelector<HTMLButtonElement>(`[data-submenu="${page}"]`)?.focus()
        setPage("root")
      } else {
        void api.menuClose()
      }
    }
    if (!submenu && event.key === "ArrowRight") {
      const subTarget = (document.activeElement as HTMLElement)?.dataset.submenu
      if (subTarget === "connections" || subTarget === "position") {
        event.preventDefault()
        openSub(subTarget)
        window.requestAnimationFrame(() => subRef.current?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus())
      }
    }
    if (["ArrowDown", "ArrowUp", "Home", "End", "Tab"].includes(event.key)) {
      event.preventDefault()
      const buttons = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"))
      const index = buttons.indexOf(document.activeElement as HTMLButtonElement)
      const step = event.key === "ArrowUp" || (event.key === "Tab" && event.shiftKey) ? -1 : 1
      const next =
        event.key === "Home"
          ? 0
          : event.key === "End"
            ? buttons.length - 1
            : index < 0
              ? step > 0 ? 0 : buttons.length - 1
              : (index + step + buttons.length) % buttons.length
      buttons[next]?.focus()
    }
  }

  const rootX = layout?.root_x ?? 6
  const rootY = layout?.root_y ?? 6
  const rootWidth = layout?.root_width ?? 268
  const subWidth = layout?.sub_width ?? 300
  const maxRootHeight = layout?.max_root_height
    ? `min(${Math.floor(layout.max_root_height)}px, calc(100dvh - ${rootY}px - 6px))`
    : `calc(100dvh - ${rootY}px - 6px)`
  const rootPanelClass =
    "absolute outline-none flex flex-col overflow-hidden rounded-[18px] border border-jn-line bg-jn-surface p-[7px] shadow-[0_12px_30px_var(--jn-shadow)]"
  const subPanelClass =
    "menu-scroll absolute outline-none flex flex-col gap-0.5 overflow-y-auto overscroll-contain rounded-[18px] border border-jn-line bg-jn-surface p-[7px] shadow-[0_12px_30px_var(--jn-shadow)]"

  const cloneIdx = target ? settings.island_clones.findIndex((c) => c.id === target) : -1
  const identityLabel = target
    ? (cloneIdx >= 0 ? t("分身 {index}", { index: cloneIdx + 1 }) : t("分身"))
    : t("本体")
  const headerName = islandMenu
    ? `${identityLabel}${profile.connection_name ? ` · ${profile.connection_name}` : ""}`
    : "Jolu"

  return (
    <div
      className="fixed inset-0"
      onContextMenu={(event) => event.preventDefault()}
      onPointerDown={(event) => { if (event.target === event.currentTarget) void api.menuClose() }}
    >
      <div
        ref={ref}
        tabIndex={-1}
        role="menu"
        aria-label={islandMenu ? t("灵动岛菜单") : t("托盘菜单")}
        className={rootPanelClass}
        style={{
          left: rootX,
          top: rootY,
          width: rootWidth,
          maxHeight: maxRootHeight,
          visibility: isTauri && !layout ? "hidden" : undefined,
        }}
        onPointerEnter={cancelClose}
        onPointerLeave={closeLater}
        onKeyDown={(event) => keyDown(event)}
      >
        {/* 顶部身份状态条（固定不滚动） */}
        <div className="mb-1 flex h-8 shrink-0 items-center gap-2 rounded-[10px] bg-jn-well px-2.5">
          <i className={cn("size-[7px] shrink-0 rounded-full", target ? "bg-jn-info" : settings.island_visible ? "bg-jn-primary" : "bg-jn-text-3")} />
          <span className="min-w-0 flex-1 truncate text-xs font-bold text-jn-text">{headerName}</span>
          {islandMenu ? (
            <span className="tnum font-mono text-[11px] font-semibold text-jn-text-3">{total}/8</span>
          ) : (
            <span className="text-[11px] font-medium text-jn-primary-ink">
              {settings.island_visible
                ? (total === 1 ? t("运行中 · 1 岛") : t("运行中 · {count} 岛", { count: total }))
                : t("已隐藏")}
            </span>
          )}
        </div>

        {/* 中间菜单区：矮屏 / 高缩放时仅此处滚动并显细滚动条 */}
        <div ref={listRef} data-menu-scroll className="menu-scroll flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto overscroll-contain">
          {row(t("打开主面板"), command("open_main"), { icon: "panelOpen" })}
          {row(refreshing ? t("刷新中…") : t("立即刷新"), command("refresh"), {
            icon: "refresh",
            disabled: refreshing,
            spin: refreshing,
            meta: refreshing ? undefined : `${settings.refresh_minutes}m`,
          })}
          {separator}

          {!islandMenu &&
            row(t("显示灵动岛"), command("toggle_island"), {
              icon: settings.island_visible ? "eye" : "eyeOff",
              checked: settings.island_visible,
            })}
          {row(t("切换连接"), () => openSub("connections"), {
            icon: "connect",
            sub: "connections",
            meta: connMeta,
            disabled: !settings.island_visible,
          })}
          {row(t("显示位置"), () => openSub("position"), {
            icon: "move",
            sub: "position",
            meta: posMeta,
            disabled: !settings.island_visible,
          })}
          {row(t("始终置顶"), command("topmost"), { icon: "pin", checked: settings.always_on_top })}
          {row(t("免打扰"), command("dnd"), {
            icon: "bellOff",
            badge: settings.dnd ? t("已开启", undefined, "tray") : undefined,
            badgeAccent: settings.dnd,
            meta: settings.dnd ? undefined : t("关"),
            accent: settings.dnd,
          })}

          {islandMenu ? (
            <>
              {separator}
              {settings.island_style === "capsule" &&
                (linkage.bot_orb_enabled || orbActive) &&
                row(
                  orbActive ? t("召回独立 Bot 圆球") : t("放出独立 Bot 圆球"),
                  () => {
                    void act(async () => {
                      if (orbActive) await api.botOrbRecall()
                      else await api.botOrbDetach(null, null)
                      await api.menuClose()
                    })
                  },
                  {
                    icon: orbActive ? "dock" : "bot",
                    accent: true,
                    badge: orbActive ? t("外出中") : t("桌宠"),
                    badgeAccent: orbActive,
                  },
                )}
              {row(t("开启分身"), command("clone_create"), { icon: "copyPlus", badge: `${total}/8`, disabled: !canCreate })}
              {target && row(t("以此分身为主"), command("clone_promote"), { icon: "crown", accent: true })}
              {canDestroy && row(target ? t("销毁此分身") : t("销毁灵动岛"), () => setDestroying(true), { icon: "delete", danger: true })}
              {separator}
              {row(total > 1 ? t("隐藏全部灵动岛") : t("隐藏灵动岛"), command("toggle_island"), { icon: "eyeOff" })}
            </>
          ) : (
            <>
              {separator}
              {row(t("重置窗口位置"), command("reset_layout"), { icon: "scan" })}
              {row(t("设置"), command("open_source_settings"), { icon: "sliders" })}
              {row(t("关于 Jolu"), command("about"), { icon: "info" })}
            </>
          )}
        </div>

        {/* 托盘菜单底部独立吸底栏：任何分辨率 / 缩放下都不被中间滚动挤出可视区 */}
        {!islandMenu && (
          <div data-menu-quit-footer className="mt-1 shrink-0 border-t border-jn-line pt-1">
            {row(t("退出 Jolu"), command("quit"), { icon: "logOut", danger: true, tall: true })}
          </div>
        )}

        {error && <p role="alert" className="shrink-0 p-2 text-xs text-jn-danger">{error}</p>}
      </div>

      {page !== "root" && (
        <div
          ref={subRef}
          id="island-submenu"
          role="menu"
          aria-label={page === "position" ? t("显示位置") : t("切换连接")}
          className={subPanelClass}
          style={{
            top: subTop,
            left: layout?.side === "left" ? rootX - subWidth - 6 : rootX + rootWidth + 6,
            width: subWidth,
            maxHeight: `calc(100dvh - ${subTop}px - 6px)`,
          }}
          onPointerEnter={cancelClose}
          onPointerLeave={closeLater}
          onKeyDown={(event) => keyDown(event, true)}
        >
          {page === "position" && (
            <>
              <div className="px-2.5 py-1 text-[11px] font-semibold text-jn-text-3">{t("停靠位置")}</div>
              {POSITION_ITEMS.map((item) =>
                row(t(item.label), command(`pos_${item.id}`), {
                  icon: item.icon,
                  radio: true,
                  checked: (profile.dock.edge ?? "free") === item.id,
                  accent: (profile.dock.edge ?? "free") === item.id,
                }),
              )}
            </>
          )}

          {page === "connections" && (
            <>
              <div className="flex items-center justify-between px-2.5 py-1 text-[11px] font-semibold text-jn-text-3">
                <span>{t("切换连接 · 全部平台")}</span>
                <span className="tnum font-mono text-[10.5px] text-jn-primary-ink">
                  {loading ? t("读取中…") : t("{count} 个可用", { count: connectionOptions.filter((c) => c.connected).length })}
                </span>
              </div>

              {!target && (
                <>
                  {row(
                    t("智能跟随活跃 Agent / 账号"),
                    () => {
                      void act(async () => {
                        await enableIslandFollowActive({ cloneId: target, linkage, isTauri: true, api })
                        await api.menuClose()
                      })
                    },
                    {
                      icon: "zap",
                      subtext: t("自动切换正在写入的工具与本机登录账号"),
                      radio: true,
                      checked: followActive,
                      accent: followActive,
                    },
                  )}
                  {separator}
                </>
              )}

              {loading && (
                <p className="flex items-center gap-2 px-2.5 py-3 text-xs text-jn-text-3">
                  <Icon name="refresh" size="xs" className="animate-spin" />
                  {t("正在读取连接…")}
                </p>
              )}
              {connectionError && <p role="alert" className="p-2 text-xs text-jn-danger">{t("连接读取失败：{reason}", { reason: connectionError })}</p>}

              {!loading &&
                connectionOptions.map((item) =>
                  row(
                    item.title,
                    () => {
                      void act(async () => {
                        await selectIslandConnection({ id: item.id, cloneId: target, linkage, isTauri: true, api })
                        await api.menuClose()
                      })
                    },
                    {
                      platform: item.logoId,
                      radio: true,
                      checked: !followActive && item.id === profile.connection_id,
                      accent: !followActive && item.id === profile.connection_id,
                      disabled: !item.connected,
                      badge: item.statusLabel ?? item.kindLabel,
                    },
                  ),
                )}

              {!loading && !connectionError && connectionOptions.length === 0 && (
                <p className="px-2.5 py-3 text-xs text-jn-text-3">{t("暂无连接，请在主面板添加")}</p>
              )}

              {separator}
              {row(t("管理连接与账号…"), command("open_source_settings"), { icon: "sliders", meta: t("供应商") })}
            </>
          )}
        </div>
      )}

      {destroying && (
        <ConfirmDialog
          compact
          width={320}
          title={t("销毁此灵动岛？")}
          description={t("将关闭此窗口并移除它的窗口配置，保留账号连接和历史统计。")}
          confirmLabel={t("销毁灵动岛")}
          danger
          onClose={() => setDestroying(false)}
          onConfirm={() => api.menuAction("clone_destroy")}
        />
      )}
    </div>
  )
}
