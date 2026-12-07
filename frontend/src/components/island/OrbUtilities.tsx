import { useEffect, useRef, useState } from "react"
import { i18nKey, useI18n } from "@/i18n"
import { m, SPRING } from "@/motion"
import { computeNextSpinAngle } from "@/lib/botOrbWheel"
import {
  DEFAULT_FOOD_OPTIONS,
  DEFAULT_TIMER_PRESETS,
  ORB_ACCESSORIES,
  ORB_BREATH_PATTERNS,
  nextOrbAccessory,
  patchBotOrbConfig,
  type OrbAccessory,
  type OrbBreathPattern,
} from "@/lib/botOrbConfig"
import { useBotOrbConfig } from "@/hooks/useBotOrbConfig"
import { Icon } from "@/icons"
import { cn } from "@/lib/utils"

export { ORB_ACCESSORIES, nextOrbAccessory, type OrbAccessory }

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
        <g transform="translate(27 -4)">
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
          <path d="M18 23 L14 7 L30 12.5 Z" fill="#1C2220" stroke="#3DD68C" strokeWidth={1.5} strokeLinejoin="round" />
          <path d="M20 20 L17.5 11.5 L26 14 Z" fill="#FF9AA2" opacity={0.85} />
          <path d="M70 23 L74 7 L58 12.5 Z" fill="#1C2220" stroke="#3DD68C" strokeWidth={1.5} strokeLinejoin="round" />
          <path d="M68 20 L70.5 11.5 L62 14 Z" fill="#FF9AA2" opacity={0.85} />
        </g>
      )}
      {accessory === "sunglasses" && (
        <g data-gaze-follow="eyes">
          <path d="M25.5 41.5 L30.2 41.5 M57.8 41.5 L62.5 41.5" stroke="#7DD8FF" strokeWidth={1.1} strokeLinecap="round" opacity={0.85} />
          <path
            d="M30.2 40.6 Q30.2 38.8 32.4 38.8 L40.6 38.8 Q42.4 38.8 42.4 40.8 L42.1 45.2 Q41.8 48.2 38.2 48.2 L33.8 48.2 Q30.4 48.2 30.2 45.2 Z"
            fill="rgba(8, 13, 17, 0.72)"
            stroke="#7DD8FF"
            strokeWidth={1.15}
          />
          <path
            d="M45.6 40.8 Q45.6 38.8 47.4 38.8 L55.6 38.8 Q57.8 38.8 57.8 40.6 L57.8 45.2 Q57.6 48.2 54.2 48.2 L49.8 48.2 Q46.2 48.2 45.9 45.2 Z"
            fill="rgba(8, 13, 17, 0.72)"
            stroke="#7DD8FF"
            strokeWidth={1.15}
          />
          <path d="M42.4 40.8 Q44 39.2 45.6 40.8" fill="none" stroke="#7DD8FF" strokeWidth={1.35} strokeLinecap="round" />
          <line x1={32.2} y1={41} x2={35.2} y2={46} stroke="rgba(255,255,255,0.42)" strokeWidth={1} strokeLinecap="round" />
          <line x1={47.6} y1={41} x2={50.6} y2={46} stroke="rgba(255,255,255,0.42)" strokeWidth={1} strokeLinecap="round" />
        </g>
      )}
      {accessory === "headphones" && (
        <g>
          <path d="M 6.5 44 A 37.5 37.5 0 0 1 81.5 44" fill="none" stroke="#5AC8FA" strokeWidth={2.8} strokeLinecap="round" />
          <path d="M 29 9.5 A 37.5 37.5 0 0 1 59 9.5" fill="none" stroke="#182024" strokeWidth={4.4} strokeLinecap="round" />
          <path d="M 32 8.2 A 37.5 37.5 0 0 1 56 8.2" fill="none" stroke="#7DD8FF" strokeWidth={1.1} strokeLinecap="round" opacity={0.75} />
          <rect x={1.5} y={35.5} width={6.5} height={17} rx={3.25} fill="#182024" stroke="#5AC8FA" strokeWidth={1.4} />
          <rect x={6.5} y={37} width={3} height={14} rx={1.5} fill="#2A363D" />
          <line x1={3.8} y1={39.5} x2={3.8} y2={48.5} stroke="#5AC8FA" strokeWidth={1.5} strokeLinecap="round" />
          <rect x={80} y={35.5} width={6.5} height={17} rx={3.25} fill="#182024" stroke="#5AC8FA" strokeWidth={1.4} />
          <rect x={78.5} y={37} width={3} height={14} rx={1.5} fill="#2A363D" />
          <line x1={84.2} y1={39.5} x2={84.2} y2={48.5} stroke="#5AC8FA" strokeWidth={1.5} strokeLinecap="round" />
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

/** I-26 呼吸光环：按所选节拍动态引导吸气/屏息/慢呼，点击随时结束 */
export function OrbBreathOverlay({
  pattern = "4-7-8",
  onClose,
}: {
  pattern?: OrbBreathPattern
  onClose: () => void
}) {
  const { t } = useI18n()
  const phases = ORB_BREATH_PATTERNS[pattern]?.phases ?? ORB_BREATH_PATTERNS["4-7-8"].phases
  const [phaseIdx, setPhaseIdx] = useState(0)
  const [leftSec, setLeftSec] = useState<number>(phases[0].seconds)

  useEffect(() => {
    setPhaseIdx(0)
    setLeftSec(phases[0].seconds)
  }, [pattern, phases])

  useEffect(() => {
    const timer = window.setInterval(() => {
      setLeftSec((prev) => {
        if (prev > 1) return prev - 1
        setPhaseIdx((curr) => {
          const next = (curr + 1) % phases.length
          setLeftSec(phases[next].seconds)
          return next
        })
        return prev
      })
    }, 1000)
    return () => window.clearInterval(timer)
  }, [phases])

  const phase = phases[phaseIdx] ?? phases[0]
  return (
    <div
      data-orb-utility="breath"
      onPointerDown={(e) => e.stopPropagation()}
      className="pointer-events-auto absolute inset-0 flex items-center justify-center"
    >
      <m.div
        animate={{ scale: phase.scale }}
        transition={{ duration: phase.seconds >= 6 ? phase.seconds * 0.9 : 0.45, ease: "easeInOut" }}
        className="pointer-events-none size-[156px] rounded-full border-2"
        style={{
          borderColor: phase.color,
          boxShadow: `0 0 36px ${phase.color}, inset 0 0 28px color-mix(in srgb, ${phase.color} 18%, transparent)`,
        }}
      />
      <button
        type="button"
        onClick={onClose}
        className="absolute bottom-5 flex cursor-pointer items-center gap-1.5 rounded-full border border-white/15 bg-[#101412]/92 px-3 py-1 text-[11px] font-semibold text-white shadow-lg"
      >
        <span className="size-2 rounded-full" style={{ backgroundColor: phase.color }} />
        <span>
          {t(phase.label)} · {leftSec}s
        </span>
        <Icon name="close" size="xs" className="ml-1 text-white/60" />
      </button>
    </div>
  )
}

function donutSectorPath(cx: number, cy: number, innerR: number, outerR: number, startDeg: number, endDeg: number): string {
  const rad = Math.PI / 180
  const x1 = cx + outerR * Math.cos(startDeg * rad)
  const y1 = cy + outerR * Math.sin(startDeg * rad)
  const x2 = cx + outerR * Math.cos(endDeg * rad)
  const y2 = cy + outerR * Math.sin(endDeg * rad)
  const x3 = cx + innerR * Math.cos(endDeg * rad)
  const y3 = cy + innerR * Math.sin(endDeg * rad)
  const x4 = cx + innerR * Math.cos(startDeg * rad)
  const y4 = cy + innerR * Math.sin(startDeg * rad)
  const largeArc = endDeg - startDeg > 180 ? 1 : 0
  return `M ${x1.toFixed(2)} ${y1.toFixed(2)} A ${outerR} ${outerR} 0 ${largeArc} 1 ${x2.toFixed(2)} ${y2.toFixed(2)} L ${x3.toFixed(2)} ${y3.toFixed(2)} A ${innerR} ${innerR} 0 ${largeArc} 0 ${x4.toFixed(2)} ${y4.toFixed(2)} Z`
}

/** I-26 「今天吃什么」外环扇区转盘，支持自定义菜品并精确停在 12 点指针下 */
export function OrbFoodSpinnerOverlay({
  onWinner,
  onClose,
}: {
  onWinner: (food: string) => void
  onClose: () => void
}) {
  const { t } = useI18n()
  const { config } = useBotOrbConfig()
  const options = config.foodOptions
  const [angle, setAngle] = useState(0)
  const [spinning, setSpinning] = useState(false)
  const [winner, setWinner] = useState<string | null>(null)
  const [winnerIdx, setWinnerIdx] = useState<number | null>(null)
  const [editing, setEditing] = useState(false)
  const [draft, setDraft] = useState("")
  const angleRef = useRef(0)
  const lastIdxRef = useRef<number | null>(null)
  const timerRef = useRef(0)

  const spin = (list = options) => {
    if (spinning || list.length < 2) return
    window.clearTimeout(timerRef.current)
    setSpinning(true)
    setWinner(null)
    setWinnerIdx(null)
    let idx = Math.floor(Math.random() * list.length)
    if (list.length > 1 && idx === lastIdxRef.current) {
      idx = (idx + 1 + Math.floor(Math.random() * (list.length - 1))) % list.length
    }
    lastIdxRef.current = idx
    const target = computeNextSpinAngle(angleRef.current, idx, list.length, 3)
    angleRef.current = target
    setAngle(target)
    timerRef.current = window.setTimeout(() => {
      setSpinning(false)
      const picked = list[idx]
      setWinner(picked)
      setWinnerIdx(idx)
      onWinner(picked)
    }, 2400)
  }

  useEffect(() => {
    spin()
    return () => window.clearTimeout(timerRef.current)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const applyOptions = (next: string[]) => {
    patchBotOrbConfig({ foodOptions: next })
    setWinner(null)
    setWinnerIdx(null)
    lastIdxRef.current = null
  }

  const addDish = () => {
    const clean = draft.trim()
    if (!clean || options.length >= 12 || options.includes(clean)) return
    applyOptions([...options, clean])
    setDraft("")
  }

  const removeDish = (target: string) => {
    if (options.length <= 2) return
    applyOptions(options.filter((item) => item !== target))
  }

  if (editing) {
    return (
      <div
        data-orb-utility="food"
        onPointerDown={(e) => e.stopPropagation()}
        className="pointer-events-auto absolute inset-0 flex items-center justify-center"
      >
        <div className="flex w-[224px] flex-col gap-2 rounded-2xl border border-white/15 bg-[#121614]/96 p-3 shadow-2xl backdrop-blur-xl">
          <div className="flex items-center justify-between text-[11px] font-semibold text-white">
            <span>{t("编辑吃啥菜单")} · {options.length}/12</span>
            <button
              type="button"
              onClick={() => applyOptions([...DEFAULT_FOOD_OPTIONS])}
              className="cursor-pointer text-[10px] font-medium text-white/60 hover:text-[var(--pn-capsule-green)]"
            >
              {t("恢复默认")}
            </button>
          </div>
          <div className="flex max-h-[96px] flex-wrap gap-1 overflow-y-auto pr-0.5">
            {options.map((food) => (
              <span
                key={food}
                className="inline-flex items-center gap-1 rounded-full border border-white/12 bg-white/8 px-2 py-0.5 text-[10px] text-white/90"
              >
                <span className="max-w-[78px] truncate">{t(food)}</span>
                {options.length > 2 && (
                  <button
                    type="button"
                    aria-label={t("删除 {name}", { name: t(food) })}
                    onClick={() => removeDish(food)}
                    className="cursor-pointer text-white/45 hover:text-[var(--pn-capsule-red)]"
                  >
                    <Icon name="close" size="xs" />
                  </button>
                )}
              </span>
            ))}
          </div>
          <form
            className="flex items-center gap-1"
            onSubmit={(e) => {
              e.preventDefault()
              addDish()
            }}
          >
            <input
              value={draft}
              maxLength={12}
              onChange={(e) => setDraft(e.target.value)}
              placeholder={options.length >= 12 ? t("最多 12 项") : t("输入菜名回车添加…")}
              disabled={options.length >= 12}
              className="min-w-0 flex-1 rounded-lg border border-white/12 bg-black/40 px-2 py-1 text-[11px] text-white placeholder:text-white/35 focus:border-[var(--pn-capsule-green)] focus:outline-none disabled:opacity-50"
            />
            <button
              type="submit"
              disabled={!draft.trim() || options.length >= 12 || options.includes(draft.trim())}
              className="cursor-pointer rounded-lg bg-[var(--pn-capsule-green)] px-2 py-1 text-[10.5px] font-semibold text-[#04180D] disabled:opacity-40"
            >
              +
            </button>
          </form>
          <button
            type="button"
            onClick={() => setEditing(false)}
            className="cursor-pointer rounded-full border border-white/15 bg-white/8 py-1 text-[11px] font-semibold text-white hover:bg-white/14"
          >
            {t("完成并返回转盘")}
          </button>
        </div>
      </div>
    )
  }

  const sector = 360 / options.length
  return (
    <div
      data-orb-utility="food"
      onPointerDown={(e) => e.stopPropagation()}
      className="pointer-events-auto absolute inset-0 flex items-center justify-center"
    >
      <svg
        aria-hidden
        width={18}
        height={16}
        viewBox="0 0 18 16"
        className="pointer-events-none absolute top-[14px] left-1/2 z-20 -translate-x-1/2 drop-shadow-[0_2px_6px_rgba(0,0,0,0.65)]"
      >
        <path
          d="M9 14.5 L2 3.5 Q1 1.5 3.5 1.5 L14.5 1.5 Q17 1.5 16 3.5 Z"
          fill="var(--pn-capsule-orange)"
          stroke="rgba(255,255,255,0.75)"
          strokeWidth={1.2}
          strokeLinejoin="round"
        />
      </svg>

      <m.div
        animate={{ rotate: angle }}
        transition={{ duration: 2.35, ease: [0.16, 1, 0.3, 1] }}
        className="relative size-[236px] rounded-full shadow-2xl"
      >
        <svg width={236} height={236} viewBox="0 0 236 236" className="block size-full">
          <circle cx={118} cy={118} r={115} fill="none" stroke="rgba(255,255,255,0.16)" strokeWidth={1.5} />
          {options.map((food, i) => {
            const start = -90 + (i - 0.5) * sector
            const end = -90 + (i + 0.5) * sector
            const active = winnerIdx === i && !spinning
            return (
              <path
                key={food}
                d={donutSectorPath(118, 118, 41, 113, start, end)}
                fill={active ? "rgba(61,214,140,0.28)" : i % 2 === 0 ? "rgba(18,22,20,0.92)" : "rgba(26,35,31,0.94)"}
                stroke={active ? "var(--pn-capsule-green)" : "rgba(255,255,255,0.1)"}
                strokeWidth={active ? 1.6 : 0.9}
              />
            )
          })}
          <circle cx={118} cy={118} r={41} fill="none" stroke="rgba(255,255,255,0.15)" strokeWidth={1} />
        </svg>

        {options.map((food, i) => {
          const active = winnerIdx === i && !spinning
          return (
            <div key={food} style={{ transform: `rotate(${i * sector}deg)` }} className="pointer-events-none absolute inset-0">
              <span
                className={cn(
                  "absolute top-[28px] left-1/2 max-w-[54px] -translate-x-1/2 truncate rounded-full px-1.5 py-0.5 font-semibold whitespace-nowrap",
                  options.length >= 10 ? "text-[9px]" : "text-[10px]",
                  active ? "text-[var(--pn-capsule-green)]" : "text-white/88",
                )}
              >
                {t(food)}
              </span>
            </div>
          )
        })}
      </m.div>

      <div className="absolute bottom-4 flex items-center gap-1.5">
        <button
          type="button"
          disabled={spinning}
          onClick={() => spin()}
          className="max-w-[118px] cursor-pointer truncate rounded-full border border-[var(--pn-capsule-green)]/55 bg-[#101613]/96 px-3 py-1 text-[11px] font-semibold text-[var(--pn-capsule-green)] shadow-lg disabled:opacity-50"
        >
          {spinning ? t("旋转中…") : winner ? t("就吃「{food}」", { food: t(winner) }) : t("开始抽签")}
        </button>
        <button
          type="button"
          disabled={spinning}
          onClick={() => {
            window.clearTimeout(timerRef.current)
            setEditing(true)
          }}
          aria-label={t("编辑菜单")}
          className="grid size-6 cursor-pointer place-items-center rounded-full border border-white/15 bg-[#101412]/94 text-white/75 hover:text-white disabled:opacity-45"
        >
          <Icon name="edit" size="xs" />
        </button>
        <button
          type="button"
          onClick={onClose}
          aria-label={t("关闭吃啥转盘")}
          className="grid size-6 cursor-pointer place-items-center rounded-full border border-white/15 bg-[#101412]/94 text-white/75 hover:text-white"
        >
          <Icon name="close" size="xs" />
        </button>
      </div>
    </div>
  )
}

/** I-26 「开会照镜子」圆心 3D 翻面圆形实时摄像头镜 */
export function OrbMirrorOverlay({ mirrored = true, onClose }: { mirrored?: boolean; onClose: () => void }) {
  const { t } = useI18n()
  const videoRef = useRef<HTMLVideoElement>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let stream: MediaStream | null = null
    let disposed = false
    if (!navigator.mediaDevices?.getUserMedia) {
      setError(i18nKey("当前环境不支持摄像头预览"))
      return
    }
    void navigator.mediaDevices
      .getUserMedia({ video: { facingMode: "user", width: 320, height: 320 }, audio: false })
      .then((s) => {
        if (disposed) {
          s.getTracks().forEach((track) => track.stop())
          return
        }
        stream = s
        if (videoRef.current) {
          videoRef.current.srcObject = s
          void videoRef.current.play().catch(() => {})
        }
      })
      .catch(() => {
        if (!disposed) setError(i18nKey("未检测到可用摄像头或权限被拒绝"))
      })
    return () => {
      disposed = true
      stream?.getTracks().forEach((track) => track.stop())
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
            <span>{t(error)}</span>
          </div>
        ) : (
          <video ref={videoRef} autoPlay playsInline muted className={cn("size-full object-cover", mirrored && "scale-x-[-1]")} />
        )}
      </div>
      <button
        type="button"
        onClick={onClose}
        className="mt-2.5 flex cursor-pointer items-center gap-1 rounded-full border border-white/15 bg-[#101412]/92 px-3 py-1 text-[11px] font-semibold text-white shadow-lg"
      >
        <Icon name="close" size="xs" />
        <span>{t("收起镜子")}</span>
      </button>
    </m.div>
  )
}

/** I-26 「拨圈定时」快速设定专注番茄钟 */
export function OrbRingTimerPicker({
  presets = [...DEFAULT_TIMER_PRESETS],
  defaultMinutes,
  remainingSec,
  onStart,
  onCancelTimer,
  onClose,
}: {
  presets?: readonly number[]
  defaultMinutes?: number
  remainingSec: number | null
  onStart: (minutes: number) => void
  onCancelTimer: () => void
  onClose: () => void
}) {
  const { t } = useI18n()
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
          <span>{remainingSec != null ? t("计时中 · {minutes} 分钟", { minutes: Math.ceil(remainingSec / 60) }) : t("选择专注时长")}</span>
        </div>
        <div className="flex items-center gap-1.5">
          {presets.map((minutes) => (
            <button
              key={minutes}
              type="button"
              onClick={() => onStart(minutes)}
              className={cn(
                "cursor-pointer rounded-full border px-2.5 py-1 font-mono text-[11px] font-semibold text-white hover:border-[var(--pn-capsule-orange)] hover:bg-[var(--pn-capsule-orange)]/20",
                minutes === defaultMinutes
                  ? "border-[var(--pn-capsule-orange)] bg-[var(--pn-capsule-orange)]/22 text-[var(--pn-capsule-orange)]"
                  : "border-white/15 bg-white/8",
              )}
            >
              {minutes}m
            </button>
          ))}
        </div>
        <div className="flex items-center gap-2">
          {remainingSec != null && (
            <button type="button" onClick={onCancelTimer} className="cursor-pointer text-[10.5px] font-medium text-[var(--pn-capsule-red)] hover:underline">
              {t("停止计时")}
            </button>
          )}
          <button type="button" onClick={onClose} className="cursor-pointer text-[10.5px] font-medium text-white/60 hover:text-white">
            {t("收起")}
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
  const { t } = useI18n()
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
          {t("闪念便签（自动保存）")}
        </span>
        <button type="button" onClick={onClose} className="cursor-pointer text-white/55 hover:text-white">
          <Icon name="close" size="xs" />
        </button>
      </div>
      <textarea
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder={t("记一条待办或灵感…")}
        rows={3}
        className="w-full resize-none rounded-xl border border-white/10 bg-black/35 px-2.5 py-1.5 text-xs text-white placeholder:text-white/35 focus:border-[var(--pn-capsule-green)] focus:outline-none"
      />
    </m.div>
  )
}
