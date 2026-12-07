import { i18nKey, useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import { Icon, type IconName } from "@/icons"
import { m, Presence, SPRING } from "@/motion"
import { CONTENT_SWAP } from "./demoShared"

/** 迷你桌面教程专用的拟真虚拟光标（带按压涟漪与手势说明泡） */
export function DemoCursor({
  show,
  x,
  y,
  pressing = false,
  rippleKey = 0,
  label,
  reduced,
}: {
  show: boolean
  x: number
  y: number
  pressing?: boolean
  rippleKey?: number
  label?: string
  reduced: boolean
}) {
  return (
    <Presence initial={false}>
      {show && (
        <m.div
          key="demo-cursor"
          aria-hidden
          initial={reduced ? false : { opacity: 0, scale: 0.7, x, y }}
          animate={{ opacity: 1, scale: 1, x, y }}
          exit={reduced ? undefined : { opacity: 0, scale: 0.7 }}
          transition={SPRING.liquidSettle}
          className="pointer-events-none absolute left-1/2 top-1/2 z-40"
        >
          {/* 点击 / 长按扩散涟漪 */}
          <Presence initial={false}>
            {(pressing || rippleKey > 0) && !reduced && (
              <m.span
                key={`ripple-${rippleKey}-${pressing ? "hold" : "tap"}`}
                initial={{ scale: 0.35, opacity: 0.9 }}
                animate={{ scale: 1.9, opacity: 0 }}
                transition={{
                  duration: pressing ? 0.9 : 0.65,
                  repeat: pressing ? Infinity : 0,
                  ease: "easeOut",
                }}
                className="absolute -left-3 -top-3 size-6 rounded-full border-2 border-jn-primary bg-jn-primary/20"
              />
            )}
          </Presence>

          {/* 精致矢量指针本体（带标准尾柄与高对比白边） */}
          <m.svg
            width="22"
            height="22"
            viewBox="0 0 24 24"
            fill="none"
            animate={{ scale: pressing ? 0.88 : 1 }}
            transition={SPRING.tactile}
            className="drop-shadow-[0_3px_6px_rgba(0,0,0,0.34)]"
          >
            <path
              d="M4.5 3.2L18.4 13.6C19.1 14.1 18.8 15.2 17.9 15.3L12.7 15.9L15.1 20.5C15.4 21.1 15.1 21.8 14.5 22.1L13.1 22.7C12.5 23 11.8 22.7 11.5 22.1L9.2 17.4L5.6 20.5C4.9 21.1 3.8 20.6 3.8 19.7V4.1C3.8 3.3 4.0 2.8 4.5 3.2Z"
              fill="var(--pn-capsule-fill)"
              stroke="var(--pn-capsule-text)"
              strokeWidth="1.75"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </m.svg>

          {/* 指针旁的手势微标签 */}
          {label && (
            <m.span
              key={label}
              initial={reduced ? false : { opacity: 0, y: 4, scale: 0.92 }}
              animate={{ opacity: 1, y: 0, scale: 1 }}
              transition={CONTENT_SWAP}
              className="absolute left-5 top-3 inline-flex h-5 items-center whitespace-nowrap rounded-full border border-jn-primary/45 bg-jn-surface/95 px-2 text-[10px] font-semibold text-jn-primary-ink shadow-sm backdrop-blur-xs"
            >
              {label}
            </m.span>
          )}
        </m.div>
      )}
    </Presence>
  )
}

/** 轻量彩带粒子群 */
export function ConfettiBurst({ show, reduced }: { show: boolean; reduced: boolean }) {
  return (
    <Presence initial={false}>
      {show && !reduced && (
        <m.div
          key="confetti-burst"
          aria-hidden
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          className="pointer-events-none absolute -top-6 left-1/2 z-30 -translate-x-1/2"
        >
          {[
            { dx: -44, dy: -18, cls: "bg-jn-primary", rot: -35, delay: 0 },
            { dx: -24, dy: -28, cls: "bg-jn-warning", rot: 22, delay: 0.05 },
            { dx: -6, dy: -22, cls: "bg-jn-info", rot: -18, delay: 0.1 },
            { dx: 14, dy: -30, cls: "bg-jn-primary", rot: 40, delay: 0.04 },
            { dx: 34, dy: -20, cls: "bg-jn-warning", rot: -28, delay: 0.08 },
            { dx: 52, dy: -12, cls: "bg-jn-info", rot: 16, delay: 0.12 },
          ].map((p, idx) => (
            <m.span
              key={idx}
              initial={{ x: 0, y: 12, scale: 0.4, opacity: 0, rotate: 0 }}
              animate={{
                x: [0, p.dx],
                y: [10, p.dy, p.dy + 16],
                scale: [0.5, 1.15, 0.85],
                opacity: [0, 1, 0.25],
                rotate: [0, p.rot * 2],
              }}
              transition={{
                duration: 1.5,
                delay: p.delay,
                repeat: Infinity,
                repeatDelay: 0.35,
                ease: "easeOut",
              }}
              className={cn("absolute h-2 w-1.5 rounded-xs", p.cls)}
            />
          ))}
        </m.div>
      )}
    </Presence>
  )
}

/** 360° 迷你三盘环形轮盘（真实还原 6 枚 1:1 圆形图标按钮沿圆周排布） */
const MINI_WHEEL_SLOTS: readonly { id: string; icon: IconName; label: string; angleDeg: number }[] = [
  { id: "checkin", icon: "navCheckin", label: i18nKey("一键签到"), angleDeg: -90 },
  { id: "refresh", icon: "refresh", label: i18nKey("刷新额度"), angleDeg: -30 },
  { id: "relay", icon: "navGateway", label: i18nKey("模型中转"), angleDeg: 30 },
  { id: "recall", icon: "dock", label: i18nKey("召回主岛"), angleDeg: 90 },
  { id: "auto", icon: "navAutomation", label: i18nKey("建自动化"), angleDeg: 150 },
  { id: "session", icon: "navSessions", label: i18nKey("打开会话"), angleDeg: 210 },
]

export function MiniOrbWheelPreview({
  open,
  activeSlotIndex,
  deckLabel,
  reduced,
}: {
  open: boolean
  activeSlotIndex: number
  deckLabel: string
  reduced: boolean
}) {
  const { t } = useI18n()
  const radius = 67
  return (
    <Presence initial={false}>
      {open && (
        <m.div
          key="mini-orb-wheel"
          aria-hidden
          initial={reduced ? false : { opacity: 0, scale: 0.6 }}
          animate={{ opacity: 1, scale: 1 }}
          exit={reduced ? undefined : { opacity: 0, scale: 0.6 }}
          transition={SPRING.island}
          className="pointer-events-none absolute left-1/2 top-1/2 z-10 size-[186px] -translate-x-1/2 -translate-y-1/2"
        >
          {/* 环形底盘光环 */}
          <div
            style={{
              backgroundColor: "color-mix(in srgb, var(--pn-capsule-fill) 88%, transparent)",
              borderColor: "var(--pn-capsule-rim-top)",
            }}
            className="absolute inset-0 rounded-full border shadow-[0_12px_28px_rgba(0,0,0,0.34)] backdrop-blur-md"
          />

          {/* 6 枚 1:1 清晰圆形图标槽位 */}
          {MINI_WHEEL_SLOTS.map((slot, idx) => {
            const rad = (slot.angleDeg * Math.PI) / 180
            const cx = Math.round(Math.cos(rad) * radius)
            const cy = Math.round(Math.sin(rad) * radius)
            const highlighted = idx === activeSlotIndex
            return (
              <m.div
                key={slot.id}
                initial={reduced ? false : { scale: 0.5, opacity: 0 }}
                animate={{
                  scale: highlighted ? 1.08 : 1,
                  opacity: 1,
                }}
                transition={SPRING.tactile}
                style={{
                  left: `calc(50% + ${cx}px - 19px)`,
                  top: `calc(50% + ${cy}px - 19px)`,
                }}
                className={cn(
                  "absolute grid size-[38px] place-items-center rounded-full border transition-colors",
                  highlighted
                    ? "border-jn-primary bg-jn-primary text-jn-on-primary shadow-[0_0_14px_var(--jn-glow)]"
                    : "border-white/15 bg-white/[0.11] text-white shadow-[inset_0_1px_0_rgba(255,255,255,0.18)]",
                )}
              >
                <Icon name={slot.icon} size="sm" />
              </m.div>
            )
          })}

          {/* 顶部盘位徽章 + 选中槽位名称 */}
          <div className="absolute -top-7 left-1/2 flex -translate-x-1/2 items-center gap-1.5 whitespace-nowrap">
            <span className="inline-flex h-5 items-center gap-1 rounded-full border border-jn-primary/45 bg-jn-surface/95 px-2 text-[10px] font-semibold text-jn-primary-ink shadow-sm">
              <span className="size-1.5 rounded-full bg-jn-primary" />
              {deckLabel}
            </span>
            {activeSlotIndex >= 0 && MINI_WHEEL_SLOTS[activeSlotIndex] && (
              <span className="inline-flex h-5 items-center rounded-full bg-jn-primary px-2 text-[10px] font-semibold text-jn-on-primary shadow-sm">
                {t(MINI_WHEEL_SLOTS[activeSlotIndex].label)}
              </span>
            )}
          </div>
        </m.div>
      )}
    </Presence>
  )
}
