import type { ApiProtocol } from "@/types"
import { invoke } from "./api"
import {
  DIRECT_CAPABLE_AGENTS,
  connectionDirectCompatibility,
  connectionDirectCompatibleAgents,
  supportsDirectAgent,
  type DirectAgentCompatibility,
  type DirectCapableAgent,
} from "./directSwitch"
import { gatewayApi, type TierModels, type WiringPreviewDto } from "./gatewayApi"

export {
  DIRECT_CAPABLE_AGENTS,
  connectionDirectCompatibility,
  connectionDirectCompatibleAgents,
  supportsDirectAgent,
  type DirectAgentCompatibility,
  type DirectCapableAgent,
}

/** 已写入的直连 / 路由接线配置快照（与后端 `commands::agents::WiringAppliedView` 一致）。 */
export interface DirectWiringAppliedDto {
  model: string | null
  subagent_model: string | null
  tiers: TierModels | null
  wiring_mode?: "relay" | "direct" | "direct_bridge" | string | null
  direct_connection_id?: string | null
  direct_connection_name?: string | null
  direct_kind?: string | null
}

/** 供前端选择直连来源的候选连接（与后端 `agents::wiring::direct::DirectCandidate` 一致，不含明文凭证）。 */
export interface DirectCandidateDto {
  connection_id: string
  name: string
  platform: string
  kind: "auth" | "api" | string
  protocol: ApiProtocol | string | null
  supported_protocols?: ApiProtocol[]
  protocol_urls?: Partial<Record<ApiProtocol, string>>
  base_url: string | null
  masked: string | null
  default_model: string | null
  models: string[]
  compatible: boolean
  reason: string | null
  transport?: "native" | "bridge" | "none"
  bridge_upstream_protocol?: ApiProtocol | string | null
  bridge_caller_protocol?: ApiProtocol | string | null
  bridge_reason?: string | null
  active?: boolean
}

/** 单个可直连 Agent 的预热快照（与后端 `commands::agents::DirectAgentSnapshot` 一致）。 */
export interface DirectAgentSnapshot {
  candidates: DirectCandidateDto[]
  applied: DirectWiringAppliedDto | null
}

export const directWiringApi = {
  candidates: (agent: string) =>
    invoke<DirectCandidateDto[]>("agent_direct_candidates", { agent }),
  prefetch: (agents: readonly string[]) =>
    invoke<Record<string, DirectAgentSnapshot>>("agent_direct_prefetch", { agents: [...agents] }),
  setDirect: (
    agent: string,
    connectionId: string,
    model?: string | null,
    subagentModel?: string | null,
    tiers?: TierModels | null,
  ) =>
    invoke<string>("agent_wiring_set_direct", {
      agent,
      connectionId,
      model: model ?? null,
      subagentModel: subagentModel ?? null,
      tiers: tiers ?? null,
    }),
  previewDirect: (
    agent: string,
    connectionId: string,
    model?: string | null,
    subagentModel?: string | null,
    tiers?: TierModels | null,
  ) =>
    invoke<WiringPreviewDto>("agent_wiring_preview_direct", {
      agent,
      connectionId,
      model: model ?? null,
      subagentModel: subagentModel ?? null,
      tiers: tiers ?? null,
    }),
}

/** 直连前的只读预检提醒（目前 Gemini 会提示修改 `~/.gemini/.env` 与 `security.auth.selectedType`）。 */
export async function loadDirectPreflightNotices(agent: string): Promise<string[]> {
  if (agent !== "gemini") return []
  try {
    return await gatewayApi.wiringPreflight(agent)
  } catch {
    return []
  }
}
