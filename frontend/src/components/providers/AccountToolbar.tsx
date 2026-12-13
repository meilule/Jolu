import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { JoluButton } from "@/components/ui/JoluButton"
import { useI18n } from "@/i18n"
import { UI_ICONS } from "@/icons"
import { PROVIDERS, connectionProviderId, providerEntry, type ProviderId } from "@/lib/providerCatalog"
import { cn } from "@/lib/utils"
import { SlideIndicator, useGlidePill } from "@/motion"
import type { Connection } from "@/types"
import * as Menu from "@radix-ui/react-dropdown-menu"
import { type ReactNode } from "react"

import { PoolFilter } from "./AccountPrivacy"

const { blocks: Blocks, expand: ChevronDown, privacyHide: EyeClosed, add: Plus, privacyInspect: ScanEye } = UI_ICONS
export function Header({
  total,
  current,
  flippedCount = 0,
  onCollapseAll,
  onAdd,
  hidden,
  onTogglePrivacy,
  batchControl,
  addDisabled = false,
  disabled = false,
}: {
  total: number
  current: number
  flippedCount?: number
  onCollapseAll?: () => void
  onAdd: () => void
  hidden: boolean
  onTogglePrivacy: () => void
  batchControl?: ReactNode
  addDisabled?: boolean
  disabled?: boolean
}) {
  const { t } = useI18n()
  return (
    <div className="flex min-h-9 shrink-0 flex-wrap items-center justify-between gap-3">
      <div className="flex flex-wrap items-baseline gap-2.5">
        <span className="text-[15px] font-bold text-jn-text">{t("账号管理", undefined, "accounts")}</span>
        <span className="text-xs text-jn-text-3">
          {flippedCount > 0
            ? t("{total} 个账号 · {current} 个当前使用 · 已翻开 {flippedCount} 张背面档案", { total, current, flippedCount })
            : t("{total} 个账号 · {current} 个当前使用", { total, current })}
        </span>
        {flippedCount > 1 && onCollapseAll && (
          <button type="button" onClick={onCollapseAll} className="text-xs font-semibold text-jn-primary-ink hover:underline">
            {t("全部翻回封面")}
          </button>
        )}
      </div>
      <div className="flex items-center gap-2">
        {batchControl}
        <JoluButton size="sm" variant="outline" disabled={disabled} aria-pressed={hidden} onClick={onTogglePrivacy}>
          {hidden ? <ScanEye aria-hidden strokeWidth={1.6} /> : <EyeClosed aria-hidden strokeWidth={1.6} />}
          {hidden ? t("显示敏感信息") : t("隐藏敏感信息")}
        </JoluButton>
        <JoluButton size="sm" variant="primary" disabled={disabled || addDisabled} onClick={onAdd}>
          <Plus aria-hidden className="text-jn-on-primary" />{t("添加账号")}
        </JoluButton>
      </div>
    </div>
  )
}

export function KindSegment({ kind, onChange }: { kind: "auth" | "api" | null; onChange: (next: "auth" | "api" | null) => void }) {
  const { t } = useI18n()
  const hoverGlide = useGlidePill({
    selector: "button",
    background: "color-mix(in oklab, var(--jn-surface) 65%, transparent)",
    skipActive: true,
  })
  return (
    <div ref={hoverGlide} role="group" aria-label={t("账号类型")} className="relative inline-flex h-9 items-center gap-0.5 rounded-full bg-jn-well p-1">
      {([
        [null, t("全部类型")],
        ["auth", t("官方订阅", undefined, "accounts")],
        ["api", t("第三方 API Key")],
      ] as const).map(([value, label]) => {
        const active = kind === value
        return (
          <button
            key={value ?? "all"}
            type="button"
            aria-pressed={active}
            onClick={() => onChange(value)}
            className={cn(
              "jn-interactive jn-no-press relative isolate inline-flex h-7 items-center rounded-full px-3 text-xs font-semibold outline-none",
              active ? "text-jn-text" : "text-jn-text-2 hover:text-jn-text",
            )}
          >
            {active && <SlideIndicator layoutId="accounts-kind-seg" radius={9999} className="-z-10 bg-jn-surface shadow-jn-surface" />}
            {label}
          </button>
        )
      })}
    </div>
  )
}

/** S-04 入池状态筛选栏（全部 / 已入池 / 未入池） */
export function PoolFilterSegment({
  value,
  inPool,
  outPool,
  onChange,
}: {
  value: PoolFilter
  inPool: number
  outPool: number
  onChange: (next: PoolFilter) => void
}) {
  const { t } = useI18n()
  return (
    <div role="group" aria-label={t("模型池状态")} className="relative inline-flex h-9 items-center gap-0.5 rounded-full bg-jn-well p-1">
      {([
        ["all", t("全部")],
        ["serving", t("已入池 {count}", { count: inPool })],
        ["unpooled", t("未入池 {count}", { count: outPool })],
      ] as const).map(([key, label]) => {
        const active = value === key
        return (
          <button
            key={key}
            type="button"
            aria-pressed={active}
            onClick={() => onChange(key)}
            className={cn(
              "jn-interactive jn-no-press relative isolate inline-flex h-7 items-center rounded-full px-2.5 text-xs font-semibold outline-none",
              active ? "text-jn-text" : "text-jn-text-2 hover:text-jn-text",
            )}
          >
            {active && <SlideIndicator layoutId="accounts-pool-seg" radius={9999} className="-z-10 bg-jn-surface shadow-jn-surface" />}
            {label}
          </button>
        )
      })}
    </div>
  )
}

export function ProviderFilter({ accounts, value, onChange }: { accounts: readonly Connection[]; value: ProviderId | null; onChange: (platform: ProviderId | null) => void }) {
  const { t } = useI18n()
  const count = (id: ProviderId) => accounts.filter((a) => connectionProviderId(a) === id).length
  const item = (key: string, label: string, selected: boolean, onSelect: () => void, platform?: ProviderId) => (
    <Menu.Item
      key={key}
      onSelect={onSelect}
      className={cn(
        "flex h-9 min-w-0 cursor-pointer select-none items-center gap-2 rounded-[10px] border px-2.5 text-xs outline-none",
        selected ? "border-jn-primary bg-jn-primary-wash font-semibold text-jn-primary-ink" : "border-jn-line text-jn-text data-[highlighted]:bg-jn-well",
      )}
    >
      <span aria-hidden className="grid size-4 shrink-0 place-items-center">{platform ? <PlatformLogo platform={platform} size={16} /> : <Blocks className="size-4" />}</span>
      <span className="min-w-0 truncate" title={label}>{label}</span>
    </Menu.Item>
  )
  return (
    <Menu.Root modal={false}>
      <Menu.Trigger
        className={cn(
          "jn-interactive flex h-9 items-center gap-1.5 rounded-full border px-3.5 text-xs font-semibold outline-none data-[state=open]:bg-jn-well",
          value !== null ? "border-jn-primary bg-jn-primary-soft text-jn-primary-ink" : "border-jn-line bg-jn-surface text-jn-text-2 hover:bg-jn-well hover:text-jn-text",
        )}
      >
        {value !== null
          ? <span aria-hidden className="grid size-4 shrink-0 place-items-center"><PlatformLogo platform={value} size={16} /></span>
          : <Blocks aria-hidden className="size-3.5 shrink-0 text-jn-text-3" />}
        {value !== null ? t(providerEntry(value).name) : t("全部供应商")}
        <ChevronDown aria-hidden className="jn-chevron size-3.5 text-jn-text-3" />
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content align="start" sideOffset={6} collisionPadding={12} style={{ maxHeight: "var(--radix-dropdown-menu-content-available-height)" }} className="jn-popover z-[140] grid w-[528px] max-w-[calc(100vw-24px)] grid-cols-3 gap-2 overflow-y-auto rounded-[18px] border border-jn-line bg-jn-surface p-3 shadow-jn-surface">
          {item("all", t("全部供应商 · {count}", { count: accounts.length }), value === null, () => onChange(null))}
          {PROVIDERS.map((entry) => item(entry.id, t("{name} · {count}", { name: t(entry.name), count: count(entry.id) }), value === entry.id, () => onChange(entry.id), entry.id))}
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  )
}

export function EmptyState({ title, desc, action }: { title: string; desc: string; action: ReactNode }) {
  return (
    <div className="flex flex-col items-start gap-3 rounded-jn-card border border-jn-line bg-jn-surface p-6 shadow-jn-surface">
      <span className="text-base font-semibold text-jn-text">{title}</span>
      <span className="text-xs text-jn-text-3">{desc}</span>
      <div className="flex gap-2.5">{action}</div>
    </div>
  )
}

