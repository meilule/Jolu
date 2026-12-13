import ccSwitchLogo from "@/assets/platforms/cc-switch.png"
import magpieLogo from "@/assets/platforms/magpie.png"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { useI18n } from "@/i18n"
import { Icon } from "@/icons"
import { cn } from "@/lib/utils"
import { Checkbox, Count, Tag } from "@/ui"
import {
  SOURCE_PATHS,
  draftOriginSubTag,
  draftSubtitle,
  groupLocationHint,
  isLocalClientLink,
  isSubscriptionHandover,
  partitionGroupDrafts,
  protocolLabel,
  sourceLabel,
  type ImportDraft,
  type ImportGroup,
  type ImportSkipped
} from "./importDrafts"

export function ImportSourceIcon({ source, size = 16, className }: { source: string; size?: number; className?: string }) {
  if (source === "magpie") {
    return (
      <img
        src={magpieLogo}
        width={size}
        height={size}
        alt=""
        aria-hidden
        draggable={false}
        className={cn("shrink-0 rounded-[4px] object-contain", className)}
      />
    )
  }
  if (source === "cc-switch") {
    return (
      <img
        src={ccSwitchLogo}
        width={size}
        height={size}
        alt=""
        aria-hidden
        draggable={false}
        className={cn("shrink-0 object-contain", className)}
      />
    )
  }
  if (source === "claude-code") {
    return <PlatformLogo platform="claude" size={size} className={className} />
  }
  if (source === "codex") {
    return <PlatformLogo platform="codex" size={size} className={className} />
  }
  return <Icon name="layers" size={size <= 14 ? "xs" : "sm"} className={className} />
}

export function SourceSectionCard({
  group,
  selected,
  busy,
  onToggleOne,
  onToggleGroup,
}: {
  group: ImportGroup
  selected: ReadonlySet<string>
  busy: boolean
  onToggleOne: (reference: string) => void
  onToggleGroup: (checked: boolean) => void
}) {
  const { t } = useI18n()
  const { api: apiDrafts, subscription: subDrafts } = partitionGroupDrafts(group.drafts)
  const hasBothKinds = apiDrafts.length > 0 && subDrafts.length > 0
  const selectedCount = group.drafts.reduce((n, d) => n + (selected.has(d.reference) ? 1 : 0), 0)
  const allChecked = group.drafts.length > 0 && selectedCount === group.drafts.length
  const indeterminate = selectedCount > 0 && selectedCount < group.drafts.length

  return (
    <section
      aria-label={t("来自 {label}", { label: group.label })}
      className="flex flex-col overflow-hidden rounded-[18px] border border-jn-line bg-jn-surface"
    >
      {/* 来源分组头：用品牌图标一眼区分 Magpie / CC Switch / Claude Code / Codex，并支持按来源一键全选 */}
      <header className="flex items-center gap-2.5 border-b border-jn-line bg-jn-well/65 px-3.5 py-2.5">
        <Checkbox
          checked={allChecked}
          indeterminate={indeterminate}
          disabled={busy}
          aria-label={t("全选 {label} 的条目", { label: group.label })}
          onChange={onToggleGroup}
        />
        {group.source === "magpie" ? (
          <span className="inline-flex size-6 shrink-0 items-center justify-center overflow-hidden rounded-[7px] shadow-jn-surface">
            <ImportSourceIcon source="magpie" size={24} className="rounded-none" />
          </span>
        ) : (
          <span className="inline-flex size-6 shrink-0 items-center justify-center rounded-[7px] bg-jn-surface text-jn-text-2 shadow-jn-surface">
            <ImportSourceIcon source={group.source} size={16} />
          </span>
        )}
        <div className="flex min-w-0 flex-1 items-baseline gap-2">
          <span className="shrink-0 text-[13px] font-bold text-jn-text">{group.label}</span>
          <span className="truncate font-mono text-[11px] text-jn-text-3">{groupLocationHint(group)}</span>
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {selectedCount > 0 && <Count tone="primary">{t("已选 {count}", { count: selectedCount })}</Count>}
          <Count>{t("{count} 条", { count: group.drafts.length })}</Count>
        </div>
      </header>

      <div className="flex flex-col gap-2.5 p-2.5">
        {apiDrafts.length > 0 && (
          <div className="flex flex-col gap-1.5">
            {hasBothKinds && (
              <div className="flex items-center justify-between px-1.5 pt-0.5 text-[11px] font-semibold text-jn-text-3">
                <span>{t("API 密钥 / 中转站")}</span>
                <span className="tnum font-mono">{apiDrafts.length}</span>
              </div>
            )}
            {apiDrafts.map((draft) => (
              <DraftRow
                key={draft.reference}
                draft={draft}
                checked={selected.has(draft.reference)}
                busy={busy}
                onToggle={() => onToggleOne(draft.reference)}
              />
            ))}
          </div>
        )}

        {subDrafts.length > 0 && (
          <div className="flex flex-col gap-1.5">
            {hasBothKinds && (
              <div className="flex items-center justify-between border-t border-jn-line/70 px-1.5 pt-2 text-[11px] font-semibold text-jn-text-3">
                <span>{t("订阅与插件账号")}</span>
                <span className="tnum font-mono">{subDrafts.length}</span>
              </div>
            )}
            {subDrafts.map((draft) => (
              <DraftRow
                key={draft.reference}
                draft={draft}
                checked={selected.has(draft.reference)}
                busy={busy}
                onToggle={() => onToggleOne(draft.reference)}
              />
            ))}
          </div>
        )}
      </div>
    </section>
  )
}

export function DraftRow({
  draft,
  checked,
  busy,
  onToggle,
}: {
  draft: ImportDraft
  checked: boolean
  busy: boolean
  onToggle: () => void
}) {
  const { t } = useI18n()
  const subTag = draftOriginSubTag(draft)
  const handover = isSubscriptionHandover(draft)
  const localLink = isLocalClientLink(draft)

  return (
    <div
      onClick={() => { if (!busy) onToggle() }}
      className={cn(
        "jn-interactive flex cursor-pointer items-center gap-3 rounded-[12px] px-3 py-2",
        checked ? "bg-jn-primary-wash" : "bg-jn-well/70 hover:bg-jn-track/60",
        draft.alreadyExists && !checked && "opacity-75",
        busy && "pointer-events-none opacity-60",
      )}
    >
      <span onClick={(e) => e.stopPropagation()}>
        <Checkbox
          checked={checked}
          disabled={busy}
          aria-label={t("导入 {name}", { name: draft.name })}
          onChange={onToggle}
        />
      </span>
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="flex min-w-0 flex-wrap items-center gap-1.5">
          <span className="truncate text-[13px] font-semibold text-jn-text">{draft.name}</span>
          {subTag && <Tag>{subTag}</Tag>}
          {handover ? (
            <span className="inline-flex h-5 shrink-0 items-center rounded-[6px] bg-jn-warning-soft px-1.5 text-[10px] font-semibold text-jn-warning whitespace-nowrap">
              {t("订阅接管")}
            </span>
          ) : localLink ? (
            <span className="inline-flex h-5 shrink-0 items-center rounded-[6px] bg-jn-info-soft px-1.5 text-[10px] font-semibold text-jn-info whitespace-nowrap">
              {t("本机关联")}
            </span>
          ) : (
            <Tag>{protocolLabel(draft.protocol)}</Tag>
          )}
          {!handover && !localLink && draft.platform === "zcode" && <Tag>Coding Plan</Tag>}
          {draft.alreadyExists && <Tag>{t("已存在")}</Tag>}
        </span>
        <span className="truncate font-mono text-[11.5px] text-jn-text-3">
          {draftSubtitle(draft)}
        </span>
      </span>
      <span className="shrink-0 font-mono text-[11.5px] font-medium text-jn-text-2">{draft.keyMasked}</span>
    </div>
  )
}

export function SkippedNotice({
  items,
  scopeSource,
}: {
  items: readonly ImportSkipped[]
  scopeSource: string | null
}) {
  const { t } = useI18n()
  const scopeLabel = scopeSource ? sourceLabel(scopeSource) : ""
  return (
    <details className="rounded-[14px] border border-jn-line bg-jn-well/70 px-3.5 py-2.5 text-[11.5px] text-jn-text-2">
      <summary className="cursor-pointer select-none font-medium text-jn-text">
        {scopeLabel
          ? t("另有 {count} 项 {scope} 暂不支持直接迁移（点击查看）", { count: items.length, scope: scopeLabel })
          : t("另有 {count} 项暂不支持直接迁移（点击查看）", { count: items.length })}
      </summary>
      <ul className="mt-2 flex flex-col gap-1.5 border-t border-jn-line pt-2">
        {items.map((item, index) => (
          <li key={`${item.source}-${item.name}-${index}`} className="flex flex-col gap-0.5">
            <span className="flex flex-wrap items-center gap-1.5 font-medium text-jn-text">
              <span>{item.name}</span>
              {!scopeSource && (
                <Tag className="gap-1">
                  <ImportSourceIcon source={item.source} size={11} />
                  <span>{sourceLabel(item.source)}</span>
                </Tag>
              )}
            </span>
            <span className="text-jn-text-3">{item.reason}</span>
          </li>
        ))}
      </ul>
    </details>
  )
}

export function UnavailableSourcesNotice({ groups }: { groups: readonly ImportGroup[] }) {
  const { t } = useI18n()
  return (
    <details className="rounded-[14px] border border-jn-line/80 bg-jn-well/50 px-3.5 py-2 text-[11.5px] text-jn-text-3">
      <summary className="cursor-pointer select-none">
        {t("未检出可导入项：{sources}（查看原因）", { sources: groups.map((g) => g.label).join(t("、")) })}
      </summary>
      <ul className="mt-2 flex flex-col gap-1.5 border-t border-jn-line/80 pt-2">
        {groups.map((group) => (
          <li key={group.source} className="flex flex-col gap-0.5">
            <span className="inline-flex items-center gap-1.5 font-medium text-jn-text-2">
              <ImportSourceIcon source={group.source} size={13} />
              <span>{group.label}</span>
            </span>
            {group.errors.map((err, i) => (
              <span key={i} className="text-jn-text-3">{err}</span>
            ))}
          </li>
        ))}
      </ul>
    </details>
  )
}

export function EmptyGuidance({ unavailable }: { unavailable: readonly ImportGroup[] }) {
  const { t } = useI18n()
  return (
    <div className="flex flex-col gap-2.5 rounded-[16px] bg-jn-well p-4 text-xs">
      <span className="font-semibold text-jn-text">{t("没有找到可导入的上游")}</span>
      <span className="text-jn-text-3">{t("会读取以下本机配置里的地址与密钥，只读原文：")}</span>
      <ul className="flex flex-col gap-1.5 pt-1">
        {SOURCE_PATHS.map((item) => (
          <li key={item.source} className="flex items-center gap-2 text-[11.5px]">
            <Tag className="gap-1">
              <ImportSourceIcon source={item.source} size={12} />
              <span>{item.label}</span>
            </Tag>
            <code className="truncate font-mono text-jn-text-2">{t(item.path)}</code>
          </li>
        ))}
      </ul>
      {unavailable.length > 0 && (
        <div className="flex flex-col gap-1 border-t border-jn-line pt-2 text-[11.5px]">
          {unavailable.map((group) => (
            <div key={group.source} className="flex items-baseline gap-2">
              <span className="shrink-0 font-medium text-jn-text-2">{group.label}：</span>
              <span className="text-jn-text-3">{group.errors.join("；")}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}
