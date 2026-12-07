import { useEffect, useRef, useState } from "react"
import { m, SPRING } from "@/motion"
import { Icon } from "@/icons"
import { cn } from "@/lib/utils"

export type OrbAccessory = "none" | "crown" | "sunglasses" | "cat" | "headphones"

export const ORB_ACCESSORIES: readonly { id: OrbAccessory; label: string }[] = [
  { id: "none", label: "原版" },
  { id: "crown", label: "皇冠" },
  { id: "sunglasses", label: "墨镜" },
  { id: "cat", label: "猫耳" },
  { id: "headphones", label: "耳机" },
]

export function nextOrbAccessory(current: OrbAccessory): { id: OrbAccessory; label: string } {
  const idx = ORB_ACCESSORIES.findIndex((a) => a.id === current)
  return ORB_ACCESSORIES[(idx + 1) % ORB_ACCESSORIES.length]
}

/** 桌宠配饰向量叠加层（紧贴 68px Bot 圆球顶部/眼部，零外部图片依赖） */
export function OrbAccessoryOverlay({ accessory }: { accessory: OrbAccessory }) {
  if (accessory === "none") return null
  return (
    <svg
      aria-hidden
      width={88}
      height={88}
      viewBox="0 0 88 88"
      className="pointer-events-none absolute left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 overflow-visible"
    >
      {accessory === "crown" && (
        <g transform="translate(27 1)">
          <path
            d="M3 16 L6 5 L13 11 L17 2 L21 11 L28 5 L31 16 Z"
            fill="#F6C453"
            stroke="#FFF3C4"
            strokeWidth={1.2}
            strokeLinejoin="round"
          />
          <circle cx={17} cy={2} r={1.8} fill="#FFF8DC" />
        </g>
      )}
      {accessory === "cat" && (
        <g>
          <path d="M18 25 L14 8 L30 16 Z" fill="#1C2220" stroke="#3DD68C" strokeWidth={1.5} strokeLinejoin="round" />
          <path d="M20 22 L17.5 12.5 L26 17 Z" fill="#FF9AA2" opacity={0.85} />
          <path d="M70 25 L74 8 L58 16 Z" fill="#1C2220" stroke="#3DD68C" strokeWidth={1.5} strokeLinejoin="round" />
          <path d="M68 22 L70.5 12.5 L62 17 Z" fill="#FF9AA2" opacity={0.85} />
        </g>
      )}
      {accessory === "sunglasses" && (
        <g transform="translate(22 36)">
          <rect x={2} y={2} width={18} height={11} rx={3.5} fill="#0B0E0D" stroke="#7DD8FF" strokeWidth={1.4} />
          <rect x={24} y={2} width={18} height={11} rx={3.5} fill="#0B0E0D" stroke="#7DD8FF" strokeWidth={1.4} />
          <line x1={20} y1={6} x2={24} y2={6} stroke="#7DD8FF" strokeWidth={1.5} />
          <line x1={5} y1={5} x2={10} y2={5} stroke="rgba(255,255,255,0.45)" strokeWidth={1.3} strokeLinecap="round" />
          <line x1={27} y1={5} x2={32} y2={5} stroke="rgba(255,255,255,0.45)" strokeWidth={1.3} strokeLinecap="round" />
        </g>
      )}
      {accessory === "headphones" && (
        <g>
          <path
            d="M11 45 C11 18 77 18 77 45"
            fill="none"
            stroke="#5AC8FA"
            strokeWidth={3.2}
            strokeLinecap="round"
          />
          <rect x={6} y={36} width={8} height={18} rx={4} fill="#182024" stroke="#5AC8FA" strokeWidth={1.6} />
          <rect x={74} y={36} width={8} height={18} rx={4} fill="#182024" stroke="#5AC8FA" strokeWidth={1.6} />
        </g>
      )}
    </svg>
  )
}

/** 撒花粒子爆发（翻滚 / 开奖 / 投喂咖啡庆祝） */
export function OrbConfettiBurst({ seq }: { seq: number }) {
  if (seq <= 0) return null
  const colors = ["#3DD68C", "#5AC8FA", "#F5B83D", "#FF7AA2", "#C4A8FF", "#FFFFFF"]
  return (
    <div key={seq} className="pointer-events-none absolute left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2">
      {Array.from({ length: 12 }).map((_, i) => {
        const angle = (i / 12) * Math.PI * 2 + (i % 2) * 0.14
        const dist = 56 + (i % 3) * 18
        return (
          <m.span
            key={i}
            initial={{ x: 0, y: 0, scale: 0.4, opacity: 1 }}
            animate={{
              x: Math.cos(angle) * dist,
              y: Math.sin(angle) * dist,
              scale: [0.4, 1.15, 0.3],
              opacity: [1, 1, 0],
              rotate: i * 45,
            }}
            transition={{ duration: 0.72, ease: [0.22, 1, 0.36, 1] }}
            className="absolute block size-2 rounded-sm"
            style={{ backgroundColor: colors[i % colors.length] }}
          />
        )
      })}
    </div>
  )
}

const BREATH_PHASES = [
  { label: "吸气", seconds: 4, scale: 1.24, color: "#3DD68C" },
  { label: "屏息", seconds: 7, scale: 1.24, color: "#F5B83D" },
  { label: "慢呼", seconds: 8, scale: 0.88, color: "#5AC8FA" },
] as const

/** I-26 4-7-8 呼吸光环：整圈化身慢呼吸引导，点击随时结束 */
export function OrbBreathOverlay({ onClose }: { onClose: () => void }) {
  const [phaseIdx, setPhaseIdx] = useState(0)
  const [leftSec, setLeftSec] = useState<number>(BREATH_PHASES[0].seconds)

  useEffect(() => {
    const timer = window.setInterval(() => {
      setLeftSec((prev) => {
        if (prev > 1) return prev - 1
        setPhaseIdx((curr) => {
          const next = (curr + 1) % BREATH_PHASES.length
          setLeftSec(BREATH_PHASES[next].seconds)
          return next
        })
        return prev
      })
    }, 1000)
    return () => window.clearInterval(timer)
  }, [])

  const phase = BREATH_PHASES[phaseIdx]
  return (
    <div
      data-orb-utility="breath"
      onPointerDown={(e) => e.stopPropagation()}
      className="pointer-events-auto absolute inset-0 flex items-center justify-center"
    >
      <m.div
        animate={{ scale: phase.scale }}
        transition={{ duration: phase.seconds === 7 ? 0.4 : phase.seconds * 0.9, ease: "easeInOut" }}
        className="pointer-events-none size-[156px] rounded-full border-2"
        style={{
          borderColor: phase.color,
          boxShadow: `0 0 36px ${phase.color}55, inset 0 0 28px ${phase.color}25`,
        }}
      />
      <button
        type="button"
        onClick={onClose}
        className="absolute bottom-5 flex cursor-pointer items-center gap-1.5 rounded-full border border-white/15 bg-[#101412]/92 px-3 py-1 text-[11px] font-semibold text-white shadow-lg"
      >
        <span className="size-2 rounded-full" style={{ backgroundColor: phase.color }} />
        <span>
          {phase.label} · {leftSec}s
        </span>
        <Icon name="close" size="xs" className="ml-1 text-white/60" />
      </button>
    </div>
  )
}

const FOOD_OPTIONS = ["日式拉面", "麻辣烫", "烤肉拌饭", "轻食沙拉", "手打汉堡", "广式煲仔饭", "牛肉火锅", "螺蛳粉"]

/** I-26 「今天吃什么」外环物理阻尼转盘，围绕 Bot 旋转开奖 */
export function OrbFoodSpinnerOverlay({
  onWinner,
  onClose,
}: {
  onWinner: (food: string) => void
  onClose: () => void
}) {
  const [angle, setAngle] = useState(0)
  const [spinning, setSpinning] = useState(false)
  const [winner, setWinner] = useState<string | null>(null)

  const spin = () => {
    if (spinning) return
    setSpinning(true)
    setWinner(null)
    const idx = Math.floor(Math.random() * FOOD_OPTIONS.length)
    const sector = 360 / FOOD_OPTIONS.length
    const target = angle + 1080 + (360 - idx * sector)
    setAngle(target)
    window.setTimeout(() => {
      setSpinning(false)
      const picked = FOOD_OPTIONS[idx]
      setWinner(picked)
      onWinner(picked)
    }, 2400)
  }

  useEffect(() => {
    spin()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  return (
    <div
      data-orb-utility="food"
      onPointerDown={(e) => e.stopPropagation()}
      className="pointer-events-auto absolute inset-0 flex items-center justify-center"
    >
      {/* 顶部指针 */}
      <div className="pointer-events-none absolute top-3 left-1/2 z-20 -translate-x-1/2 text-[var(--pn-capsule-orange)]">
        ▼
      </div>
      <m.div
        animate={{ rotate: angle }}
        transition={{ duration: 2.35, ease: [0.16, 1, 0.3, 1] }}
        className="relative size-[250px] rounded-full border border-white/15 bg-[#121614]/88 shadow-2xl backdrop-blur-xl"
      >
        {FOOD_OPTIONS.map((food, i) => {
          const deg = -90 + (360 / FOOD_OPTIONS.length) * i
          const rad = (deg * Math.PI) / 180
          const x = 125 + Math.cos(rad) * 92
          const y = 125 + Math.sin(rad) * 92
          return (
            <span
              key={food}
              style={{ left: x, top: y }}
              className={cn(
                "absolute -translate-x-1/2 -translate-y-1/2 rounded-full px-2 py-0.5 text-[10px] font-semibold whitespace-nowrap",
                winner === food
                  ? "bg-[var(--pn-capsule-green)]/30 text-[var(--pn-capsule-green)]"
                  : "bg-white/6 text-white/82",
              )}
            >
              {food}
            </span>
          )
        })}
      </m.div>

      <div className="absolute bottom-2 flex items-center gap-1.5">
        <button
          type="button"
          disabled={spinning}
          onClick={spin}
          className="cursor-pointer rounded-full border border-[var(--pn-capsule-green)]/50 bg-[#101613]/95 px-3 py-1 text-[11px] font-semibold text-[var(--pn-capsule-green)] shadow-lg disabled:opacity-50"
        >
          {spinning ? "转盘旋转中…" : winner ? `就吃「${winner}」· 再转` : "再转一次"}
        </button>
        <button
          type="button"
          onClick={onClose}
          aria-label="关闭吃啥转盘"
          className="grid size-6 cursor-pointer place-items-center rounded-full border border-white/15 bg-[#101412]/92 text-white/75"
        >
          <Icon name="close" size="xs" />
        </button>
      </div>
    </div>
  )
}

/** I-26 「开会照镜子」圆心 3D 翻面圆形实时摄像头镜 */
export function OrbMirrorOverlay({ onClose }: { onClose: () => void }) {
  const videoRef = useRef<HTMLVideoElement>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let stream: MediaStream | null = null
    let disposed = false
    if (!navigator.mediaDevices?.getUserMedia) {
      setError("当前环境不支持摄像头预览")
      return
    }
    void navigator.mediaDevices
      .getUserMedia({ video: { facingMode: "user", width: 320, height: 320 }, audio: false })
      .then((s) => {
        if (disposed) {
          s.getTracks().forEach((t) => t.stop())
          return
        }
        stream = s
        if (videoRef.current) {
          videoRef.current.srcObject = s
          void videoRef.current.play().catch(() => {})
        }
      })
      .catch(() => {
        if (!disposed) setError("未检测到可用摄像头或权限被拒绝")
      })
    return () => {
      disposed = true
      stream?.getTracks().forEach((t) => t.stop())
    }
  }, [])

  return (
    <m.div
      data-orb-utility="mirror"
      initial={{ rotateY: 90, scale: 0.7 }}
      animate={{ rotateY: 0, scale: 1 }}
      transition={SPRING.orbPop}
      onPointerDown={(e) => e.stopPropagation()}
      className="pointer-events-auto absolute inset-0 flex flex-col items-center justify-center"
    >
      <div className="relative size-[186px] overflow-hidden rounded-full border-2 border-[var(--pn-capsule-cyan)]/75 bg-[#0D1110] shadow-[0_14px_40px_rgba(0,0,0,0.55)]">
        {error ? (
          <div className="flex size-full flex-col items-center justify-center gap-1.5 px-5 text-center text-[11px] text-white/75">
            <Icon name="eyeOff" size="md" className="text-[var(--pn-capsule-orange)]" />
            <span>{error}</span>
          </div>
        ) : (
          <video
            ref={videoRef}
            autoPlay
            playsInline
            muted
            className="size-full scale-x-[-1] object-cover"
          />
        )}
      </div>
      <button
        type="button"
        onClick={onClose}
        className="mt-2.5 flex cursor-pointer items-center gap-1 rounded-full border border-white/15 bg-[#101412]/92 px-3 py-1 text-[11px] font-semibold text-white shadow-lg"
      >
        <Icon name="close" size="xs" />
        <span>收起镜子</span>
      </button>
    </m.div>
  )
}

const TIMER_PRESETS = [5, 10, 15, 25] as const

/** I-26 「拨圈定时」快速设定专注番茄钟 */
export function OrbRingTimerPicker({
  remainingSec,
  onStart,
  onCancelTimer,
  onClose,
}: {
  remainingSec: number | null
  onStart: (minutes: number) => void
  onCancelTimer: () => void
  onClose: () => void
}) {
  return (
    <m.div
      data-orb-utility="timer"
      initial={{ opacity: 0, scale: 0.85 }}
      animate={{ opacity: 1, scale: 1 }}
      transition={SPRING.tactile}
      onPointerDown={(e) => e.stopPropagation()}
      className="pointer-events-auto absolute inset-0 flex flex-col items-center justify-end pb-3"
    >
      <div className="flex flex-col items-center gap-2 rounded-2xl border border-white/15 bg-[#121614]/94 px-3.5 py-2.5 shadow-2xl backdrop-blur-xl">
        <div className="flex items-center gap-1.5 text-[11px] font-semibold text-white/85">
          <Icon name="clock" size="xs" className="text-[var(--pn-capsule-orange)]" />
          <span>{remainingSec != null ? `计时中 · ${Math.ceil(remainingSec / 60)} 分钟` : "选择专注时长"}</span>
        </div>
        <div className="flex items-center gap-1.5">
          {TIMER_PRESETS.map((m) => (
            <button
              key={m}
              type="button"
              onClick={() => onStart(m)}
              className="cursor-pointer rounded-full border border-white/15 bg-white/8 px-2.5 py-1 font-mono text-[11px] font-semibold text-white hover:border-[var(--pn-capsule-orange)] hover:bg-[var(--pn-capsule-orange)]/20"
            >
              {m}m
            </button>
          ))}
        </div>
        <div className="flex items-center gap-2">
          {remainingSec != null && (
            <button
              type="button"
              onClick={onCancelTimer}
              className="cursor-pointer text-[10.5px] font-medium text-[var(--pn-capsule-red)] hover:underline"
            >
              停止计时
            </button>
          )}
          <button
            type="button"
            onClick={onClose}
            className="cursor-pointer text-[10.5px] font-medium text-white/60 hover:text-white"
          >
            收起
          </button>
        </div>
      </div>
    </m.div>
  )
}

/** I-26 「闪念便签」圆球下方轻浮速记，自动保存 localStorage */
export function OrbQuickNoteOverlay({
  value,
  onChange,
  onClose,
}: {
  value: string
  onChange: (next: string) => void
  onClose: () => void
}) {
  return (
    <m.div
      data-orb-utility="note"
      initial={{ opacity: 0, y: 10, scale: 0.92 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      transition={SPRING.tactile}
      onPointerDown={(e) => e.stopPropagation()}
      className="pointer-events-auto absolute inset-x-3 bottom-3 rounded-2xl border border-white/15 bg-[#121614]/95 p-2.5 shadow-2xl backdrop-blur-xl"
    >
      <div className="mb-1.5 flex items-center justify-between text-[10.5px] font-semibold text-white/80">
        <span className="flex items-center gap-1">
          <Icon name="edit" size="xs" className="text-[var(--pn-capsule-green)]" />
          闪念便签（自动保存）
        </span>
        <button type="button" onClick={onClose} className="cursor-pointer text-white/55 hover:text-white">
          <Icon name="close" size="xs" />
        </button>
      </div>
      <textarea
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder="记一条待办或灵感…"
        rows={3}
        className="w-full resize-none rounded-xl border border-white/10 bg-black/35 px-2.5 py-1.5 text-xs text-white placeholder:text-white/35 focus:border-[var(--pn-capsule-green)] focus:outline-none"
      />
    </m.div>
  )
}
