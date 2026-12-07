import type { IslandLinkageDto } from "./api.ts"
import type { Connection } from "../types.ts"
import { t } from "../i18n/core.ts"

export interface IslandConnectionActionApi {
  setIslandLinkage(linkage: IslandLinkageDto): Promise<unknown>
  setIslandConnection(id: string, cloneId?: string | null): Promise<unknown>
}

export interface SelectIslandConnectionParams {
  id: string
  cloneId: string | null
  linkage: IslandLinkageDto
  isTauri: boolean
  api: IslandConnectionActionApi
  onPreviewFeedback?: (message: string) => void
}

export interface EnableIslandFollowActiveParams {
  cloneId: string | null
  linkage: IslandLinkageDto
  isTauri: boolean
  api: IslandConnectionActionApi
  onPreviewFeedback?: (message: string) => void
}

export interface IslandConnectionControlConfig {
  connections: Connection[]
  selectedId?: string
  cloneId: string | null
  linkage: IslandLinkageDto
  loading?: boolean
  isTauri: boolean
  api: IslandConnectionActionApi
  onPreviewFeedback?: (message: string) => void
}

/**
 * 切换指定灵动岛（本体或分身）的显示连接。
 * 本体若当前处于「智能跟随」，必须先关闭 `follow_active` 再写入目标连接；
 * 分身切换只改分身自身连接，绝不干扰本体的跟随开关。
 */
export async function selectIslandConnection({
  id,
  cloneId,
  linkage,
  isTauri,
  api,
  onPreviewFeedback,
}: SelectIslandConnectionParams): Promise<unknown> {
  if (!isTauri) {
    onPreviewFeedback?.(t("预览：已切换连接"))
    return
  }
  if (!cloneId && linkage.follow_active) {
    await api.setIslandLinkage({ ...linkage, follow_active: false })
  }
  return api.setIslandConnection(id, cloneId)
}

/**
 * 为本体灵动岛开启「智能跟随」；分身不参与智能跟随，调用直接返回。
 */
export async function enableIslandFollowActive({
  cloneId,
  linkage,
  isTauri,
  api,
  onPreviewFeedback,
}: EnableIslandFollowActiveParams): Promise<unknown> {
  if (cloneId) return
  if (!isTauri) {
    onPreviewFeedback?.(t("预览：已开启智能跟随"))
    return
  }
  return api.setIslandLinkage({ ...linkage, follow_active: true })
}

/**
 * 统一构造胶囊与经典灵动岛的连接抽屉控制对象，消除多窗口重复切换状态机。
 */
export function createIslandConnectionControl({
  connections,
  selectedId,
  cloneId,
  linkage,
  loading,
  isTauri,
  api,
  onPreviewFeedback,
}: IslandConnectionControlConfig) {
  return {
    connections,
    selectedId,
    followActive: !cloneId && linkage.follow_active,
    loading,
    onSelectFollowActive: !cloneId
      ? () =>
          enableIslandFollowActive({
            cloneId,
            linkage,
            isTauri,
            api,
            onPreviewFeedback,
          })
      : undefined,
    onSelect: (id: string) =>
      selectIslandConnection({
        id,
        cloneId,
        linkage,
        isTauri,
        api,
        onPreviewFeedback,
      }),
  }
}
