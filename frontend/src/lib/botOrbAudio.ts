/**
 * 独立 Bot 圆球的轻量 Web Audio 合成音效与本地白噪音引擎（I-24 / I-25 / I-26）。
 *
 * 零外部音频资源依赖、按需懒创建 AudioContext，免打扰时静默。
 */

let sharedCtx: AudioContext | null = null

function audioContext(): AudioContext | null {
  if (typeof window === "undefined") return null
  const Ctor = window.AudioContext ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext
  if (!Ctor) return null
  if (!sharedCtx) sharedCtx = new Ctor()
  if (sharedCtx.state === "suspended") {
    void sharedCtx.resume().catch(() => {})
  }
  return sharedCtx
}

/** 橡皮筋断离弹出：「啵！」轻脆气泡音 */
export function playOrbPopSound(muted = false): void {
  if (muted) return
  const ctx = audioContext()
  if (!ctx) return
  const now = ctx.currentTime
  const osc = ctx.createOscillator()
  const gain = ctx.createGain()
  osc.type = "sine"
  osc.frequency.setValueAtTime(340, now)
  osc.frequency.exponentialRampToValueAtTime(760, now + 0.085)
  gain.gain.setValueAtTime(0.0001, now)
  gain.gain.linearRampToValueAtTime(0.11, now + 0.015)
  gain.gain.exponentialRampToValueAtTime(0.0001, now + 0.11)
  osc.connect(gain)
  gain.connect(ctx.destination)
  osc.start(now)
  osc.stop(now + 0.12)
}

/** 磁吸回巢：柔和两音落槽音 */
export function playOrbRecallSound(muted = false): void {
  if (muted) return
  const ctx = audioContext()
  if (!ctx) return
  const now = ctx.currentTime
  const osc = ctx.createOscillator()
  const gain = ctx.createGain()
  osc.type = "triangle"
  osc.frequency.setValueAtTime(620, now)
  osc.frequency.exponentialRampToValueAtTime(380, now + 0.11)
  gain.gain.setValueAtTime(0.0001, now)
  gain.gain.linearRampToValueAtTime(0.09, now + 0.02)
  gain.gain.exponentialRampToValueAtTime(0.0001, now + 0.14)
  osc.connect(gain)
  gain.connect(ctx.destination)
  osc.start(now)
  osc.stop(now + 0.15)
}

/** 摸头杀 / 番茄钟完成：柔和薄荷铃音 */
export function playOrbChimeSound(muted = false): void {
  if (muted) return
  const ctx = audioContext()
  if (!ctx) return
  const now = ctx.currentTime
  for (const [offset, freq] of [[0, 587.33], [0.09, 880]] as const) {
    const osc = ctx.createOscillator()
    const gain = ctx.createGain()
    osc.type = "sine"
    osc.frequency.setValueAtTime(freq, now + offset)
    gain.gain.setValueAtTime(0.0001, now + offset)
    gain.gain.linearRampToValueAtTime(0.075, now + offset + 0.015)
    gain.gain.exponentialRampToValueAtTime(0.0001, now + offset + 0.24)
    osc.connect(gain)
    gain.connect(ctx.destination)
    osc.start(now + offset)
    osc.stop(now + offset + 0.26)
  }
}

export interface WhiteNoiseController {
  start(): void
  stop(): void
  isRunning(): boolean
}

/** 纯本地柔和雨声粉红噪声生成器（I-26 日常生活盘「专注白噪」）。 */
export function createWhiteNoiseEngine(): WhiteNoiseController {
  let source: AudioBufferSourceNode | null = null
  let gain: GainNode | null = null

  return {
    start() {
      if (source) return
      const ctx = audioContext()
      if (!ctx) return
      const bufferSize = ctx.sampleRate * 3
      const buffer = ctx.createBuffer(1, bufferSize, ctx.sampleRate)
      const data = buffer.getChannelData(0)
      // Voss-McCartney 风格粉红噪声近似，比生硬白噪声更像柔和细雨
      let b0 = 0, b1 = 0, b2 = 0, b3 = 0, b4 = 0, b5 = 0, b6 = 0
      for (let i = 0; i < bufferSize; i += 1) {
        const white = Math.random() * 2 - 1
        b0 = 0.99886 * b0 + white * 0.0555179
        b1 = 0.99332 * b1 + white * 0.0750759
        b2 = 0.96900 * b2 + white * 0.1538520
        b3 = 0.86650 * b3 + white * 0.3104856
        b4 = 0.55000 * b4 + white * 0.5329522
        b5 = -0.7616 * b5 - white * 0.0168980
        data[i] = (b0 + b1 + b2 + b3 + b4 + b5 + b6 + white * 0.5362) * 0.045
        b6 = white * 0.115926
      }

      const src = ctx.createBufferSource()
      src.buffer = buffer
      src.loop = true

      const filter = ctx.createBiquadFilter()
      filter.type = "lowpass"
      filter.frequency.value = 1100

      const g = ctx.createGain()
      g.gain.setValueAtTime(0.0001, ctx.currentTime)
      g.gain.linearRampToValueAtTime(0.28, ctx.currentTime + 0.4)

      src.connect(filter)
      filter.connect(g)
      g.connect(ctx.destination)
      src.start()
      source = src
      gain = g
    },
    stop() {
      if (!source || !gain) return
      const ctx = audioContext()
      const currentSrc = source
      const currentGain = gain
      source = null
      gain = null
      if (ctx) {
        currentGain.gain.cancelScheduledValues(ctx.currentTime)
        currentGain.gain.linearRampToValueAtTime(0.0001, ctx.currentTime + 0.25)
        window.setTimeout(() => {
          try { currentSrc.stop() } catch { /* ignore */ }
          currentSrc.disconnect()
          currentGain.disconnect()
        }, 280)
      } else {
        try { currentSrc.stop() } catch { /* ignore */ }
      }
    },
    isRunning() {
      return source !== null
    },
  }
}
