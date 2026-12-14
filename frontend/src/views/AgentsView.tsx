import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { createPortal } from "react-dom"
import { invoke, isTauri, listenEvent } from "@/lib/api"
import { EVENTS } from "@/lib/events"
import { DIRECT_CAPABLE_AGENTS, directWiringApi, type DirectAgentSnapshot, type DirectWiringAppliedDto } from "@/lib/directWiringApi"
import { useLatestGate } from "@/hooks/useLatestGate"
import { gatewayApi, type AgentDiscoveryDto, type CatalogModelDto, type CustomAgentDto, type CustomAgentInputDto, type GatewayStatusDto, type ProfileDto, type WiringPreviewDto } from "@/lib/gatewayApi"
import { pageSnapshotsApi, type AgentsCoreSnapshotDto } from "@/lib/pageSnapshotsApi"
import { SNAPSHOT_CACHE_KEYS } from "@/lib/pagePrefetch"
import { queryCache } from "@/lib/queryCache"
import type { RoutingGroupDto } from "@/components/gateway/routingGroups"
import { settingsApi, type AgentVersionRow } from "@/lib/settingsApi"
import { canRunAgentUpdate, formatAgentUpdateToast, formatVersionTag } from "@/lib/opsSettings"
import { buildAgentRows, canDirectWireRow, customAgentRow, isCustomAgent, isDirectWiredRow, readHidden, writeHidden, type AgentFilter, type AgentRow } from "@/lib/agentPage"
import { wiredCount } from "@/lib/gatewayPage"
import { isPortBindError, portChangeSuccessText } from "@/lib/gatewayPort"
import { emptyTierDraft, TIERS, tierDraftFrom, tierModelsFrom, type TierDraft } from "@/lib/tierModels"
import type { MainPage } from "@/lib/mainNavigation"
import { useToast } from "@/components/ui/Toast"
import { useI18n, translateDynamic } from "@/i18n"
import { DURATION, EASE, m, Presence, useEffectiveReducedMotion } from "@/motion"
import { Button, ConfirmDialog, PageActions, PageTabs, Tabs } from "@/ui"
import { AgentDirectory } from "@/components/agents/AgentList"
import { AgentDetail } from "@/components/agents/AgentDetail"
import { DirectSwitchStage } from "@/components/agents/DirectSwitchStage"
import { CustomAgentDialog, CustomAgentPanel } from "@/components/agents/CustomAgentPanel"
import { DEFAULT_AGENT_VIEW_ID, listAgentViewExtensions, type AgentSceneProps, type AgentSwitchOption } from "@/components/agents/agentScene"
import { GatewayPortDialog } from "@/components/gateway/GatewayPortDialog"

type Confirm = { title: string; description: string; label: string; danger?: boolean; work: () => Promise<boolean | void> }
type PortModal = { reason: string; retry: () => void }
type AgentMainTab = "direct" | "relay"
const AGENT_TAB_KEY = "jolu:agent:main-tab"
let lastCore: AgentsCoreSnapshotDto | null = null
let lastDiscovery: AgentDiscoveryDto[] | null = null
let lastVersions: AgentVersionRow[] = []

export function AgentsView({
  active = true,
  visible = true,
  onNavigate,
  onOpenPool,
}: {
  active?: boolean
  visible?: boolean
  onNavigate: (page: MainPage) => void
  onOpenPool?: () => void
}) {
  const { t, locale } = useI18n()
  const toast = useToast()
  const warmCore = lastCore ?? queryCache.get<AgentsCoreSnapshotDto>(SNAPSHOT_CACHE_KEYS.agents)
  const warmDiscovery = lastDiscovery ?? queryCache.get<AgentDiscoveryDto[]>(SNAPSHOT_CACHE_KEYS.agentsDiscovery)
  const [status, setStatus] = useState<GatewayStatusDto | null>(() => warmCore?.status ?? null)
  const [discovery, setDiscovery] = useState<AgentDiscoveryDto[] | null>(() => warmDiscovery)
  const [versions, setVersions] = useState<AgentVersionRow[]>(() => lastVersions)
  const [directSnapshots, setDirectSnapshots] = useState<Record<string, DirectAgentSnapshot> | null>(() => warmCore?.direct_snapshots ?? null)
  const [catalog, setCatalog] = useState<CatalogModelDto[]>(() => warmCore?.catalog ?? [])
  const [groups, setGroups] = useState<RoutingGroupDto[]>(() => warmCore?.groups ?? [])
  const [profiles, setProfiles] = useState<ProfileDto[]>(() => warmCore?.profiles ?? [])
  const [routesByAgent, setRoutesByAgent] = useState<Record<string, number> | null>(() => warmCore?.routes_by_agent ?? null)
  const [longContext, setLongContext] = useState(() => warmCore?.long_context ?? "")
  const [effortLevel, setEffortLevel] = useState(() => warmCore?.effort_level ?? "")
  const [updatingAgent, setUpdatingAgent] = useState<string | null>(null)
  const [selected, setSelected] = useState<string | null>(null)
  const [tab, setTab] = useState<AgentMainTab>(() => {
    try {
      const saved = localStorage.getItem(AGENT_TAB_KEY)
      if (saved === "direct" || saved === "relay") return saved
    } catch { /* ignore */ }
    if (warmCore?.status.wiring.some((w) => w.is_direct_wired)) return "direct"
    if (warmCore && (!warmCore.status.enabled || warmCore.status.mode !== "relay")) return "direct"
    return "direct"
  })
  const [directAgent, setDirectAgent] = useState<string>(() => (
    warmCore?.status.wiring.find((w) => w.is_direct_wired)?.agent ?? "claude-code"
  ))
  const directAgentUserPicked = useRef(false)
  const selectDirectAgent = useCallback((agent: string) => {
    directAgentUserPicked.current = true
    setDirectAgent(agent)
  }, [])
  const [filter, setFilter] = useState<AgentFilter>("all")
  const [search, setSearch] = useState("")
  const [activeViewId, setActiveViewId] = useState<string>(DEFAULT_AGENT_VIEW_ID)
  const [hidden, setHidden] = useState<string[]>(() => readHidden())
  const [showHidden, setShowHidden] = useState(false)
  const [busy, setBusy] = useState(false)
  const [preview, setPreview] = useState<WiringPreviewDto | null>(null)
  const [previewError, setPreviewError] = useState<string | null>(null)
  const [applied, setApplied] = useState<DirectWiringAppliedDto | null>(() => lastCore?.claude_applied ?? null)
  const [mainModel, setMainModel] = useState(() => (lastCore?.claude_applied && lastCore.claude_applied.wiring_mode !== "direct" ? (lastCore.claude_applied.model ?? "").replace(/\[1m\]$/i, "") : ""))
  const [subagent, setSubagent] = useState(() => (lastCore?.claude_applied && lastCore.claude_applied.wiring_mode !== "direct" ? (lastCore.claude_applied.subagent_model ?? "") : ""))
  const [draft, setDraft] = useState<TierDraft>(() => (lastCore?.claude_applied && lastCore.claude_applied.wiring_mode !== "direct" ? tierDraftFrom(lastCore.claude_applied.tiers, lastCore.claude_applied.subagent_model) : emptyTierDraft()))
  const [confirm, setConfirm] = useState<Confirm | null>(null)
  const [portModal, setPortModal] = useState<PortModal | null>(null)
  const [customs, setCustoms] = useState<CustomAgentDto[]>(() => lastCore?.customs ?? [])
  const [customModel, setCustomModel] = useState("")
  const [adding, setAdding] = useState(false)
  const lock = useRef(false)
  const coreGate = useLatestGate()
  const detectGate = useLatestGate()

  const applyClaudeApplied = useCallback((value: DirectWiringAppliedDto | null) => {
    setApplied(value)
    if (value && value.wiring_mode !== "direct") {
      setMainModel((value.model ?? "").replace(/\[1m\]$/i, ""))
      setSubagent(value.subagent_model ?? "")
      setDraft(tierDraftFrom(value.tiers, value.subagent_model))
    }
  }, [])

  const loadCore = useCallback(async () => {
    if (!isTauri) return
    const isLatest = coreGate.begin()
    try {
      const snap = await pageSnapshotsApi.agentsCore(DIRECT_CAPABLE_AGENTS).catch(() => null)
      if (!isLatest()) return
      if (snap) {
        lastCore = snap
        queryCache.set(SNAPSHOT_CACHE_KEYS.agents, snap)
        setStatus(snap.status)
        setCatalog(snap.catalog)
        setGroups(snap.groups)
        setProfiles(snap.profiles)
        setRoutesByAgent(snap.routes_by_agent ?? null)
        setCustoms(snap.customs)
        setDirectSnapshots(snap.direct_snapshots)
        setLongContext(snap.long_context ?? "")
        setEffortLevel(snap.effort_level ?? "")
        applyClaudeApplied(snap.claude_applied ?? null)
        return
      }
      const [nextStatus, nextCatalog, nextGroups, nextProfiles, overview, settings, nextCustoms, nextDirect, nextApplied] = await Promise.all([
        gatewayApi.status(), gatewayApi.catalog(), gatewayApi.groupList().catch(() => [] as RoutingGroupDto[]),
        gatewayApi.profilesList().catch(() => []), gatewayApi.dayOverview().catch(() => null),
        invoke<{ claude_long_context?: string; claude_effort_level?: string }>("get_settings").catch(() => null),
        gatewayApi.customAgents().catch(() => [] as CustomAgentDto[]),
        directWiringApi.prefetch(DIRECT_CAPABLE_AGENTS).catch(() => null),
        gatewayApi.wiringApplied("claude-code").catch(() => null),
      ])
      if (!isLatest()) return
      const built: AgentsCoreSnapshotDto = {
        status: nextStatus, catalog: nextCatalog, groups: nextGroups, profiles: nextProfiles,
        routes_by_agent: overview?.by_agent ?? null, customs: nextCustoms,
        direct_snapshots: nextDirect ?? lastCore?.direct_snapshots ?? {}, claude_applied: nextApplied,
        long_context: settings?.claude_long_context ?? "", effort_level: settings?.claude_effort_level ?? "",
      }
      lastCore = built
      setStatus(built.status); setCatalog(built.catalog); setGroups(built.groups); setProfiles(built.profiles)
      setRoutesByAgent(built.routes_by_agent); setCustoms(built.customs)
      if (nextDirect) setDirectSnapshots(nextDirect)
      setLongContext(built.long_context); setEffortLevel(built.effort_level)
      applyClaudeApplied(built.claude_applied)
    } catch (error) {
      if (isLatest()) toast.danger(t("读取 Agent 状态失败"), String(error))
    }
  }, [toast, coreGate, t, applyClaudeApplied])

  const detect = useCallback(async (force = false) => {
    if (!isTauri) return
    const isLatest = detectGate.begin()
    await Promise.all([
      gatewayApi.agentDiscovery(force).catch(() => null).then((next) => { if (isLatest()) { lastDiscovery = next; if (next) queryCache.set(SNAPSHOT_CACHE_KEYS.agentsDiscovery, next); setDiscovery(next) } }),
      settingsApi.agentVersions({ checkLatest: true, force }).catch(() => [] as AgentVersionRow[]).then((next) => { if (isLatest()) { lastVersions = next; setVersions(next) } }),
    ])
  }, [detectGate])

  useEffect(() => {
    if (!active) return
    void loadCore()
    void detect()
    const timer = window.setInterval(() => { if (!document.hidden) void loadCore() }, 15_000)
    let disposed = false
    const offs: Array<() => void> = []
    const keep = (off: () => void) => { if (disposed) off(); else offs.push(off) }
    const reload = () => { void loadCore() }
    void listenEvent(EVENTS.GATEWAY_CATALOG_CHANGED, reload).then(keep)
    void listenEvent(EVENTS.CONNECTIONS_CHANGED, reload).then(keep)
    void listenEvent(EVENTS.GATEWAY_WIRING_CHANGED, reload).then(keep)
    return () => { window.clearInterval(timer); disposed = true; offs.forEach((off) => off()) }
  }, [active, loadCore, detect])

  const rows: AgentRow[] = useMemo(() => {
    if (!status) return [...customs.map(customAgentRow)]
    return [...buildAgentRows(status.wiring, discovery ?? [], applied?.model ?? null), ...customs.map(customAgentRow)]
  }, [status, discovery, applied, customs])

  useEffect(() => {
    if (directAgentUserPicked.current || !discovery) return
    const directCandidates = rows.filter((entry) => entry.supportsDirect)
    if (directCandidates.length === 0) return
    const current = directCandidates.find((entry) => entry.agent === directAgent)
    const currentOk = Boolean(
      current && (canDirectWireRow(current) || current.wiring?.is_direct_wired || current.wiring?.is_relay_wired),
    )
    if (currentOk) return
    const preferred =
      directCandidates.find((entry) => entry.wiring?.is_direct_wired)
      ?? directCandidates.find((entry) => canDirectWireRow(entry))
      ?? directCandidates[0]
    if (preferred && preferred.agent !== directAgent) {
      setDirectAgent(preferred.agent)
    }
  }, [rows, discovery, directAgent])
  const row = rows.find((entry) => entry.agent === selected) ?? null
  const wiredState = row?.group === "wired"
  const routing = Boolean(status?.enabled && status.mode === "relay")
  const handleTabChange = useCallback((next: string) => {
    const resolved: AgentMainTab = next === "relay" ? "relay" : "direct"
    setTab(resolved)
    try { localStorage.setItem(AGENT_TAB_KEY, resolved) } catch { /* ignore */ }
  }, [])
  const detailCustom = selected && isCustomAgent(selected) ? customs.find((entry) => entry.id === selected) ?? null : null
  const detailRow = selected && !detailCustom ? row : null
  const detailReady = Boolean(detailCustom || detailRow)
  const reducedMotion = useEffectiveReducedMotion()

  const run = useCallback(async (work: () => Promise<unknown>, ok?: string, rethrow = false, onPortError?: (reason: string) => void) => {
    if (lock.current) return false
    lock.current = true
    setBusy(true)
    try {
      const message = await work()
      if (ok) toast.success(typeof message === "string" && message ? message : ok)
      await loadCore()
      return true
    } catch (error) {
      if (onPortError && isPortBindError(error)) { onPortError(String(error)); return false }
      toast.danger(t("操作失败"), String(error))
      if (rethrow) throw error
      return false
    } finally { lock.current = false; setBusy(false) }
  }, [toast, loadCore, t])

  const syncDirect = useCallback(
    (target: AgentRow) => {
      const connId = target.wiring?.direct_connection_id
      if (!connId) return
      const isAuth = target.wiring?.direct_kind === "auth"
      void run(async () => {
        const currentApplied = isAuth
          ? null
          : await gatewayApi.wiringApplied(target.agent).catch(() => (target.agent === "claude-code" ? applied : null))
        const syncModel = isAuth ? null : (currentApplied?.model ?? null)
        const isClaudeSync = target.agent === "claude-code" && !isAuth && Boolean(syncModel)
        return directWiringApi.setDirect(
          target.agent,
          connId,
          syncModel,
          isClaudeSync ? (currentApplied?.subagent_model ?? null) : null,
          isClaudeSync ? (currentApplied?.tiers ?? null) : null,
        )
      }, t("已同步 {name} 直连配置", { name: target.name }))
    },
    [applied, run, t],
  )

  const sourceNotes = useMemo(() => buildSourceNotes(catalog, groups, t), [catalog, groups, locale, t])

  const previewModel = selected === "claude-code" && !wiredState ? mainModel : ""
  useEffect(() => {
    if (!isTauri || !selected || !row || row.group === "blocked") {
      setPreview(null)
      return
    }
    let alive = true
    setPreviewError(null)
    const request = isCustomAgent(selected)
      ? gatewayApi.customAgentPreview(selected, row.group === "wired" ? null : customModel || null)
      : gatewayApi.wiringPreview(selected, previewModel || null)
    request.then((value) => { if (alive) setPreview(value) }).catch((error) => { if (alive) { setPreview(null); setPreviewError(String(error)) } })
    return () => { alive = false }
  }, [selected, row?.group, previewModel, customModel, status, customs])

  useEffect(() => {
    if (!selected) return
    const closeOnEscape = (event: KeyboardEvent) => { if (event.key === "Escape" && !confirm) setSelected(null) }
    window.addEventListener("keydown", closeOnEscape)
    return () => window.removeEventListener("keydown", closeOnEscape)
  }, [selected, confirm])

  const ensureRouting = async () => { if (!routing) await gatewayApi.setMode("relay", status?.default_connection ?? null) }
  const tiersFor = (nextDraft: TierDraft, main: string, sub: string) => tierModelsFrom(nextDraft, main, sub) ?? undefined

  const doWire = (agent: string) => {
    const name = rows.find((entry) => entry.agent === agent)?.name ?? agent
    const claude = agent === "claude-code"
    void run(
      async () => { await ensureRouting(); return gatewayApi.setWiring(agent, true, claude ? mainModel || null : null, claude ? subagent || null : null, claude ? tiersFor(draft, mainModel, subagent) : undefined) },
      t("已接入 {name}", { name }), false, (reason) => setPortModal({ reason, retry: () => doWire(agent) }),
    )
  }

  const wire = (agent: string) => {
    if (agent !== "gemini") { doWire(agent); return }
    const name = rows.find((entry) => entry.agent === agent)?.name ?? agent
    void gatewayApi.wiringPreflight(agent).then(
      (notices) => notices.length
        ? setConfirm({ title: t("接入 {name} 前请确认", { name }), description: notices.map((n) => translateDynamic(n)).join("\n"), label: t("仍然接入"), work: async () => doWire(agent) })
        : doWire(agent),
      () => doWire(agent),
    )
  }

  const unwire = (agent: string) => {
    const target = rows.find((entry) => entry.agent === agent)
    const name = target?.name ?? agent
    const isDirect = Boolean(target?.wiring?.is_direct_wired)
    const isAuthDirect = isDirect && target?.wiring?.direct_kind === "auth"
    setConfirm({
      title: isAuthDirect ? t("解除 {name} 的直连托管？", { name }) : isDirect ? t("断开 {name} 直连并还原？", { name }) : t("断开 {name} 并还原？", { name }),
      description: isAuthDirect
        ? t("仅停止 Jolu 对此账号状态追踪，原 CLI 登录凭据与配置文件保持不变。")
        : isDirect
          ? t("只删除 Jolu 写入的直连配置与密钥，把你原来的值放回去；接入后你自己改过的值不会被还原。")
          : t("只删除 Jolu 写入的键，把你原来的值放回去；接入后你自己改过的值不会被还原。之后它的请求不再经过模型路由。"),
      label: isAuthDirect ? t("解除托管") : t("断开并还原"),
      danger: !isAuthDirect,
      work: () => run(() => gatewayApi.setWiring(agent, false), t("已断开 {name}", { name }), true),
    })
  }

  const customName = (id: string) => customs.find((entry) => entry.id === id)?.name ?? id
  const reloadCustoms = async () => setCustoms(await gatewayApi.customAgents())
  const customWire = (id: string) => void run(
    async () => { await ensureRouting(); await gatewayApi.customAgentWire(id, customModel || null); await reloadCustoms() },
    t("已接入 {name}", { name: customName(id) }), false, (reason) => setPortModal({ reason, retry: () => customWire(id) }),
  )
  const customUnwire = (id: string) => setConfirm({
    title: t("断开 {name} 并还原？", { name: customName(id) }),
    description: t("只还原 Jolu 写下的地址、令牌与模型键；接入后你自己改过的值不会被还原。"),
    label: t("断开并还原"), danger: true,
    work: () => run(async () => { await gatewayApi.customAgentUnwire(id); await reloadCustoms() }, t("已断开 {name}", { name: customName(id) }), true),
  })
  const customRemove = (id: string) => setConfirm({
    title: t("删除自定义工具「{name}」？", { name: customName(id) }),
    description: t("只删除 Jolu 里的这条接入说明，不改动工具的配置文件。"),
    label: t("删除"), danger: true,
    work: () => run(async () => { await gatewayApi.customAgentRemove(id); await reloadCustoms(); setSelected(null) }, t("已删除"), true),
  })
  const customAdd = (input: CustomAgentInputDto) => run(async () => { const added = await gatewayApi.customAgentAdd(input); await reloadCustoms(); setSelected(added.id) }, t("已添加 {name}", { name: input.name }))

  const applyTiers = (nextDraft: TierDraft, main: string, sub: string) => {
    setDraft(nextDraft); setMainModel(main); setSubagent(sub)
    if (!wiredState || selected !== "claude-code") return
    void run(() => gatewayApi.setWiring("claude-code", true, main || null, sub || null, tiersFor(nextDraft, main, sub)), t("已写入 Claude Code"))
  }

  const followConfig = () => {
    const current = row?.wiring?.current_resolved || row?.wiring?.current_model
    if (!current) return
    const model = current.replace(/\[1m\]$/i, "")
    setMainModel(model)
    void run(() => gatewayApi.setWiring("claude-code", true, model, subagent || null, tiersFor(draft, model, subagent)), t("已按配置里的主模型更新跟随档位"))
  }

  const rewireAgent = (targetAgent?: string) => {
    const target = targetAgent ? rows.find((entry) => entry.agent === targetAgent) ?? null : row
    if (!target) return
    if (isCustomAgent(target.agent)) { customWire(target.agent); return }
    if (isDirectWiredRow(target) && target.wiring?.direct_connection_id) { syncDirect(target); return }
    const claude = target.agent === "claude-code"
    void run(
      async () => { await ensureRouting(); return gatewayApi.setWiring(target.agent, true, claude ? mainModel || null : null, claude ? subagent || null : null, claude ? tiersFor(draft, mainModel, subagent) : undefined) },
      t("已重新接入 {name}", { name: target.name }), false, (reason) => setPortModal({ reason, retry: () => rewireAgent(target.agent) }),
    )
  }

  const accept = () => {
    if (!row) return
    setConfirm({
      title: t("接受 {name} 的现有配置？", { name: row.name }),
      description: t("以工具当前的配置为准，结束 Jolu 对这份接线记录的管理；不会改动配置文件。"),
      label: t("接受现状"), work: () => run(() => gatewayApi.acceptWiring(row.agent), t("已接受现状"), true),
    })
  }

  const profileApply = (name: string) => setConfirm({
    title: t("应用方案「{name}」？", { name }),
    description: t("把这套方案里各工具的主模型、档位与子代理重新写入已接入的工具；保存了默认来源的会一并切换。"),
    label: t("应用"), work: () => run(async () => (await gatewayApi.profilesApply(name)).message, name, true),
  })
  const profileDelete = (name: string) => setConfirm({
    title: t("删除方案「{name}」？", { name }),
    description: t("只删除这份方案，不影响工具当前的配置。"),
    label: t("删除"), danger: true, work: () => run(() => gatewayApi.profilesDelete(name), t("已删除"), true),
  })
  const profileSave = (name: string) => void run(async () => { await gatewayApi.profilesSave(name); return t("已保存方案「{name}」", { name }) }, t("已保存"))
  const saveLongContext = (value: string) => void run(() => gatewayApi.longContextSet(value), t("已保存"))
  const saveEffortLevel = (value: string) => void run(() => gatewayApi.effortLevelSet(value), t("已保存"))

  const executeAgentUpdate = async (agent: string) => {
    if (updatingAgent) return
    setUpdatingAgent(agent)
    try {
      const result = await settingsApi.agentUpdate(agent)
      toast.success(translateDynamic(formatAgentUpdateToast(result)))
      await Promise.all([detect(true), loadCore()])
    } catch (error) { toast.danger(t("更新 Agent 失败"), String(error)) } finally { setUpdatingAgent(null) }
  }

  const requestUpdateAgent = (agent: string) => {
    if (updatingAgent) return
    const info = versions.find((entry) => entry.agent === agent)
    if (!info || !canRunAgentUpdate(info)) { toast.info(info?.update_note ? translateDynamic(info.update_note) : t("该工具暂不支持在 Jolu 内自动更新")); return }
    const latestTag = formatVersionTag(info.latest_version)
    const currentTag = formatVersionTag(info.version)
    const tip = info.install_via === "winget" ? t("升级前建议先关闭正在运行的该桌面客户端，过程中系统可能弹出安装确认窗口。") : t("升级期间请勿同时使用该工具终端。")
    setConfirm({
      title: currentTag && latestTag ? t("更新 {name}（{from} → {to}）？", { name: info.name, from: currentTag, to: latestTag }) : latestTag ? t("更新 {name}（{version}）？", { name: info.name, version: latestTag }) : t("更新 {name}？", { name: info.name }),
      description: t("将按当前安装方式（{note}）执行命令：{command}。{tip}", { note: translateDynamic(info.update_note), command: info.update_command ?? "", tip }),
      label: t("立即更新"), work: () => executeAgentUpdate(agent),
    })
  }

  const toggleHidden = () => {
    if (!selected) return
    const next = hidden.includes(selected) ? hidden.filter((agent) => agent !== selected) : [...hidden, selected]
    setHidden(next); writeHidden(next)
  }
  const redetect = () => { setBusy(true); void Promise.all([detect(true), loadCore()]).finally(() => setBusy(false)) }

  if (!isTauri) {
    return <div className="flex h-full items-center justify-center text-[12px] text-jn-text-3">{t("Agent 页需要在桌面端使用")}</div>
  }

  const modelIds = modelsOf(catalog, groups)
  const sheetOpen = Boolean(selected && detailReady)
  const sheetTitle = detailCustom?.name ?? detailRow?.name ?? t("工具详情")
  const switchOptions = useMemo<AgentSwitchOption[]>(() => {
    const inScope = rows.filter((entry) => entry.group !== "blocked")
    return [...inScope.filter((e) => e.group === "wired"), ...inScope.filter((e) => e.group === "available")]
      .map((entry) => ({ id: entry.agent, name: entry.name, group: entry.group, status: entry.status }))
  }, [rows])

  const extensions = listAgentViewExtensions()
  const activeExt = extensions.find((ext) => ext.id === activeViewId) ?? null
  const SceneComponent = activeExt?.component ?? AgentDirectory
  const sceneProps: AgentSceneProps = {
    rows, versions, routesByAgent, routing, port: status?.port ?? null, selected, modelsCount: modelIds.length,
    tierCount: TIERS.length, busy, filter, onFilter: setFilter, search, onSearch: setSearch, hidden, showHidden,
    onShowHidden: setShowHidden, onSelect: setSelected,
    onOpenDirect: (agent) => {
      if (agent) setDirectAgent(agent)
      else setDirectAgent(rows.find((entry) => entry.supportsDirect && entry.wiring?.is_direct_wired)?.agent ?? "claude-code")
      handleTabChange("direct")
    },
    onRewire: (agent) => rewireAgent(agent),
    onOpenAdd: () => setAdding(true), updatingAgent, onUpdateAgent: requestUpdateAgent,
    onToggle: (target) => {
      if (isCustomAgent(target.agent)) { if (target.toggle === "on") customUnwire(target.agent); else customWire(target.agent) }
      else if (isDirectWiredRow(target)) {
        setConfirm({
          title: t("将 {name} 切换到模型路由？", { name: target.name }),
          description: t("将先清理直连配置并还原原值，再把 {name} 接入本机模型路由（若未开启中转将自动开启）。", { name: target.name }),
          label: t("切换到模型路由"),
          work: async () => wire(target.agent),
        })
      }
      else if (target.toggle === "on") unwire(target.agent)
      else wire(target.agent)
    },
  }

  const overlay = typeof document === "undefined" ? null : createPortal(
    <Presence>
      {sheetOpen && (
        <div key="agent-detail-overlay" className="fixed inset-0 z-[120] flex justify-end p-4">
          <m.div aria-hidden onClick={() => setSelected(null)} initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }}
            transition={{ duration: reducedMotion ? DURATION.feedback : DURATION.dialog, ease: EASE.standard }}
            className="fixed inset-0 bg-black/22 backdrop-blur-[1.5px] dark:bg-black/52" />
          <m.aside role="dialog" aria-modal="true" aria-label={t("{title} 详情设置", { title: sheetTitle })} data-agent-detail-sheet
            initial={reducedMotion ? { opacity: 0 } : { opacity: 0, x: 28, scale: 0.99 }}
            animate={reducedMotion ? { opacity: 1 } : { opacity: 1, x: 0, scale: 1 }}
            exit={reducedMotion ? { opacity: 0 } : { opacity: 0, x: 22, scale: 0.99 }}
            transition={{ duration: reducedMotion ? DURATION.feedback : DURATION.slide, ease: EASE.standard }}
            className="relative z-10 flex h-full w-[min(580px,calc(100vw-32px))] flex-col overflow-hidden rounded-[24px] border border-jn-line bg-jn-surface shadow-[0_20px_56px_rgba(11,31,21,0.22),0_4px_14px_rgba(11,31,21,0.10)] dark:shadow-[0_24px_64px_rgba(0,0,0,0.62)]">
            {detailCustom ? (
              <CustomAgentPanel agent={detailCustom} models={modelIds} routing={routing} preview={preview} previewError={previewError}
                busy={busy} model={customModel} onModel={setCustomModel} onBack={() => setSelected(null)}
                onWire={() => customWire(detailCustom.id)} onUnwire={() => customUnwire(detailCustom.id)}
                onRemove={() => customRemove(detailCustom.id)} switchOptions={switchOptions} onSwitchAgent={setSelected} />
            ) : detailRow ? (
              <AgentDetail row={detailRow} version={versions.find((e) => e.agent === detailRow.agent && e.found) ?? null}
                routing={routing}
                onOpenDirect={() => { setSelected(null); setDirectAgent(detailRow.agent); handleTabChange("direct") }}
                preview={preview} previewError={previewError}
                todayRoutes={routesByAgent ? (routesByAgent[detailRow.agent] ?? 0) : null} models={modelIds} sourceNotes={sourceNotes}
                mainModel={mainModel} onMainModel={setMainModel} subagent={subagent} onSubagent={setSubagent}
                draft={draft} onDraft={setDraft} longContext={longContext} onLongContext={saveLongContext}
                effortLevel={effortLevel} onEffortLevel={saveEffortLevel} updatingAgent={updatingAgent} onUpdateAgent={requestUpdateAgent}
                profiles={profiles} hidden={hidden.includes(detailRow.agent)} busy={busy} onBack={() => setSelected(null)}
                onWire={() => wire(detailRow.agent)} onUnwire={() => unwire(detailRow.agent)} onApplyTiers={applyTiers}
                onAccept={accept} onRewire={() => rewireAgent()} onFollowConfig={followConfig} onProfileApply={profileApply}
                onProfileSave={profileSave} onProfileDelete={profileDelete} onToggleHidden={toggleHidden}
                switchOptions={switchOptions} onSwitchAgent={setSelected}
                onOpenModels={() => { setSelected(null); if (onOpenPool) onOpenPool(); else onNavigate("gateway") }} />
            ) : null}
          </m.aside>
        </div>
      )}
    </Presence>,
    document.body,
  )

  return (
    <>
      <PageTabs active={visible}>
        <Tabs
          value={tab}
          onChange={handleTabChange}
          items={[
            { key: "direct", label: t("直连切换"), icon: "connect" },
            { key: "relay", label: t("路由接入"), icon: "layers" },
          ]}
        />
      </PageTabs>
      <PageActions active={visible}>
        {tab === "relay" && extensions.length > 0 && (
          <Tabs style="segment" value={activeExt?.id ?? DEFAULT_AGENT_VIEW_ID} onChange={setActiveViewId}
            items={[{ key: DEFAULT_AGENT_VIEW_ID, label: t("卡片") }, ...extensions.map((ext) => ({ key: ext.id, label: translateDynamic(ext.label) }))]} />
        )}
        <Button kind="ghost" size="sm" icon="refresh" disabled={busy} onClick={redetect}>{t("重新检测")}</Button>
        {tab === "direct" ? (
          <Button kind="primary" size="sm" icon="add" disabled={busy} onClick={() => onNavigate("providers")}>{t("添加供应商")}</Button>
        ) : (
          <Button kind="primary" size="sm" icon="add" disabled={busy} onClick={() => setAdding(true)}>{t("添加工具")}</Button>
        )}
      </PageActions>
      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
        <m.div
          key={tab}
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          transition={{ duration: DURATION.feedback, ease: EASE.standard }}
          className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden"
        >
          {tab === "direct" ? (
            <DirectSwitchStage
              rows={rows}
              versions={versions}
              updatingAgent={updatingAgent}
              onUpdateAgent={requestUpdateAgent}
              longContext={longContext}
              onLongContext={saveLongContext}
              effortLevel={effortLevel}
              onEffortLevel={saveEffortLevel}
              activeAgent={directAgent}
              onSelectAgent={selectDirectAgent}
              prefetchedSnapshots={directSnapshots}
              status={status}
              busy={busy}
              run={(work, ok, rethrow) => run(work, ok, rethrow)}
              onUnwire={unwire}
              onOpenProviders={() => onNavigate("providers")}
              onSwitchToRelay={() => handleTabChange("relay")}
            />
          ) : (
            <SceneComponent {...sceneProps} />
          )}
        </m.div>
      </div>
      {overlay}
      {adding && <CustomAgentDialog busy={busy} onClose={() => setAdding(false)} onSave={customAdd} />}
      {portModal && (
        <GatewayPortDialog open currentPort={status?.port ?? null} wired={wiredCount(status) + customs.filter((e) => e.wired).length}
          reason={portModal.reason} autoSuggest confirmLabel={t("保存并继续接入")}
          onOpenChange={(open) => { if (!open) setPortModal(null) }}
          onSaved={async (outcome) => { const retry = portModal.retry; toast.success(portChangeSuccessText(outcome)); await loadCore(); retry() }} />
      )}
      {confirm && (
        <ConfirmDialog open onOpenChange={(open) => { if (!open) setConfirm(null) }} title={confirm.title}
          description={confirm.description} confirmText={confirm.label} kind={confirm.danger ? "danger" : "primary"}
          loading={busy} onConfirm={() => { const current = confirm; setConfirm(null); void current.work() }} />
      )}
    </>
  )
}

function buildSourceNotes(catalog: CatalogModelDto[], groups: RoutingGroupDto[], t: (key: string, params?: Record<string, string | number>) => string) {
  const notes: Record<string, string> = {}
  for (const model of catalog) {
    if (!model.slug || model.slug === "group") continue
    const count = model.channel_count ?? 1
    notes[`${model.slug}/${model.model}`] = count > 1
      ? (model.kind === "auth" ? t("{source} · {count} 个订阅自动轮替", { source: model.source, count }) : t("{source} · {count} 把 Key 自动轮替", { source: model.source, count }))
      : (model.kind === "auth" ? t("{source} · 官方订阅", { source: model.source }) : t("{source} · API Key", { source: model.source }))
  }
  for (const group of groups) notes[`group/${group.slug}`] = t("模型组合 · {name}", { name: group.name })
  return notes
}

function modelsOf(catalog: CatalogModelDto[], groups: RoutingGroupDto[]): string[] {
  const ids: string[] = []
  for (const group of groups) ids.push(`group/${group.slug}`)
  for (const model of catalog) if (model.slug) ids.push(`${model.slug}/${model.model}`)
  return [...new Set(ids)]
}
