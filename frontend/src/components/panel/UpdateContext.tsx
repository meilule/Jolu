import { useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react"
import { EVENTS, type UpdateStateDto } from "@/lib/events"
import { api, invoke, isTauri, listenEvent, type UpdateCheckDto } from "@/lib/api"
import { i18nKey, t, useI18n } from "@/i18n"
import {
  UPDATES_ENABLED,
  isUpdateRelevant,
  needsDownload,
  readDismissedVersion,
  writeDismissedVersion,
  type UpdateInfo,
  type UpdatePhase,
  type UpdateProgress,
} from "@/lib/updateState"
import { UpdateContext, type UpdateContextValue } from "./UpdateContextBase"

/**
 * 更新状态（§更新，画布 17）。
 *
 * 自动检查定时器和后台下载由 Rust 端（`commands/updater.rs` + `app/background.rs`）驱动，
 * 主窗口隐藏或挂起期间仍持续工作；前端通过 `update-state-changed` / `update-download-progress`
 * 事件与 `app_update_state` 快照同步状态，并保留手动检查、下载、取消与安装交互。
 * 浏览器预览（非 Tauri）走内置模拟流程，便于对照画布验收交互。
 *
 * Context 对象在 ./UpdateContextBase（独立文件，防 HMR 实例分裂），
 * 这里 re-export 保持既有 import 路径不变。
 */

export { UpdateContext }
export type { UpdateContextValue }

const MOCK_INFO: UpdateInfo = {
  currentVersion: "0.1.0",
  availableVersion: "0.2.0",
  notes: i18nKey("灵动岛新增会话耗时角标；修复代理转发偶发中断；连接管理支持批量导入。"),
  pubDate: "2026-09-18",
}

const MOCK_TOTAL = 18.2 * 1024 * 1024

function formatServerError(reason: string | null, kind: UpdateStateDto["error_kind"]): string | null {
  if (!reason) return null
  if (kind === "download") return t("下载更新失败：{reason}", { reason })
  if (kind === "check") return t("检查更新失败：{reason}", { reason })
  if (kind === "cancel") return t("取消下载失败：{reason}", { reason })
  if (kind === "install") return t("安装更新失败：{reason}", { reason })
  return reason
}

export function UpdateProvider({ children }: { children: ReactNode }) {
  useI18n()
  const [phase, setPhaseState] = useState<UpdatePhase>("idle")
  const [info, setInfo] = useState<UpdateInfo | null>(null)
  const [progress, setProgress] = useState<UpdateProgress>({ downloaded: 0, total: null })
  const [dismissed, setDismissed] = useState<string | null>(() => readDismissedVersion())
  const [error, setError] = useState<string | null>(null)
  const [dialogOpen, setDialogOpen] = useState(false)
  const cancelRequested = useRef(false)
  /** 下载或安装进行中（两者在后端互斥） */
  const busy = useRef(false)
  const checking = useRef(false)
  /** 异步回调读取阶段用 ref 避免闭包拿到旧值 */
  const phaseRef = useRef<UpdatePhase>("idle")
  /** 已下载并校验的安装包版本；有更高版本时据此决定重新下载 */
  const preparedVersion = useRef<string | null>(null)
  const timers = useRef<number[]>([])

  useEffect(() => () => timers.current.forEach((timer) => window.clearTimeout(timer)), [])

  const setPhase = useCallback((next: UpdatePhase) => {
    phaseRef.current = next
    setPhaseState(next)
  }, [])

  const applyCheck = useCallback((dto: UpdateCheckDto) => {
    if (!dto.available) {
      // 已下载的安装包仍可安装，不因一次检查结果把绿灯熄掉
      if (phaseRef.current !== "downloaded") setInfo(null)
      return false
    }
    setInfo({
      currentVersion: dto.current_version,
      availableVersion: dto.available_version,
      notes: dto.notes,
      pubDate: dto.pub_date,
    })
    return true
  }, [])

  const applyServerState = useCallback((snap: UpdateStateDto) => {
    if (!snap || typeof snap.phase !== "string") return
    const nextPhase = snap.phase
    if (nextPhase === "idle" && cancelRequested.current) {
      cancelRequested.current = false
      setDialogOpen(false)
    }
    setPhase(nextPhase)
    if (snap.info) {
      setInfo({
        currentVersion: snap.info.current_version,
        availableVersion: snap.info.available_version,
        notes: snap.info.notes,
        pubDate: snap.info.pub_date,
      })
    } else if (nextPhase !== "downloaded") {
      setInfo(null)
    }
    preparedVersion.current = snap.prepared_version
    if (nextPhase !== "downloading" || snap.progress.downloaded > 0) {
      setProgress({ downloaded: snap.progress.downloaded, total: snap.progress.total })
    }
    setError(formatServerError(snap.error, snap.error_kind))
    busy.current = nextPhase === "downloading" || nextPhase === "installing"
    checking.current = nextPhase === "checking"
  }, [setPhase])

  /** 下载并校验安装包；不打开对话框，进度在页头按钮与对话框（若已打开）中显示 */
  const download = useCallback(() => {
    if (busy.current) return
    busy.current = true
    cancelRequested.current = false
    preparedVersion.current = null
    setPhase("downloading")
    setError(null)
    if (!isTauri) {
      // 预览：模拟下载，完成后等待用户点击安装。
      setProgress({ downloaded: 0, total: MOCK_TOTAL })
      const step = 2 * 1024 * 1024
      const tick = (downloaded: number) => {
        if (cancelRequested.current) return
        setProgress({ downloaded: Math.min(downloaded, MOCK_TOTAL), total: MOCK_TOTAL })
        if (downloaded < MOCK_TOTAL) {
          timers.current.push(window.setTimeout(() => tick(downloaded + step), 120))
        } else {
          preparedVersion.current = MOCK_INFO.availableVersion
          setPhase("downloaded")
          busy.current = false
        }
      }
      timers.current.push(window.setTimeout(() => tick(step), 200))
      return
    }
    setProgress({ downloaded: 0, total: null })
    void api.downloadAppUpdate()
      .then((dto) => {
        applyCheck(dto)
        preparedVersion.current = dto.available_version
        setPhase("downloaded")
      })
      .catch((reason) => {
        if (cancelRequested.current || String(reason).includes(t("更新下载已取消")) || String(reason).includes(/* i18n-ignore */ "更新下载已取消")) {
          cancelRequested.current = false
          setError(null)
          setPhase("idle")
          setDialogOpen(false)
        } else {
          // 后台下载失败不打扰：按钮提示可重试，下次定时检查也会自动重试
          setError(t("下载更新失败：{reason}", { reason: String(reason) }))
          setPhase("downloadError")
        }
      })
      .finally(() => {
        busy.current = false
      })
  }, [applyCheck, setPhase])

  const checkNow = useCallback(async () => {
    if (!UPDATES_ENABLED) return false
    // 下载或安装进行中：已经知道有新版本，不重复请求
    if (busy.current || checking.current) return phaseRef.current !== "idle" && phaseRef.current !== "checking"
    checking.current = true
    if (phaseRef.current === "idle") {
      setPhase("checking")
      setError(null)
    }
    let dto: UpdateCheckDto
    try {
      dto = isTauri
        ? await api.checkAppUpdate()
        : {
          // 预览：按画布示例固定给出 v0.2.0
          available: true,
          current_version: MOCK_INFO.currentVersion,
          available_version: MOCK_INFO.availableVersion,
          notes: MOCK_INFO.notes ? t(MOCK_INFO.notes) : null,
          pub_date: MOCK_INFO.pubDate ?? null,
        }
    } catch (reason) {
      if (phaseRef.current === "checking") setError(t("检查更新失败：{reason}", { reason: String(reason) }))
      throw reason
    } finally {
      checking.current = false
      if (phaseRef.current === "checking") setPhase("idle")
    }
    const available = applyCheck(dto)
    if (available && needsDownload(phaseRef.current, preparedVersion.current, dto.available_version)) download()
    return available || phaseRef.current === "downloaded"
  }, [applyCheck, download, setPhase])

  /** 打开进度对话框；未下载或下载失败时同时开始下载 */
  const startDownload = useCallback(() => {
    setDialogOpen(true)
    const current = phaseRef.current
    if (current === "downloaded" || current === "downloading" || current === "installing") return
    download()
  }, [download])

  const closeDialog = useCallback(() => {
    if (busy.current) return
    setDialogOpen(false)
    if (phaseRef.current === "downloadError" || phaseRef.current === "ready") setPhase("idle")
  }, [setPhase])

  const cancelDownload = useCallback(() => {
    if (phaseRef.current !== "downloading") return
    cancelRequested.current = true
    if (!isTauri) {
      timers.current.forEach((timer) => window.clearTimeout(timer))
      timers.current = []
      busy.current = false
      setPhase("idle")
      setDialogOpen(false)
      return
    }
    void api.cancelAppUpdateDownload().catch((reason) => {
      cancelRequested.current = false
      setError(t("取消下载失败：{reason}", { reason: String(reason) }))
    })
  }, [setPhase])

  /** 用已下载的安装包进入安装界面；失败（如有运行中的自动化任务）时打开对话框说明原因 */
  const installDownloaded = useCallback(() => {
    if (busy.current || phaseRef.current !== "downloaded") return
    busy.current = true
    setError(null)
    setPhase("installing")
    if (!isTauri) {
      timers.current.push(window.setTimeout(() => {
        setPhase("ready")
        busy.current = false
      }, 900))
      return
    }
    void api.installDownloadedUpdate()
      .then(() => setPhase("ready"))
      .catch((reason) => {
        setError(t("安装更新失败：{reason}", { reason: String(reason) }))
        setPhase("downloaded")
        setDialogOpen(true)
      })
      .finally(() => { busy.current = false })
  }, [setPhase])

  /** 页头与设置页的版本按钮：已下载直接安装，其余情况打开进度对话框 */
  const openUpdate = useCallback(() => {
    if (phaseRef.current === "downloaded") installDownloaded()
    else startDownload()
  }, [installDownloaded, startDownload])

  const dismiss = useCallback(() => {
    if (!info) return
    writeDismissedVersion(info.availableVersion)
    setDismissed(info.availableVersion)
  }, [info])

  // 订阅 Rust 后台更新状态与下载进度；主窗口首次挂载或从隐藏/挂起恢复可见时立即对齐一次快照
  useEffect(() => {
    if (!UPDATES_ENABLED || !isTauri) return
    let stopped = false
    const offs: Array<() => void> = []
    const sync = () => {
      void invoke<UpdateStateDto>("app_update_state")
        .then((snap) => {
          if (!stopped && snap && typeof snap.phase === "string") applyServerState(snap)
        })
        .catch(() => {})
    }
    const onVisibility = () => {
      if (document.visibilityState === "visible") sync()
    }
    void listenEvent(EVENTS.UPDATE_STATE_CHANGED, (snap) => {
      if (!stopped) applyServerState(snap)
    }).then((unsub) => {
      if (stopped) unsub()
      else offs.push(unsub)
    }).catch(() => {})
    void listenEvent(EVENTS.UPDATE_DOWNLOAD_PROGRESS, (p) => {
      if (!stopped) setProgress({ downloaded: p.downloaded, total: p.total })
    }).then((unsub) => {
      if (stopped) unsub()
      else offs.push(unsub)
    }).catch(() => {})
    sync()
    document.addEventListener("visibilitychange", onVisibility)
    return () => {
      stopped = true
      document.removeEventListener("visibilitychange", onVisibility)
      offs.forEach((off) => off())
    }
  }, [applyServerState])

  const value = useMemo<UpdateContextValue>(
    () => ({
      dialogOpen,
      closeDialog,
      cancelDownload,
      phase,
      info,
      progress,
      visible:
        (phase === "idle" || phase === "available") && isUpdateRelevant(info?.availableVersion ?? null, dismissed),
      error,
      checkNow,
      startDownload,
      installDownloaded,
      openUpdate,
      dismiss,
    }),
    [dialogOpen, closeDialog, cancelDownload, phase, info, progress, dismissed, error, checkNow, startDownload, installDownloaded, openUpdate, dismiss],
  )

  return <UpdateContext.Provider value={value}>{children}</UpdateContext.Provider>
}

export function useUpdate(): UpdateContextValue {
  const value = useContext(UpdateContext)
  if (!value) throw new Error(t("useUpdate 必须在 UpdateProvider 内使用"))
  return value
}
