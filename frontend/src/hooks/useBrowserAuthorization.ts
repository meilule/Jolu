import { t } from "@/i18n"
import { type LoginDetectionDto } from "@/lib/api"
import { providersApi } from "@/lib/providersApi"
import { useCallback,useEffect,useRef,useState } from "react"

/** 授权 ID 不是凭证；换平台、换区域、关闭时取消，迟到结果不能覆盖当前草稿。 */
export function useBrowserAuthorization(platform: string, edition: string, enabled: boolean) {
  const revision = useRef(0)
  const id = useRef<string | null>(null)
  const busy = useRef(false)
  const [pending, setPending] = useState(false)
  const [detection, setDetection] = useState<LoginDetectionDto | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [message, setMessage] = useState<string | null>(null)
  /** 等待期间的官方授权链接：浏览器没弹出时给用户复制。授权结束即清空。 */
  const [loginUrl, setLoginUrl] = useState<string | null>(null)
  const supported = ["workbuddy", "qoder", "trae", "claude", "codex", "gemini", "grok", "opencode", "zcode", "croli", "mimo", "minimax", "codearts"].includes(platform)

  const release = useCallback(() => {
    ++revision.current
    busy.current = false
    const current = id.current
    id.current = null
    if (current) void providersApi.cancelBrowserAuthorization(current).catch(() => {})
  }, [])
  const cancel = useCallback(() => {
    release()
    setPending(false)
    setDetection(null)
    setError(null)
    setMessage(null)
    setLoginUrl(null)
  }, [release])

  useEffect(() => {
    cancel()
    return release
  }, [platform, edition, enabled, cancel, release])

  const start = async () => {
    if (!enabled || !supported || busy.current) return
    release()
    const request = revision.current
    busy.current = true
    setPending(true)
    setDetection(null)
    setError(null)
    setMessage(null)
    setLoginUrl(null)
    try {
      const current = await providersApi.startBrowserAuthorization(platform, edition)
      if (request !== revision.current) { void providersApi.cancelBrowserAuthorization(current).catch(() => {}); return }
      id.current = current
      while (request === revision.current) {
        const status = await providersApi.browserAuthorizationStatus(current)
        if (request !== revision.current) return
        if (status.state === "ready" && status.detection?.found) { setDetection(status.detection); return }
        if (status.state !== "waiting") throw new Error(status.message ?? t("授权未完成，请重新发起"))
        setMessage(status.message)
        setLoginUrl(status.login_url ?? null)
        await new Promise(resolve => window.setTimeout(resolve, 2_000))
      }
    } catch (reason) {
      if (request === revision.current) setError(String(reason))
    } finally {
      if (request === revision.current) { busy.current = false; setPending(false); setLoginUrl(null) }
    }
  }

  const save = async (name: string, serve = true) => {
    if (!id.current || !detection?.found) throw new Error(t("浏览器授权尚未验证通过"))
    return providersApi.saveBrowserConnection(id.current, name, serve)
  }
  return { pending, detection, error, message, loginUrl, supported, start, cancel, save }
}
