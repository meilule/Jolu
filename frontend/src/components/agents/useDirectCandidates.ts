import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { isTauri } from "@/lib/api"
import type { AgentRow } from "@/lib/agentPage"
import {
  directWiringApi,
  type DirectAgentSnapshot,
  type DirectCandidateDto,
  type DirectWiringAppliedDto,
} from "@/lib/directWiringApi"
import { gatewayApi, type GatewayStatusDto } from "@/lib/gatewayApi"

/**
 * 统一管理所有直连 Agent 的候选列表与已写入配置快照：
 * - 支持 `AgentsView` 级预热快照与组件挂载批量预热（单次 Rust WAL 并发读）；
 * - 切工具时同步命中帧 0 缓存，零加载态闪屏；悬停未缓存工具时提前预取。
 */
export function useDirectCandidates({
  directRows,
  targetAgent,
  activeRow,
  currentDirectConnId,
  status,
  prefetchedSnapshots,
}: {
  directRows: AgentRow[]
  targetAgent: string | null
  activeRow: AgentRow | null
  currentDirectConnId: string
  status: GatewayStatusDto | null
  prefetchedSnapshots?: Record<string, DirectAgentSnapshot> | null
}) {
  const candidatesCacheRef = useRef<Map<string, DirectCandidateDto[]>>(new Map())
  const appliedCacheRef = useRef<Map<string, DirectWiringAppliedDto | null>>(new Map())
  const inflightPrefetchRef = useRef<Set<string>>(new Set())
  const targetAgentRef = useRef<string | null>(targetAgent)
  targetAgentRef.current = targetAgent

  const [candidatesByAgent, setCandidatesByAgent] = useState<{ agent: string | null; list: DirectCandidateDto[] }>({
    agent: null,
    list: [],
  })
  const [appliedByAgent, setAppliedByAgent] = useState<{ agent: string | null; value: DirectWiringAppliedDto | null }>({
    agent: null,
    value: null,
  })
  const [loading, setLoading] = useState(false)
  const [showSpinner, setShowSpinner] = useState(false)

  const directAgentIdsKey = useMemo(() => directRows.map((row) => row.agent).join(","), [directRows])

  useEffect(() => {
    if (!prefetchedSnapshots) return
    for (const [agentId, snap] of Object.entries(prefetchedSnapshots)) {
      candidatesCacheRef.current.set(agentId, snap.candidates)
      appliedCacheRef.current.set(agentId, snap.applied)
    }
    if (targetAgent && prefetchedSnapshots[targetAgent]) {
      setCandidatesByAgent({ agent: targetAgent, list: prefetchedSnapshots[targetAgent].candidates })
      setAppliedByAgent({ agent: targetAgent, value: prefetchedSnapshots[targetAgent].applied })
    }
  }, [prefetchedSnapshots, targetAgent])

  const prefetchSingleAgent = useCallback((agentId: string) => {
    if (!isTauri || !agentId || candidatesCacheRef.current.has(agentId) || inflightPrefetchRef.current.has(agentId)) return
    inflightPrefetchRef.current.add(agentId)
    void Promise.all([
      directWiringApi.candidates(agentId).catch(() => null),
      gatewayApi.wiringApplied(agentId).catch(() => null),
    ])
      .then(([list, app]) => {
        if (!list) return
        candidatesCacheRef.current.set(agentId, list)
        appliedCacheRef.current.set(agentId, app)
        if (targetAgentRef.current === agentId) {
          setCandidatesByAgent({ agent: agentId, list })
          setAppliedByAgent({ agent: agentId, value: app })
        }
      })
      .finally(() => { inflightPrefetchRef.current.delete(agentId) })
  }, [])

  useEffect(() => {
    if (!isTauri || !directAgentIdsKey) return
    const ids = directAgentIdsKey.split(",").filter(Boolean)
    if (ids.length === 0) return
    let alive = true
    void directWiringApi
      .prefetch(ids)
      .then((snapshots) => {
        if (!alive || !snapshots) return
        for (const [agentId, snap] of Object.entries(snapshots)) {
          candidatesCacheRef.current.set(agentId, snap.candidates)
          appliedCacheRef.current.set(agentId, snap.applied)
        }
        const cur = targetAgentRef.current
        if (cur && snapshots[cur]) {
          setCandidatesByAgent({ agent: cur, list: snapshots[cur].candidates })
          setAppliedByAgent({ agent: cur, value: snapshots[cur].applied })
        }
      })
      .catch(() => {
        if (!alive) return
        for (const id of ids) {
          if (id !== targetAgentRef.current) prefetchSingleAgent(id)
        }
      })
    return () => { alive = false }
  }, [directAgentIdsKey, status, prefetchSingleAgent])

  useEffect(() => {
    if (!isTauri || !targetAgent) {
      setCandidatesByAgent({ agent: null, list: [] })
      setAppliedByAgent({ agent: null, value: null })
      return
    }
    let alive = true
    const preSnap = prefetchedSnapshots?.[targetAgent]
    const cachedList = candidatesCacheRef.current.get(targetAgent) ?? preSnap?.candidates
    const cachedApplied = appliedCacheRef.current.has(targetAgent)
      ? (appliedCacheRef.current.get(targetAgent) ?? null)
      : (preSnap?.applied ?? null)
    if (cachedList !== undefined) {
      setCandidatesByAgent({ agent: targetAgent, list: cachedList })
      setAppliedByAgent({ agent: targetAgent, value: cachedApplied })
      setLoading(false)
    } else {
      setLoading(true)
    }
    Promise.all([
      directWiringApi.candidates(targetAgent).catch(() => [] as DirectCandidateDto[]),
      gatewayApi.wiringApplied(targetAgent).catch(() => null),
    ])
      .then(([list, app]) => {
        candidatesCacheRef.current.set(targetAgent, list)
        appliedCacheRef.current.set(targetAgent, app)
        if (alive) {
          setCandidatesByAgent({ agent: targetAgent, list })
          setAppliedByAgent({ agent: targetAgent, value: app })
        }
      })
      .finally(() => { if (alive) setLoading(false) })
    return () => { alive = false }
  }, [targetAgent, status, currentDirectConnId, activeRow?.wiring?.wired, activeRow?.wiring?.drift])

  const preSnap = targetAgent ? prefetchedSnapshots?.[targetAgent] : undefined
  const cachedCandidates = targetAgent
    ? (candidatesCacheRef.current.get(targetAgent) ?? preSnap?.candidates)
    : undefined
  const candidatesReady = Boolean(
    targetAgent && (candidatesByAgent.agent === targetAgent || cachedCandidates !== undefined),
  )
  const candidates = candidatesByAgent.agent === targetAgent
    ? candidatesByAgent.list
    : (cachedCandidates ?? [])
  const applied = appliedByAgent.agent === targetAgent
    ? appliedByAgent.value
    : (targetAgent && appliedCacheRef.current.has(targetAgent)
      ? (appliedCacheRef.current.get(targetAgent) ?? null)
      : (preSnap?.applied ?? null))

  useEffect(() => {
    if (candidatesReady) {
      setShowSpinner(false)
      return
    }
    const timer = window.setTimeout(() => setShowSpinner(true), 150)
    return () => window.clearTimeout(timer)
  }, [candidatesReady, targetAgent])

  const isInitialLoading = !candidatesReady || (loading && candidates.length === 0)

  return {
    candidates,
    applied,
    isInitialLoading,
    showSpinner,
    prefetchSingleAgent,
  }
}
