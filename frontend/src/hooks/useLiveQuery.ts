import { isTauri } from "@/lib/api"
import { queryCache } from "@/lib/queryCache"
import { useCallback,useEffect,useRef,useState } from "react"

export interface LiveQuery<T> {
  data: T | null
  loading: boolean
  error: string | null
  refreshing: boolean
  isPlaceholderData: boolean
  revalidate: () => void
  refresh: () => void
}

/** 同一 key 刷新保留数据。分页可通过完整筛选条件组成的 placeholderKey 共享占位。 */
export function useLiveQuery<T>(key: string, load: () => Promise<T>, demo: () => T, enabled = true, staleTimeMs = 0, placeholderKey?: string): LiveQuery<T> {
  const [result, setResult] = useState(() => ({ key, placeholderKey, data: queryCache.get<T>(key) }))
  const cached = queryCache.get<T>(key)
  const ownData = result.key === key ? result.data : cached
  const isPlaceholderData = ownData === null && placeholderKey !== undefined
    && result.placeholderKey === placeholderKey && result.data !== null && result.key !== key
  const data = isPlaceholderData ? result.data : ownData
  const [request, setRequest] = useState<{ key: string; loading: boolean; error: string | null }>({ key, loading: isTauri, error: null })
  const [refreshing, setRefreshing] = useState(false)
  const [tick, setTick] = useState(0)
  const loadRef = useRef(load)
  const demoRef = useRef(demo)
  loadRef.current = load
  demoRef.current = demo
  const revision = useRef(0)
  const lastTick = useRef(tick)
  const inFlight = useRef(false)
  const queued = useRef(false)

  useEffect(() => {
    const current = ++revision.current
    const manualRevalidate = lastTick.current !== tick
    lastTick.current = tick
    inFlight.current = false
    queued.current = false
    if (!manualRevalidate) setRefreshing(false)
    const cleanup = () => {
      revision.current++
      inFlight.current = false
      queued.current = false
    }
    if (!enabled) {
      setRequest({ key, loading: false, error: null })
      return cleanup
    }
    const entry = queryCache.getEntry<T>(key)
    if (entry !== null) setResult({ key, placeholderKey, data: entry.value })
    setRequest({ key, loading: true, error: null })
    if (!isTauri) {
      const value = demoRef.current()
      queryCache.set(key, value)
      setResult({ key, placeholderKey, data: value })
      setRequest({ key, loading: false, error: null })
      return cleanup
    }
    if (!manualRevalidate && staleTimeMs > 0 && entry !== null && Date.now() - entry.at < staleTimeMs) {
      setRequest({ key, loading: false, error: null })
      return cleanup
    }
    inFlight.current = true
    const loader = loadRef.current
    Promise.resolve().then(loader).then((value) => {
      if (current !== revision.current) return
      queryCache.set(key, value)
      setResult({ key, placeholderKey, data: value })
      setRequest({ key, loading: true, error: null })
    }).catch((reason: unknown) => {
      if (current !== revision.current) return
      setRequest({ key, loading: true, error: reason instanceof Error ? reason.message : String(reason) })
    }).finally(() => {
      if (current !== revision.current) return
      inFlight.current = false
      setRequest((previous) => ({ ...previous, loading: false }))
      if (queued.current) {
        queued.current = false
        setTick((value) => value + 1)
      } else setRefreshing(false)
    })
    return cleanup
  }, [key, tick, enabled, staleTimeMs, placeholderKey])

  const revalidate = useCallback(() => {
    if (inFlight.current) queued.current = true
    else setTick((value) => value + 1)
  }, [])
  const refresh = useCallback(() => {
    setRefreshing(true)
    revalidate()
  }, [revalidate])
  return {
    data, loading: enabled && isTauri && (request.key !== key || request.loading),
    refreshing: enabled && request.key === key && refreshing,
    error: enabled && request.key === key ? request.error : null,
    isPlaceholderData, revalidate, refresh,
  }
}
