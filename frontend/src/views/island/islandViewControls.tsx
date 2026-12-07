import { useId } from "react"
import { useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import { SlideIndicator, useGlidePill } from "@/motion"
import type { SelectOption } from "@/ui"

const WARN_PERCENT_VALUES = [70, 75, 80, 85, 90] as const
const REFRESH_MINUTE_VALUES = [1, 5, 15, 30] as const

export function useWarnOptions(): SelectOption[] {
  const { t } = useI18n()
  return WARN_PERCENT_VALUES.map((pct) => ({
    value: String(pct),
    label: t("预警 {percent}%", { percent: pct }),
  }))
}

export function useRefreshOptions(): SelectOption[] {
  const { t } = useI18n()
  return REFRESH_MINUTE_VALUES.map((n) => ({
    value: String(n),
    label: t("{n} 分钟", { n }),
  }))
}

/** 经典卡片百分比分段选择（统一 SlideIndicator 弹簧滑块 + useGlidePill 悬停跟随） */
export function ScaleSegmentedBar({
  ariaLabel,
  values,
  value,
  disabled,
  onChange,
}: {
  ariaLabel: string
  values: readonly number[]
  value: number
  disabled: boolean
  onChange: (next: number) => void
}) {
  const groupId = useId()
  const hoverGlide = useGlidePill({ selector: "button", background: "var(--jn-well)", skipActive: true })
  return (
    <div
      ref={hoverGlide}
      role="group"
      aria-label={ariaLabel}
      className="relative grid grid-cols-3 gap-1 rounded-xl bg-jn-surface p-1"
    >
      {values.map((val) => {
        const on = value === val
        return (
          <button
            key={val}
            type="button"
            aria-pressed={on}
            disabled={disabled}
            onClick={() => onChange(val)}
            className={cn(
              "jn-interactive jn-no-press tnum relative isolate h-7 cursor-pointer rounded-lg font-mono text-[11.5px] font-semibold",
              on ? "text-jn-on-primary" : "text-jn-text-2 hover:text-jn-text",
            )}
          >
            {on && <SlideIndicator layoutId={`island-scale-${groupId}`} radius={8} className="-z-10 bg-jn-primary" />}
            {val}%
          </button>
        )
      })}
    </div>
  )
}
