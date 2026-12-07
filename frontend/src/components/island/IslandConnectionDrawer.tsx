import { useMemo, useState } from "react"
import { useI18n } from "@/i18n"
import { api, isTauri } from "@/lib/api"
import { buildIslandConnectionOptions } from "@/lib/islandConnections"
import { cn } from "@/lib/utils"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { Icon } from "@/icons"
import type { Connection } from "@/types"

export interface IslandConnectionControl {
  connections: Connection[]
  selectedId?: string
  followActive?: boolean
  loading?: boolean
  onSelect?: (id: string) => Promise<unknown>
  onSelectFollowActive?: () => Promise<unknown>
}

/** 展开卡片顶栏右侧的原生深色连接触发胶囊（I-08） */
export function IslandConnectionTrigger({
  open,
  followActive = false,
  canFollowActive = false,
  loading = false,
  pending = false,
  disabled = false,
  onToggle,
}: {
  open: boolean
  followActive?: boolean
  canFollowActive?: boolean
  loading?: boolean
  pending?: boolean
  disabled?: boolean
  onToggle: () => void
}) {
  const { t } = useI18n()
  const autoOn = followActive && canFollowActive
  return (
    <button
      type="button"
      aria-expanded={open}
      aria-label={t("切换显示连接")}
      disabled={disabled || loading || pending}
      onPointerDown={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onClick={(e) => {
        e.stopPropagation()
        onToggle()
      }}
      className={cn(
        "cap-trigger-pill",
        open && "cap-trigger-pill-on",
      )}
    >
      <Icon
        name={autoOn ? "zap" : "connect"}
        size="xs"
        className={autoOn ? "text-[var(--pn-capsule-green)]" : "text-[var(--pn-capsule-text-2)]"}
      />
      <span className="truncate">
        {pending ? t("切换中…") : loading ? t("读取中…") : autoOn ? t("智能跟随") : t("切换连接")}
      </span>
      <Icon
        name={open ? "collapse" : "expand"}
        size="xs"
        className="text-[var(--pn-capsule-text-3)]"
      />
    </button>
  )
}

/**
 * 展开态内嵌深色连接抽屉（I-08）：
 * - 直接内嵌于展开卡片内部，零白底弹窗、零窗口裁切；
 * - 置顶「智能跟随活跃 Agent / 账号」，下方按真实数据列出全部已录入平台（不再写死 Claude/Codex 未配置行）。
 */
export function IslandConnectionDrawer({
  connections,
  selectedId,
  followActive = false,
  loading = false,
  onSelect,
  onSelectFollowActive,
  onClose,
}: IslandConnectionControl & { onClose: () => void }) {
  const { t, locale } = useI18n()
  const [pending, setPending] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const options = useMemo(() => buildIslandConnectionOptions(connections), [connections, locale])
  const connectedCount = useMemo(() => options.filter((o) => o.connected).length, [options])
  const autoActive = Boolean(followActive && onSelectFollowActive)

  const runSelect = async (action: () => Promise<unknown>) => {
    if (pending) return
    setPending(true)
    setError(null)
    try {
      await action()
      onClose()
    } catch {
      setError(t("切换失败，请重试"))
    } finally {
      setPending(false)
    }
  }

  return (
    <div
      data-island-drawer="connections"
      onPointerDown={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      className="cap-drawer"
    >
      <div className="cap-drawer-head">
        <span className="inline-flex items-center gap-1.5 text-[11px] font-semibold text-[var(--pn-capsule-text-2)]">
          <Icon name="zap" size="xs" className="text-[var(--pn-capsule-green)]" />
          {t("切换显示连接")}
        </span>
        <span className="tnum font-mono text-[10px] text-[var(--pn-capsule-text-3)]">
          {loading ? t("读取中…") : t("{count} 个可用", { count: connectedCount })}
        </span>
      </div>

      {onSelectFollowActive && (
        <button
          type="button"
          disabled={pending}
          onClick={() => void runSelect(onSelectFollowActive)}
          className={cn("cap-drawer-auto", autoActive && "cap-drawer-auto-on")}
        >
          <Icon name="zap" size="sm" className="shrink-0 text-[var(--pn-capsule-green)]" />
          <span className="flex min-w-0 flex-1 flex-col gap-0.5 text-left">
            <span className="truncate text-xs font-semibold text-[var(--pn-capsule-text)]">
              {t("智能跟随活跃 Agent / 账号")}
            </span>
            <span className="truncate text-[10.5px] text-[var(--pn-capsule-text-2)]">
              {t("自动切换正在写入的工具与本机登录账号")}
            </span>
          </span>
          {autoActive && <Icon name="check" size="sm" className="shrink-0 text-[var(--pn-capsule-green)]" />}
        </button>
      )}

      <div className="cap-drawer-sep" />

      <div className="cap-drawer-list">
        {loading ? (
          <div className="flex items-center justify-center gap-2 py-3 text-[11px] text-[var(--pn-capsule-text-3)]">
            <Icon name="refresh" size="xs" className="animate-spin" />
            {t("正在读取已配置连接…")}
          </div>
        ) : options.length === 0 ? (
          <p className="py-2.5 text-center text-[11px] text-[var(--pn-capsule-text-3)]">
            {t("暂无已配置账号，可前往主面板添加")}
          </p>
        ) : (
          options.map((opt) => {
            const active = !autoActive && selectedId === opt.id
            return (
              <button
                key={opt.id}
                type="button"
                disabled={pending || !opt.connected || !onSelect}
                onClick={() => {
                  if (!onSelect || !opt.connected) return
                  void runSelect(() => onSelect(opt.id))
                }}
                className={cn(
                  "cap-drawer-row",
                  active && "cap-drawer-row-on",
                  !opt.connected && "opacity-45",
                )}
              >
                <PlatformLogo platform={opt.logoId} size={14} />
                <span className="min-w-0 flex-1 truncate text-left text-xs font-medium text-[var(--pn-capsule-text)]">
                  {opt.title}
                </span>
                <span className="cap-drawer-kind">{opt.kindLabel}</span>
                {opt.statusLabel ? (
                  <span className="text-[10px] text-[var(--pn-capsule-orange)]">{opt.statusLabel}</span>
                ) : active ? (
                  <Icon name="check" size="xs" className="shrink-0 text-[var(--pn-capsule-green)]" />
                ) : null}
              </button>
            )
          })
        )}
      </div>

      {error && (
        <p role="alert" className="px-2 pt-1 text-[10.5px] text-[var(--pn-capsule-red)]">
          {error}
        </p>
      )}

      <div className="cap-drawer-sep" />

      <button
        type="button"
        onClick={() => {
          onClose()
          if (isTauri) void api.openMainSection("connections").catch(() => {})
        }}
        className="cap-drawer-manage"
      >
        <Icon name="add" size="xs" />
        <span>{t("在主面板添加或管理连接…")}</span>
      </button>
    </div>
  )
}
