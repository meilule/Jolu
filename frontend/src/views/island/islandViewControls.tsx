import { useId } from "react"
import { cn } from "@/lib/utils"
import { SlideIndicator, useGlidePill } from "@/motion"
import type { SelectOption } from "@/ui"

export const WARN_OPTIONS: SelectOption[] = [
  { value: "70", label: "预警 70%" },
  { value: "75", label: "预警 75%" },
  { value: "80", label: "预警 80%" },
  { value: "85", label: "预警 85%" },
  { value: "90", label: "预警 90%" },
]

export const REFRESH_OPTIONS: SelectOption[] = [1, 5, 15, 30].map((n) => ({
  value: String(n),
  label: `${n} 分钟`,
}))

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
