import { useMemo, useState } from "react"
import { useI18n } from "@/i18n"
import { SelectField, type SelectOption } from "@/components/ui/SelectField"
import { buildIslandConnectionOptions } from "@/lib/islandConnections"
import { Icon } from "@/icons"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import type { Connection } from "@/types"

const FOLLOW_ACTIVE_VALUE = "__follow_active__"

/** 兼容旧调用方的连接选择器：同样改为全平台真实连接列表，不再生成写死的未配置占位行。 */
export function IslandConnectionSwitcher({
  connections = [],
  selectedId,
  followActive = false,
  loading = false,
  onSelect,
  onSelectFollowActive,
  onOpenChange,
}: {
  connections?: Connection[]
  selectedId?: string
  followActive?: boolean
  loading?: boolean
  onSelect?: (id: string) => Promise<unknown>
  onSelectFollowActive?: () => Promise<unknown>
  onOpenChange?: (open: boolean) => void
}) {
  const { t, locale } = useI18n()
  const [pending, setPending] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const disabled = loading || pending || !onSelect
  const currentValue = followActive && onSelectFollowActive ? FOLLOW_ACTIVE_VALUE : (selectedId ?? "")

  const options = useMemo<SelectOption[]>(() => {
    const items = buildIslandConnectionOptions(connections)
    const head: SelectOption[] = onSelectFollowActive
      ? [
          {
            value: FOLLOW_ACTIVE_VALUE,
            label: t("智能跟随活跃 Agent / 账号"),
            description: t("自动跟随运行中的工具与本机切换的账号"),
            icon: <Icon name="zap" size="xs" className="text-jn-primary" />,
          },
        ]
      : !selectedId
        ? [{ value: "", label: t("选择连接"), disabled: true }]
        : []

    if (items.length === 0) {
      return [...head, { value: "__empty__", label: t("暂无已配置连接"), disabled: true }]
    }

    return [
      ...head,
      ...items.map((item) => ({
        value: item.id,
        label: item.statusLabel ? t("{title}（{status}）", { title: item.title, status: item.statusLabel }) : item.title,
        description: item.kindLabel,
        disabled: !item.connected,
        icon: <PlatformLogo platform={item.logoId} size={14} />,
      })),
    ]
  }, [connections, onSelectFollowActive, selectedId, locale, t])

  return (
    <div
      className="flex shrink-0 flex-col items-end gap-1"
      onPointerDown={(event) => event.stopPropagation()}
      onDoubleClick={(event) => event.stopPropagation()}
    >
      <SelectField
        label={t("切换连接")}
        value={currentValue}
        disabled={disabled}
        onOpenChange={onOpenChange}
        className="h-7 bg-jn-well text-[11px] font-medium"
        menuWidth={240}
        triggerLabel={
          <span className="inline-flex items-center gap-1">
            <Icon
              name={followActive && onSelectFollowActive ? "zap" : "connect"}
              size="xs"
              className={followActive && onSelectFollowActive ? "text-jn-primary" : undefined}
            />
            {pending ? t("切换中…") : loading ? t("读取连接…") : followActive && onSelectFollowActive ? t("智能跟随中") : t("切换连接")}
          </span>
        }
        options={options}
        onValueChange={async (id) => {
          if (!id || id === currentValue || id === "__empty__" || disabled) return
          setPending(true)
          setError(null)
          try {
            if (id === FOLLOW_ACTIVE_VALUE && onSelectFollowActive) {
              await onSelectFollowActive()
            } else {
              await onSelect?.(id)
            }
          } catch {
            setError(t("切换失败，请重试"))
          } finally {
            setPending(false)
          }
        }}
      />
      {error && <span role="alert" className="text-[10px] text-jn-danger">{error}</span>}
    </div>
  )
}
