import type { ComponentType } from "react"
import type { AgentFilter, AgentRow } from "@/lib/agentPage"
import type { AgentVersionRow } from "@/lib/settingsApi"

/**
 * Agent 主视图的数据与动作契约（阶段一核心网格与未来市场 3D 插件共用同一份接口）。
 *
 * 安全边界：只透传只读状态快照与宿主受控动作回调，不暴露凭证、配置文件原文或原生 invoke。
 */
export interface AgentSceneProps {
  rows: AgentRow[]
  versions: AgentVersionRow[]
  routesByAgent: Record<string, number> | null
  routing: boolean
  port: number | null
  selected: string | null
  modelsCount: number
  tierCount: number
  busy: boolean
  filter: AgentFilter
  onFilter: (next: AgentFilter) => void
  search: string
  onSearch: (value: string) => void
  hidden: string[]
  showHidden: boolean
  onShowHidden: (value: boolean) => void
  onSelect: (agent: string) => void
  onOpenDirect?: (agent?: string) => void
  onToggle: (row: AgentRow) => void
  onRewire: (agent: string) => void
  onOpenAdd: () => void
  /** 当前正在执行内置更新的 Agent id */
  updatingAgent?: string | null
  /** 触发指定 Agent CLI 的内置更新 */
  onUpdateAgent?: (agent: string) => void
}

/** 未来插件市场注册替代视图（如 3D 星系）的最小扩展点。无插件安装时列表为空，不渲染任何切换 UI。 */
export interface AgentViewExtension {
  id: string
  label: string
  component: ComponentType<AgentSceneProps>
}

export const DEFAULT_AGENT_VIEW_ID = "grid"

const registeredExtensions: AgentViewExtension[] = []

export function listAgentViewExtensions(): readonly AgentViewExtension[] {
  return registeredExtensions
}

/** 详情页工具快切条目（内建与自定义工具统一表示） */
export interface AgentSwitchOption {
  id: string
  name: string
  group: AgentRow["group"]
  status: string
}
