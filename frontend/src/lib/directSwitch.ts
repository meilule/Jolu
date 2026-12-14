/**
 * 直连切换工作台（E-01）、多协议兼容矩阵与直连详情纯逻辑。
 * 禁止运行时依赖 `gatewayApi.ts` / `directWiringApi.ts`，以便 `node --test` 直接运行。
 */
import type { DirectCandidateDto, DirectWiringAppliedDto } from "./directWiringApi.ts"
import type { GatewayStatusDto, TierModels, WiringStatusDto } from "./gatewayApi.ts"
import type { TierDraft } from "./tierModels.ts"
import type { ApiProtocol, Connection } from "../types.ts"
import { t } from "../i18n/core.ts"

/** 对齐 CC Switch（CCS）可直连的 9 款工具阵容。 */
export const DIRECT_CAPABLE_AGENTS = [
  "claude-code",
  "codex",
  "gemini",
  "opencode",
  "openclaw",
  "kimi",
  "pi",
  "dsh",
  "qwen",
] as const
export type DirectCapableAgent = (typeof DIRECT_CAPABLE_AGENTS)[number]

/** 目录驱动的 5 家 CLI 工具（`build_direct_models` 要求至少一个模型 ID）。 */
export const CATALOG_DIRECT_AGENTS: readonly string[] = ["openclaw", "kimi", "pi", "dsh", "qwen"]

const EXCLUDED_DIRECT_PLATFORMS = new Set([
  "trae",
  "workbuddy",
  "qoder",
  "qoder-cn",
  "antigravity",
  "croli",
])

const VALID_API_PROTOCOLS = new Set<ApiProtocol>(["openai", "openai_responses", "anthropic", "gemini"])

const AGENT_NATIVE_PROTOCOLS: Readonly<Record<DirectCapableAgent, readonly ApiProtocol[]>> = {
  "claude-code": ["anthropic"],
  codex: ["openai_responses"],
  gemini: ["gemini"],
  opencode: ["openai", "anthropic"],
  kimi: ["openai", "anthropic"],
  dsh: ["openai", "anthropic"],
  openclaw: ["openai", "anthropic", "gemini"],
  pi: ["openai", "anthropic", "gemini"],
  qwen: ["openai"],
}

const AGENT_CALLER_PROTOCOL: Readonly<Record<DirectCapableAgent, ApiProtocol>> = {
  "claude-code": "anthropic",
  codex: "openai_responses",
  gemini: "gemini",
  opencode: "openai",
  openclaw: "openai",
  kimi: "openai",
  pi: "openai",
  dsh: "openai",
  qwen: "openai",
}

const BRIDGE_UPSTREAM_BY_CALLER: Readonly<Record<ApiProtocol, readonly ApiProtocol[]>> = {
  anthropic: ["openai"],
  openai_responses: ["openai", "anthropic"],
  gemini: ["openai"],
  openai: ["anthropic"],
}

export interface DirectAgentCompatibility {
  agent: DirectCapableAgent
  transport: "native" | "bridge"
  upstreamProtocol?: ApiProtocol
  callerProtocol?: ApiProtocol
}

export type DirectSwitchMode = "relay" | "direct" | "direct_bridge" | "idle"

export interface DirectSwitchState {
  agent: string
  mode: DirectSwitchMode
  transport: "native" | "bridge" | null
  connectionId: string | null
  connectionName: string | null
  kind: "api" | "auth" | null
  upstreamProtocol: string | null
  callerProtocol: string | null
  drifted: boolean
  drift: string | null
  bridgeActive: boolean
  bridgePort: number | null
}

export function supportsDirectAgent(agent: string): boolean {
  return (DIRECT_CAPABLE_AGENTS as readonly string[]).includes(agent)
}

export function isCatalogDirectAgent(agent: string): boolean {
  return CATALOG_DIRECT_AGENTS.includes(agent)
}

function authProtocolFor(platform: string, protocol: string | null | undefined): ApiProtocol {
  if (platform === "claude" || protocol === "anthropic") return "anthropic"
  if (protocol === "gemini") return "gemini"
  if (protocol === "openai_responses") return "openai_responses"
  return "openai"
}

export function effectiveSupportedProtocols(
  connection: Pick<Connection, "platformId" | "kind" | "protocol" | "supportedProtocols" | "baseUrl">,
): ApiProtocol[] {
  const out: ApiProtocol[] = []
  const pushUnique = (proto: ApiProtocol) => {
    if (!out.includes(proto)) out.push(proto)
  }
  const explicit = (connection.supportedProtocols ?? []).filter((p): p is ApiProtocol => VALID_API_PROTOCOLS.has(p))
  for (const proto of explicit) pushUnique(proto)

  const isImplicitFallback = !connection.protocol
    && (explicit.length === 0 || (explicit.length === 1 && explicit[0] === "openai"))
  if (explicit.length === 0) {
    pushUnique(authProtocolFor(connection.platformId, connection.protocol))
  }
  if (connection.kind === "api" && (explicit.length === 0 || isImplicitFallback)) {
    if (connection.platformId === "gemini") pushUnique("gemini")
    if (connection.platformId === "codex" && !connection.baseUrl) pushUnique("openai_responses")
  }
  return out
}

/** 计算某条连接在 9 款可直连工具上的原生 / 桥接兼容矩阵（与后端 `direct_bridge.rs` 同步）。 */
export function connectionDirectCompatibility(
  connection: Pick<Connection, "platformId" | "kind" | "protocol" | "supportedProtocols" | "protocolUrls" | "baseUrl">,
): DirectAgentCompatibility[] {
  const { platformId: platform, kind, protocol, protocolUrls } = connection
  if (EXCLUDED_DIRECT_PLATFORMS.has(platform)) return []

  if (kind === "auth") {
    if (platform === "claude") return [{ agent: "claude-code", transport: "native" }]
    if (platform === "codex") return [{ agent: "codex", transport: "native" }]
    return []
  }
  if (kind !== "api") return []

  const supported = effectiveSupportedProtocols(connection)
  const primary = authProtocolFor(platform, protocol)
  const nativeMatches: DirectAgentCompatibility[] = []
  const bridgeMatches: DirectAgentCompatibility[] = []

  for (const agent of DIRECT_CAPABLE_AGENTS) {
    const nativeList = AGENT_NATIVE_PROTOCOLS[agent]
    const nativeCandidates: ApiProtocol[] = []
    if (nativeList.includes(primary) && supported.includes(primary)) {
      nativeCandidates.push(primary)
    }
    for (const item of nativeList) {
      if (supported.includes(item) && !nativeCandidates.includes(item)) {
        nativeCandidates.push(item)
      }
    }
    if (nativeCandidates.length > 0) {
      const chosen = nativeCandidates.find((p) => Boolean(protocolUrls?.[p]?.trim())) ?? nativeCandidates[0]
      nativeMatches.push({ agent, transport: "native", upstreamProtocol: chosen })
      continue
    }

    const caller = AGENT_CALLER_PROTOCOL[agent]
    const allowedBridge = BRIDGE_UPSTREAM_BY_CALLER[caller]
    const probeOrder: ApiProtocol[] = supported.includes(primary)
      ? [primary, ...supported.filter((p) => p !== primary)]
      : [...supported]
    const bridgeUpstream = probeOrder.find((p) => allowedBridge.includes(p))
    if (bridgeUpstream) {
      bridgeMatches.push({
        agent,
        transport: "bridge",
        upstreamProtocol: bridgeUpstream,
        callerProtocol: caller,
      })
    }
  }

  return [...nativeMatches, ...bridgeMatches]
}

export function connectionDirectCompatibleAgents(
  connection: Pick<Connection, "platformId" | "kind" | "protocol" | "supportedProtocols" | "protocolUrls" | "baseUrl">,
): DirectCapableAgent[] {
  return connectionDirectCompatibility(connection).map((entry) => entry.agent)
}

export function isDirectBridgeWiring(
  wiring: Pick<WiringStatusDto, "is_direct_bridge" | "wiring_mode" | "direct_transport" | "direct_caller_protocol"> | null | undefined,
): boolean {
  if (!wiring) return false
  return Boolean(
    wiring.is_direct_bridge
      || wiring.wiring_mode === "direct_bridge"
      || wiring.direct_transport === "bridge"
      || wiring.direct_caller_protocol,
  )
}

export function isNativeDirectWiring(
  wiring: Pick<
    WiringStatusDto,
    | "is_native_direct"
    | "is_direct_bridge"
    | "is_direct_wired"
    | "is_relay_wired"
    | "wiring_mode"
    | "direct_transport"
    | "direct_connection_id"
    | "direct_caller_protocol"
  > | null | undefined,
): boolean {
  if (!wiring || isDirectBridgeWiring(wiring)) return false
  if (wiring.is_relay_wired || wiring.wiring_mode === "relay") return false
  return Boolean(
    wiring.is_native_direct
      || wiring.wiring_mode === "direct"
      || wiring.direct_transport === "native"
      || wiring.is_direct_wired
      || wiring.direct_connection_id,
  )
}

export function deriveDirectSwitchState(
  agent: string,
  wiring: WiringStatusDto | null | undefined,
  status: Pick<GatewayStatusDto, "bridge_active" | "bridge_port"> | null | undefined,
): DirectSwitchState {
  const isBridge = isDirectBridgeWiring(wiring)
  const isNative = isNativeDirectWiring(wiring)
  const isRelay = Boolean(wiring?.is_relay_wired || (wiring?.wired && wiring?.wiring_mode === "relay"))
  const mode: DirectSwitchMode = isBridge
    ? "direct_bridge"
    : isNative
      ? "direct"
      : isRelay
        ? "relay"
        : "idle"
  const transport = mode === "direct_bridge" ? "bridge" : mode === "direct" ? "native" : null
  return {
    agent,
    mode,
    transport,
    connectionId: wiring?.direct_connection_id ?? null,
    connectionName: wiring?.direct_connection_name ?? null,
    kind: wiring?.direct_kind ?? null,
    upstreamProtocol: wiring?.direct_upstream_protocol ?? null,
    callerProtocol: wiring?.direct_caller_protocol ?? null,
    drifted: Boolean(wiring?.drift),
    drift: wiring?.drift ?? null,
    bridgeActive: Boolean(status?.bridge_active),
    bridgePort: status?.bridge_port ?? null,
  }
}

export function isBridgeCandidate(candidate: Pick<DirectCandidateDto, "transport"> | null | undefined): boolean {
  return candidate?.transport === "bridge"
}

export function sortDirectCandidates<
  T extends Pick<DirectCandidateDto, "connection_id" | "name" | "compatible" | "transport" | "active">,
>(candidates: readonly T[], currentDirectConnId: string): T[] {
  const tier = (c: T): number => {
    if (c.active || (currentDirectConnId && c.connection_id === currentDirectConnId)) return 0
    if (!c.compatible || c.transport === "none") return 3
    if (c.transport === "bridge") return 2
    return 1
  }
  return [...candidates].sort((a, b) => {
    const diff = tier(a) - tier(b)
    if (diff !== 0) return diff
    const byName = a.name.localeCompare(b.name)
    return byName !== 0 ? byName : a.connection_id.localeCompare(b.connection_id)
  })
}

export function protocolShortName(protocol: string | null | undefined): string {
  switch (protocol) {
    case "openai":
      return "OpenAI Chat"
    case "openai_responses":
      return "OpenAI Responses"
    case "anthropic":
      return "Anthropic"
    case "gemini":
      return "Gemini"
    default:
      return protocol ? protocol.toUpperCase() : "API Key"
  }
}

export function bridgeDirectionLabel(
  caller: string | null | undefined,
  upstream: string | null | undefined,
): string {
  if (!caller || !upstream) return t("本地协议转换")
  return `${protocolShortName(caller)} → ${protocolShortName(upstream)}`
}

export function directModeBadgeLabel(transport: "native" | "bridge" | null | undefined): string {
  return transport === "bridge"
    ? t("单连接路由 · 协议转换（需保持 Jolu 运行）")
    : t("直连模式 · 离线可用")
}

export function shouldShowPreEnableModelControl(
  agent: string,
  candidate: Pick<DirectCandidateDto, "kind" | "compatible" | "models">,
): boolean {
  return candidate.compatible && candidate.kind === "api" && (isCatalogDirectAgent(agent) || candidate.models.length === 0)
}

export function directModelOptions(
  agent: string,
  models: readonly string[],
  defaultModelLabel: string,
  currentValue?: string,
): { value: string; label: string }[] {
  const options: { value: string; label: string }[] = []
  if (!(isCatalogDirectAgent(agent) && models.length > 0)) {
    options.push({ value: "", label: defaultModelLabel })
  }
  const seen = new Set<string>()
  for (const model of models) {
    if (!model || seen.has(model)) continue
    seen.add(model)
    options.push({ value: model, label: model })
  }
  const current = currentValue?.trim()
  if (current && !seen.has(current)) {
    options.push({ value: current, label: current })
  }
  return options
}

export function resolveCandidateModelDraft(
  _agent: string,
  candidate: Pick<DirectCandidateDto, "kind" | "default_model" | "models">,
  draft?: string | null,
): string {
  if (candidate.kind !== "api") return ""
  if (draft !== undefined && draft !== null) return draft
  return candidate.default_model ?? candidate.models[0] ?? ""
}

export function isPreEnableModelMissing(
  agent: string,
  candidate: Pick<DirectCandidateDto, "kind" | "default_model" | "models">,
  draft?: string | null,
): boolean {
  return (
    candidate.kind === "api"
    && isCatalogDirectAgent(agent)
    && candidate.models.length === 0
    && !resolveCandidateModelDraft(agent, candidate, draft).trim()
  )
}

export function countCustomizedDirectTiers(subagent: string, draft: TierDraft): number {
  let count = subagent.trim() ? 1 : 0
  for (const tier of ["opus", "sonnet", "haiku", "fable"] as const) {
    if (draft.models[tier]?.trim()) count += 1
  }
  if (draft.auto.kind === "subagent" || (draft.auto.kind === "model" && draft.auto.model.trim())) {
    count += 1
  }
  return count
}

export function normalizeDirectTierDraft(draft: TierDraft): TierDraft {
  const models = {
    opus: draft.models.opus.trim(),
    sonnet: draft.models.sonnet.trim(),
    haiku: draft.models.haiku.trim(),
    fable: draft.models.fable.trim(),
  }
  const auto = draft.auto.kind === "model"
    ? (draft.auto.model.trim()
        ? { kind: "model" as const, model: draft.auto.model.trim() }
        : { kind: "default" as const })
    : draft.auto
  return { ...draft, models, auto }
}

function normStr(value: string | null | undefined): string | null {
  const trimmed = value?.trim()
  return trimmed ? trimmed : null
}

const TIER_KEYS = ["opus", "sonnet", "haiku", "fable", "autoMode"] as const

export function sameDirectTargetConfig(
  candidateId: string,
  appliedConnectionId: string | null | undefined,
  nextModel: string | null | undefined,
  nextSubagent: string | null | undefined,
  nextTiers: TierModels | null | undefined,
  applied: Pick<DirectWiringAppliedDto, "model" | "subagent_model" | "tiers"> | null | undefined,
): boolean {
  if (!candidateId || !appliedConnectionId || candidateId !== appliedConnectionId) return false
  if (normStr(nextModel) !== normStr(applied?.model)) return false
  if (normStr(nextSubagent) !== normStr(applied?.subagent_model)) return false
  for (const key of TIER_KEYS) {
    if (normStr(nextTiers?.[key]) !== normStr(applied?.tiers?.[key])) return false
  }
  return true
}
