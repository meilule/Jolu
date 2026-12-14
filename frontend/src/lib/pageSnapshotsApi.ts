import { invoke, type StatsOverviewDto } from "./api"
import type { DirectAgentSnapshot, DirectWiringAppliedDto } from "./directWiringApi"
import type {
  CatalogModelDto,
  ClientKeySummaryDto,
  ContextSessionRowDto,
  CustomAgentDto,
  DayOverviewDto,
  GatewayStatusDto,
  GroupMemberDto,
  IntentConfigDto,
  MiddlewareDto,
  ProfileDto,
  RouteLogPageDto,
  SourceUsageDto,
  VendorPoolDto,
} from "./gatewayApi"

export interface RoutingGroupSnapshotItem {
  id: string
  slug: string
  name: string
  strategy: string
  members: GroupMemberDto[]
  created_ms: number
  intent?: IntentConfigDto | null
  hide_members?: boolean
}

export interface GatewayPageSnapshotDto {
  status: GatewayStatusDto
  catalog: CatalogModelDto[]
  shared_lan: boolean
  day: DayOverviewDto | null
  route_log: RouteLogPageDto | null
  contexts: ContextSessionRowDto[] | null
  routing_groups: RoutingGroupSnapshotItem[]
  middlewares: MiddlewareDto[] | null
  stats: StatsOverviewDto | null
  pools: VendorPoolDto[]
  client_keys: ClientKeySummaryDto[]
}

export interface ProvidersRoutingSnapshotDto {
  status: GatewayStatusDto
  catalog: CatalogModelDto[]
  groups: RoutingGroupSnapshotItem[]
  pools: VendorPoolDto[]
  usage: SourceUsageDto[]
}

export interface AgentsCoreSnapshotDto {
  status: GatewayStatusDto
  catalog: CatalogModelDto[]
  groups: RoutingGroupSnapshotItem[]
  profiles: ProfileDto[]
  routes_by_agent: Record<string, number> | null
  customs: CustomAgentDto[]
  direct_snapshots: Record<string, DirectAgentSnapshot>
  claude_applied: DirectWiringAppliedDto | null
  long_context: string
  effort_level: string
}

/**
 * 各主页面的单次 Rust SQLite WAL 并发快照命令：
 * 把原先 5~11 次零散 IPC 合并为 1 次只读查库，配合前端跨切页缓存消除首点与切页卡顿。
 */
export const pageSnapshotsApi = {
  gatewayPage: (range: string | null, logPageSize: number, statsStart: number, statsEnd: number) =>
    invoke<GatewayPageSnapshotDto>("gateway_page_snapshot", { range, logPageSize, statsStart, statsEnd }),
  providersRouting: () =>
    invoke<ProvidersRoutingSnapshotDto>("providers_routing_snapshot"),
  agentsCore: (directAgents: readonly string[]) =>
    invoke<AgentsCoreSnapshotDto>("agents_core_snapshot", { directAgents: [...directAgents] }),
}
