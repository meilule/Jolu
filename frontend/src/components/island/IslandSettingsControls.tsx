import { useEffect, useState, type ReactNode } from "react"
import { useI18n } from "@/i18n"
import { isTauri, type IslandLinkageDto } from "@/lib/api"
import type { BotExpr } from "@/lib/botExpression"
import { CAPSULE_PRESETS, type CapsulePresetId, type DetectedCapsulePreset } from "@/lib/islandPresets"
import { cn } from "@/lib/utils"
import { Icon, type IconName } from "@/icons"
import { Collapse, TactileButton } from "@/motion"
import { Button, Switch } from "@/ui"
import { Bot, type BotRing } from "./Bot"

const CAPSULE_CHIP_STYLE = {
  backgroundColor: "var(--pn-capsule-fill)",
  color: "var(--pn-capsule-text)",
} as const

/** 触控磁贴开关：用于 I-02 2×2 窗口行为、I-03 2×2 Bot 互动与预警双微卡 */
export function TactileToggleTile({
  icon,
  title,
  desc,
  checked,
  disabled = false,
  tag,
  compact = false,
  onChange,
}: {
  icon: IconName
  title: string
  desc: string
  checked: boolean
  disabled?: boolean
  tag?: string
  compact?: boolean
  onChange: (next: boolean) => void
}) {
  const { t } = useI18n()
  return (
    <TactileButton
      variant="tile"
      type="button"
      role="switch"
      aria-checked={checked}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cn(
        "jn-interactive flex h-full w-full min-w-0 flex-col justify-between gap-3 overflow-hidden whitespace-normal rounded-[18px] border text-left",
        compact ? "min-h-[94px] p-3.5" : "min-h-[116px] p-4",
        checked
          ? "border-[1.5px] border-jn-primary bg-jn-primary-wash"
          : "border-jn-line bg-jn-well hover:bg-jn-track/60",
        disabled && "pointer-events-none opacity-45",
      )}
    >
      <div className="flex w-full items-center gap-2">
        <span
          className={cn(
            "grid size-8 shrink-0 place-items-center rounded-[10px]",
            checked ? "bg-jn-primary-soft text-jn-primary-ink" : "bg-jn-surface text-jn-text-2",
          )}
        >
          <Icon name={icon} size="sm" />
        </span>
        {tag && (
          <span className="rounded-full border border-jn-mint-2 bg-jn-surface px-2 py-0.5 text-[10px] font-semibold text-jn-primary-ink">
            {tag}
          </span>
        )}
        <span className="flex-1" />
        <span
          className={cn(
            "inline-flex h-[22px] shrink-0 items-center rounded-full px-2.5 text-[10.5px] font-semibold",
            checked ? "bg-jn-primary text-jn-on-primary" : "bg-jn-track text-jn-text-2",
          )}
        >
          {checked ? t("已开启") : t("已关闭")}
        </span>
      </div>

      <div className="flex w-full min-w-0 flex-col gap-0.5">
        <span className={cn("text-[13.5px] font-bold leading-snug", checked ? "text-jn-primary-ink" : "text-jn-text")}>{title}</span>
        <span className={cn("whitespace-normal break-words text-[11.5px] leading-snug", checked ? "text-jn-text-2" : "text-jn-text-3")}>{desc}</span>
      </div>
    </TactileButton>
  )
}

/** 圆润胶囊滑槽透明度调节器（I-02 / I-04） */
export function SculptedOpacitySlider({
  value,
  disabled,
  caption,
  onCommit,
}: {
  value: number
  disabled: boolean
  caption?: string
  onCommit: (next: number) => void
}) {
  const { t } = useI18n()
  const clamped = Math.max(60, Math.min(100, Math.round(value)))
  const [draft, setDraft] = useState(clamped)
  useEffect(() => {
    setDraft(clamped)
  }, [clamped])
  const ratio = ((draft - 60) / 40) * 100
  const commit = (next: number) => {
    if (next !== clamped) onCommit(next)
  }

  return (
    <div className={cn("flex flex-col gap-2.5", disabled && "pointer-events-none opacity-45")}>
      <div className="flex items-center justify-between gap-2">
        <span className="text-[12.5px] font-semibold text-jn-text-2">
          {caption ?? t("不透明度（仅作用于灵动岛，右键菜单保持清晰）")}
        </span>
        <span className="tnum font-mono text-[15px] font-bold text-jn-primary-ink">{draft}%</span>
      </div>

      <div className="relative flex h-6 w-full items-center">
        <span aria-hidden className="block h-2.5 w-full overflow-hidden rounded-full bg-jn-track">
          <span className="block h-full rounded-full bg-jn-primary" style={{ width: `${ratio}%` }} />
        </span>
        <span
          aria-hidden
          className="pointer-events-none absolute top-1/2 size-5 -translate-x-1/2 -translate-y-1/2 rounded-full border-[3px] border-jn-primary bg-jn-surface shadow-sm"
          style={{ left: `${ratio}%` }}
        />
        <input
          type="range"
          min={60}
          max={100}
          step={2}
          disabled={disabled}
          aria-label={t("不透明度")}
          value={draft}
          onChange={(e) => setDraft(Number(e.target.value))}
          onPointerUp={() => commit(draft)}
          onKeyUp={() => commit(draft)}
          onBlur={() => commit(draft)}
          className="absolute inset-0 h-full w-full cursor-pointer opacity-0"
        />
      </div>

      <div className="flex items-center justify-between text-[11px] text-jn-text-3">
        <span>{t("60% 通透")}</span>
        <span>{t("80% 柔和")}</span>
        <span>{t("100% 实色")}</span>
      </div>
    </div>
  )
}

/** I-02 三枚带微缩胶囊轮廓的一键风格预设卡 */
export function CapsulePresetCards({
  activeId,
  disabled,
  onSelect,
}: {
  activeId: DetectedCapsulePreset
  disabled: boolean
  onSelect: (id: CapsulePresetId) => void
}) {
  const { t } = useI18n()
  return (
    <div role="radiogroup" aria-label={t("胶囊快捷风格预设")} className="grid grid-cols-1 gap-3.5 @[700px]:grid-cols-3">
      {CAPSULE_PRESETS.map((preset) => {
        const active = activeId === preset.id
        return (
          <TactileButton
            key={preset.id}
            variant="tile"
            type="button"
            role="radio"
            aria-checked={active}
            disabled={disabled}
            onClick={() => onSelect(preset.id)}
            className={cn(
              "jn-interactive flex min-w-0 flex-col gap-2.5 overflow-hidden whitespace-normal rounded-[22px] border px-[18px] py-4 text-left",
              active
                ? "border-[1.5px] border-jn-primary bg-jn-primary-wash shadow-jn-surface"
                : "border-jn-line bg-jn-surface hover:bg-jn-well/60",
            )}
          >
            <div className="flex w-full items-center gap-2">
              <span
                style={CAPSULE_CHIP_STYLE}
                aria-hidden
                className="inline-flex h-[22px] items-center gap-1.5 rounded-full pl-1 pr-2"
              >
                <i className="size-3 rounded-full border-2 border-jn-primary" />
                <i className="h-1 rounded-full bg-white/25" style={{ width: `${preset.barWidth}px` }} />
              </span>
              {preset.showBubble && (
                <span
                  style={CAPSULE_CHIP_STYLE}
                  aria-hidden
                  className="grid size-[18px] place-items-center rounded-full"
                >
                  <i className="size-1.5 rounded-full bg-jn-warning" />
                </span>
              )}
              <span className="flex-1" />
              <span
                aria-hidden
                className={cn(
                  "grid size-5 shrink-0 place-items-center rounded-full border",
                  active
                    ? "border-jn-primary bg-jn-primary text-jn-on-primary"
                    : "border-jn-line bg-jn-well text-transparent",
                )}
              >
                <Icon name="check" size="xs" />
              </span>
            </div>

            <div className="flex items-center gap-2">
              <span className={cn("text-[14.5px] font-bold", active ? "text-jn-primary-ink" : "text-jn-text")}>
                {t(preset.title)}
              </span>
              <span
                className={cn(
                  "rounded-full px-2 py-0.5 text-[10.5px] font-semibold",
                  active ? "bg-jn-primary-soft text-jn-primary-ink" : "bg-jn-well text-jn-text-3",
                )}
              >
                {t(preset.badge)}
              </span>
            </div>

            <p className={cn("whitespace-normal break-words text-xs leading-relaxed", active ? "text-jn-primary-ink" : "text-jn-text-3")}>
              {t(preset.desc)}
            </p>
          </TactileButton>
        )
      })}
    </div>
  )
}

/** I-03 右卡底栏：Bot 四态表情速览条 */
export function BotExpressionStrip() {
  const { t } = useI18n()
  const states: { label: string; expr: BotExpr; ring: BotRing }[] = [
    { label: t("待机"), expr: "idle", ring: { p: 32, geometry: "arc", color: "var(--pn-capsule-blue)" } },
    { label: t("写入"), expr: "work", ring: { p: 46, geometry: "arc", color: "var(--pn-capsule-green)" } },
    { label: t("预警"), expr: "worry", ring: { p: 84, geometry: "arc", color: "var(--pn-capsule-orange)", warn: true } },
    { label: t("被戳"), expr: "drag", ring: { p: 60, geometry: "arc", color: "var(--pn-capsule-green)" } },
  ]

  return (
    <div className="flex flex-wrap items-center gap-2.5 rounded-2xl bg-jn-well px-3.5 py-2.5">
      <span className="shrink-0 text-[11.5px] font-semibold text-jn-text-3">{t("表情图鉴")}</span>
      <div className="grid flex-1 grid-cols-4 gap-2">
        {states.map((st) => (
          <span key={st.expr} className="flex items-center justify-center gap-1.5">
            <span
              style={CAPSULE_CHIP_STYLE}
              className="grid size-7 shrink-0 place-items-center rounded-full border border-white/10"
            >
              <Bot size={24} ringWidth={2} ringGap={1} rings={[st.ring]} expr={st.expr} reduced />
            </span>
            <span className="text-[11.5px] font-semibold text-jn-text-2">{st.label}</span>
          </span>
        ))}
      </div>
    </div>
  )
}

/** 紧凑圆角设置行（用于 I-03 路由三项 & 智能联动三项） */
export function CompactSwitchRow({
  icon,
  title,
  desc,
  checked,
  disabled,
  onChange,
}: {
  icon?: IconName
  title: string
  desc: string
  checked: boolean
  disabled: boolean
  onChange: (next: boolean) => void
}) {
  return (
    <div className="flex items-center gap-3 rounded-2xl bg-jn-well px-3.5 py-3">
      {icon && (
        <span className="grid size-[30px] shrink-0 place-items-center rounded-[9px] bg-jn-surface text-jn-primary">
          <Icon name={icon} size="sm" />
        </span>
      )}
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="text-[13px] font-semibold text-jn-text">{title}</span>
        <span className="text-[11.5px] leading-snug text-jn-text-3">{desc}</span>
      </div>
      <div className="shrink-0">
        <Switch checked={checked} disabled={disabled} label={title} onChange={onChange} />
      </div>
    </div>
  )
}

/** 智能跟随与联动（高频 3 项 + 默认折叠的高级与多岛判定 3 项） */
export function SmartFollowBody({
  linkage,
  disabled,
  ignoredCount,
  onClearIgnored,
  onPatch,
  footer,
}: {
  linkage: IslandLinkageDto
  disabled: boolean
  ignoredCount: number
  onClearIgnored: () => void
  onPatch: (patch: Partial<IslandLinkageDto>) => void
  footer?: ReactNode
}) {
  const { t } = useI18n()
  const [advancedOpen, setAdvancedOpen] = useState(false)

  return (
    <div className="flex flex-1 flex-col gap-2.5">
      <CompactSwitchRow
        title={t("智能跟随活跃 Agent 与账号")}
        desc={t("本体自动跟随正在写入的工具与本机外部切换的账号；遇未收录 Key 自动隐藏旧额度防误导")}
        checked={Boolean(linkage.follow_active)}
        disabled={disabled}
        onChange={(on) => onPatch({ follow_active: on })}
      />

      {ignoredCount > 0 && (
        <div className="flex items-center gap-3 rounded-2xl border border-jn-line bg-jn-surface px-3.5 py-2.5">
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            <span className="text-xs font-semibold text-jn-text">{t("已忽略 {count} 个未收录凭证", { count: ignoredCount })}</span>
            <span className="text-[11px] text-jn-text-3">{t("灵动岛不再弹出收录提示；更换新凭证后会自动重新提醒")}</span>
          </div>
          <Button kind="ghost" size="sm" onClick={onClearIgnored}>
            {t("恢复提醒")}
          </Button>
        </div>
      )}

      <CompactSwitchRow
        title={t("后台等待确认提醒（Claude Hooks / Codex Notify）")}
        desc={t("默认关闭；开启后在后台终端等待权限确认时置顶提醒，关闭或卸载时零残留还原")}
        checked={Boolean(linkage.agent_hooks)}
        disabled={disabled || !isTauri}
        onChange={(on) => onPatch({ agent_hooks: on })}
      />

      <CompactSwitchRow
        title={t("跟随主窗口")}
        desc={t("主窗口在查看某个连接的用量、账号或会话时，本体岛临时同步显示它；分身不跟随")}
        checked={Boolean(linkage.follow_main)}
        disabled={disabled}
        onChange={(on) => onPatch({ follow_main: on })}
      />

      {/* 低频 3 项折叠手风琴 */}
      <div className="flex flex-col rounded-2xl border border-jn-line bg-jn-surface">
        <button
          type="button"
          aria-expanded={advancedOpen}
          onClick={() => setAdvancedOpen((open) => !open)}
          className="jn-interactive flex h-11 w-full cursor-pointer items-center gap-2 px-3.5 text-left"
        >
          <Icon name="sliders" size="sm" className="text-jn-text-3" />
          <span className="min-w-0 flex-1 truncate text-xs font-medium text-jn-text-2">
            {t("高级与多岛判定（自动选主 · 流量去向 · 严格模式）")}
          </span>
          <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-jn-well px-2.5 py-0.5 text-[11px] font-semibold text-jn-text-2">
            {advancedOpen ? t("收起") : t("展开 3 项")}
            <Icon name={advancedOpen ? "collapse" : "expand"} size="xs" />
          </span>
        </button>

        <Collapse open={advancedOpen}>
          <div className="flex flex-col gap-2 border-t border-jn-line p-3">
            <CompactSwitchRow
              title={t("按最近活跃自动选主")}
              desc={t("分身比本体明显更活跃（领先 1 分钟以上且 2 分钟内有请求）时自动与本体互换")}
              checked={Boolean(linkage.auto_focus)}
              disabled={disabled}
              onChange={(on) => onPatch({ auto_focus: on })}
            />
            <CompactSwitchRow
              title={t("同分组的岛显示流量去向")}
              desc={t("一个岛预警时，另一个同分组岛显示它接住了多少请求")}
              checked={Boolean(linkage.peer_flow)}
              disabled={disabled}
              onChange={(on) => onPatch({ peer_flow: on })}
            />
            <CompactSwitchRow
              title={t("严格模式")}
              desc={t("「正在写」只认运行中的会话或网关在途；只有最近写入记录时显示「不知道」")}
              checked={Boolean(linkage.strict_writing)}
              disabled={disabled}
              onChange={(on) => onPatch({ strict_writing: on })}
            />
          </div>
        </Collapse>
      </div>

      {footer && <div className="mt-auto pt-1">{footer}</div>}
    </div>
  )
}
