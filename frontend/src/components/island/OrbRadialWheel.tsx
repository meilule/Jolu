import { useEffect } from "react"
import { useI18n } from "@/i18n"
import { Presence, m, SPRING } from "@/motion"
import { Icon } from "@/icons"
import { cn } from "@/lib/utils"
import {
  ORB_CENTER,
  ORB_STAGE_SIZE,
  WHEEL_RING_RADIUS,
  radialSlotPosition,
  type OrbSkillId,
  type OrbWheelDeck,
} from "@/lib/botOrbWheel"

const ACTIVE_CIRCLE_FILL: Record<NonNullable<OrbWheelDeck["slots"][number]["accent"]>, string> = {
  primary: "bg-[#129E63] text-white shadow-[0_0_16px_rgba(18,158,99,0.42)]",
  info: "bg-[#2295C9] text-white shadow-[0_0_16px_rgba(34,149,201,0.4)]",
  warn: "bg-[#D98B24] text-white shadow-[0_0_16px_rgba(217,139,36,0.38)]",
  purple: "bg-[#8862D6] text-white shadow-[0_0_16px_rgba(136,98,214,0.4)]",
}

export interface OrbRadialWheelProps {
  open: boolean
  holding: boolean
  decks: OrbWheelDeck[]
  deckIndex: number
  activeId: OrbSkillId | null
  reduced?: boolean
  onDeckChange: (index: number) => void
  onHoverId: (id: OrbSkillId | null) => void
  onSelect: (id: OrbSkillId) => void
  onClose: () => void
}

/**
 * 独立 Bot 圆球 360° 环形技能轮盘（严格对齐画板 I-26 与圆形参考图）：
 * - 286×286 深炭色正圆盘 + 中心暗色内环围住 Bot；
 * - 6 个槽位全部为无方框的「44×44 纯圆形图标按钮 + 下方极简文字」，无矩形卡片感；
 * - 支持盲操滑选松手触发、点击触发、滚轮无感旋切 3 套技能盘。
 */
export function OrbRadialWheel({
  open,
  holding,
  decks,
  deckIndex,
  activeId,
  reduced = false,
  onDeckChange,
  onHoverId,
  onSelect,
  onClose,
}: OrbRadialWheelProps) {
  const { t } = useI18n()
  const deck = decks[deckIndex] ?? decks[0]

  useEffect(() => {
    if (!open) return
    const onKey = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") onClose()
      if (ev.key === "ArrowRight" || ev.key === "Tab") {
        ev.preventDefault()
        onDeckChange((deckIndex + 1) % decks.length)
      }
      if (ev.key === "ArrowLeft") {
        ev.preventDefault()
        onDeckChange((deckIndex - 1 + decks.length) % decks.length)
      }
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [open, deckIndex, decks.length, onDeckChange, onClose])

  return (
    <Presence>
      {open && deck && (
        <m.div
          key="orb-radial-wheel"
          data-orb-wheel="true"
          role="menu"
          aria-label={t("{title}技能轮盘", { title: deck.title })}
          initial={reduced ? { opacity: 1, scale: 1 } : { opacity: 0, scale: 0.66 }}
          animate={{ opacity: 1, scale: 1 }}
          exit={reduced ? { opacity: 0 } : { opacity: 0, scale: 0.74 }}
          transition={SPRING.orbPop}
          onPointerDown={(e) => e.stopPropagation()}
          onWheel={(e) => {
            e.preventDefault()
            e.stopPropagation()
            if (Math.abs(e.deltaY) < 4) return
            const delta = e.deltaY > 0 ? 1 : -1
            onDeckChange((deckIndex + delta + decks.length) % decks.length)
          }}
          className="pointer-events-auto absolute inset-0 select-none"
          style={{ width: ORB_STAGE_SIZE, height: ORB_STAGE_SIZE }}
        >
          {/* 286×286 深炭正圆大底盘（零外阴影防 300×300 窗边裁切污痕）+ 中心 112×112 柔和内环 */}
          <div
            onClick={(e) => {
              e.stopPropagation()
              if (!holding) onClose()
            }}
            className="absolute left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 cursor-pointer rounded-full bg-[#222624]/95 shadow-[inset_0_1px_0_rgba(255,255,255,0.12)] ring-1 ring-white/[0.10] backdrop-blur-xl"
            style={{ width: 286, height: 286 }}
          >
            <div
              className="pointer-events-none absolute left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 rounded-full bg-white/[0.04] ring-1 ring-white/[0.05]"
              style={{ width: 112, height: 112 }}
            />
          </div>

          {/* 6 个纯圆形技能按钮（圆标 + 下方无框文字，22ms 错峰绽放） */}
          {deck.slots.map((slot, index) => {
            const pos = radialSlotPosition(index, deck.slots.length, WHEEL_RING_RADIUS - 4, ORB_CENTER)
            const selected = activeId === slot.id
            const isHeroFirst = index === 0 && !activeId
            const lit = selected || Boolean(slot.active) || isHeroFirst
            const litFill = slot.accent
              ? ACTIVE_CIRCLE_FILL[slot.accent]
              : "bg-[#129E63] text-white shadow-[0_0_20px_rgba(18,158,99,0.48)]"

            return (
              <m.button
                key={`${deck.id}:${slot.id}`}
                type="button"
                role="menuitem"
                title={slot.hint}
                initial={reduced ? { opacity: 1, scale: 1 } : { opacity: 0, scale: 0.65 }}
                animate={{ opacity: 1, scale: selected ? 1.09 : 1 }}
                transition={reduced ? { duration: 0 } : { ...SPRING.tactile, delay: index * 0.02 }}
                onPointerEnter={() => onHoverId(slot.id)}
                onPointerLeave={() => onHoverId(null)}
                onClick={(e) => {
                  e.stopPropagation()
                  onSelect(slot.id)
                }}
                style={{ left: pos.x, top: pos.y + 4 }}
                className="group absolute -translate-x-1/2 -translate-y-1/2 flex cursor-pointer flex-col items-center gap-1.5 border-0 bg-transparent p-0 focus:outline-none"
              >
                <span
                  className={cn(
                    "grid size-[42px] place-items-center rounded-full transition-all duration-150",
                    lit
                      ? litFill
                      : "bg-[#383D3A] text-white/90 ring-1 ring-white/[0.07] group-hover:bg-[#464D49] group-hover:text-white",
                  )}
                >
                  <Icon name={slot.icon} size="md" />
                </span>
                <span
                  className={cn(
                    "max-w-[66px] truncate text-[10.5px] font-medium leading-none tracking-[0.01em] transition-colors",
                    selected ? "font-semibold text-white" : "text-white/80 group-hover:text-white",
                  )}
                >
                  {slot.label}
                </span>
              </m.button>
            )
          })}
        </m.div>
      )}
    </Presence>
  )
}
