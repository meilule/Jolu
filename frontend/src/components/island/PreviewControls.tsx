import { i18nKey, useI18n } from "@/i18n"
import type { DockEdge, IslandMode } from "@/types"

/** 停靠吸附区宽度：与后端 island_drag 判定的贴边距离保持一致 */
export const SNAP_ZONE = 24

const EDGE_LABEL: Record<DockEdge, string> = {
  top: i18nKey("上"),
  bottom: i18nKey("下"),
  left: i18nKey("左"),
  right: i18nKey("右"),
}

/* 以下两个控制条只用于在浏览器里演示状态机；Tauri 中由真实窗口手势驱动，不出现在界面上 */
export function FreeControls({
  mode,
  onMode,
  onDock,
}: {
  mode: IslandMode
  onMode: (m: IslandMode) => void
  onDock: (e: DockEdge) => void
}) {
  const { t } = useI18n()
  return (
    <div className="flex items-center gap-2 text-[11px] text-text-tertiary">
      <span>{t("演示：")}</span>
      <button
        type="button"
        className="rounded border px-2 py-0.5"
        onClick={() => onMode(mode === "collapsed" ? "expanded" : "collapsed")}
      >
        {mode === "collapsed" ? t("双击展开") : t("双击收缩")}
      </button>
      <span>{t("吸附到")}</span>
      {(["top", "bottom", "left", "right"] as DockEdge[]).map((e) => (
        <button key={e} type="button" className="rounded border px-2 py-0.5" onClick={() => onDock(e)}>
          {t(EDGE_LABEL[e])}
        </button>
      ))}
      <span className="text-text-tertiary">{t("（吸附区 {px}px）", { px: SNAP_ZONE })}</span>
    </div>
  )
}

export function DockControls({
  edge,
  onEdge,
  onUndock,
}: {
  edge: DockEdge
  onEdge: (e: DockEdge) => void
  onUndock: () => void
}) {
  const { t } = useI18n()
  return (
    <div className="mt-3 flex items-center gap-2 text-[11px] text-text-tertiary">
      <span>{t("已停靠（悬停探出 · 双击解除）：")}</span>
      {(["top", "bottom", "left", "right"] as DockEdge[]).map((e) => (
        <button
          key={e}
          type="button"
          className={`rounded border px-2 py-0.5 ${e === edge ? "text-accent-blue" : ""}`}
          onClick={() => onEdge(e)}
        >
          {t(EDGE_LABEL[e])}
        </button>
      ))}
      <button type="button" className="rounded border px-2 py-0.5" onClick={onUndock}>
        {t("解除停靠")}
      </button>
    </div>
  )
}
