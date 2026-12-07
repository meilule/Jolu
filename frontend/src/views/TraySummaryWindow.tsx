import { useEffect, useLayoutEffect, useRef, useState } from "react"
import { EVENTS } from "@/lib/events"
import { invoke } from "@tauri-apps/api/core"
import { useI18n } from "@/i18n"
import { TrayTooltip } from "@/components/tray/TrayMenu"
import { isTauri, listenEvent } from "@/lib/api"

interface Summary {
  connection: string
  quotas: { key: string; value: string }[]
  updated_at: number | null
  message: string
}

/**
 * 托盘悬停摘要。离开图标后窗口由后端隐藏保温、稍后才销毁；
 * 再次悬停时收到 tray-summary-open，重读摘要并按新内容定位显示，隐藏期间不轮询。
 */
export function TraySummaryWindow() {
  const { t, locale } = useI18n()
  const root = useRef<HTMLDivElement>(null)
  const isOpenRef = useRef(true)
  const [summary, setSummary] = useState<Summary | null>(null)
  const [loadFailed, setLoadFailed] = useState(false)
  /** 每次打开递增：内容提交到 DOM 后再按实际尺寸定位并显示 */
  const [opened, setOpened] = useState(0)
  const fit = () => {
    const box = root.current?.getBoundingClientRect()
    if (!box) return
    void invoke("tray_summary_fit", { width: box.width, height: box.height }).catch(() => {})
  }
  useEffect(() => {
    if (!isTauri) return
    let active = true
    let timer: number | null = null
    const load = () => invoke<Summary>("tray_summary_get")
      .then((value) => { if (active) { setSummary(value); setLoadFailed(false) } })
      .catch(() => { if (active) setLoadFailed(true) })
    const stop = () => {
      isOpenRef.current = false
      if (timer !== null) window.clearInterval(timer)
      timer = null
    }
    const open = () => {
      stop()
      isOpenRef.current = true
      void load().then(() => { if (active) setOpened((value) => value + 1) })
      timer = window.setInterval(load, 5000)
    }
    open()
    const offs: Array<() => void> = []
    const listen = (promise: Promise<() => void>) => void promise.then((off) => { if (active) offs.push(off); else off() }).catch(() => {})
    listen(listenEvent(EVENTS.TRAY_SUMMARY_OPEN, open))
    listen(listenEvent(EVENTS.TRAY_SUMMARY_CLOSE, stop))
    return () => { active = false; stop(); offs.forEach((off) => off()) }
  }, [])
  useEffect(() => {
    if (!isTauri || !isOpenRef.current) return
    let active = true
    void invoke<Summary>("tray_summary_get")
      .then((value) => { if (active) { setSummary(value); setLoadFailed(false) } })
      .catch(() => { if (active) setLoadFailed(true) })
    return () => { active = false }
  }, [locale])
  // 保温窗口重新打开时内容尺寸可能不变，ResizeObserver 不会回调，这里主动定位并显示一次。
  useLayoutEffect(() => { if (opened > 0) fit() }, [opened])
  useEffect(() => {
    if (!isTauri || !root.current) return
    const observer = new ResizeObserver(([entry]) => {
      void invoke("tray_summary_fit", { width: entry.borderBoxSize[0].inlineSize, height: entry.borderBoxSize[0].blockSize }).catch(() => {})
    })
    observer.observe(root.current)
    return () => observer.disconnect()
  }, [])
  const connection = loadFailed
    ? t("摘要暂不可用")
    : summary?.connection ?? t("未选择连接")
  const quotas = loadFailed ? [] : (summary?.quotas ?? [])
  const message = loadFailed
    ? t("请在主面板查看连接状态")
    : summary
      ? summary.message
      : t("尚无额度数据")
  const age = !loadFailed && summary?.updated_at != null
    ? Math.max(0, Math.floor((Date.now() - summary.updated_at) / 60000))
    : null
  const rel = age === null ? null : age === 0 ? t("刚刚") : t("{age} 分钟前", { age })
  const updated = rel === null
    ? message
    : message
      ? t("最近更新 {time} · {message}", { time: rel, message })
      : t("最近更新 {time}", { time: rel })
  return <div ref={root} className="w-fit p-3"><TrayTooltip app="Jolu" connection={connection} quotas={quotas} updated={updated} /></div>
}
