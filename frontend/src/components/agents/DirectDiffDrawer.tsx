import { useEffect } from "react"
import { useI18n } from "@/i18n"
import { Icon } from "@/icons"
import type { WiringPreviewDto } from "@/lib/gatewayApi"
import { DURATION, EASE, m, useEffectiveReducedMotion } from "@/motion"
import { DiffView } from "./DiffView"

export interface DirectDiffDrawerProps {
  agentName: string
  configPath: string | null
  preview: WiringPreviewDto | null
  previewError: string | null
  onClose: () => void
}

/**
 * M5-03 / M5-04 右侧滑出脱敏配置 Diff 抽屉：
 * 宽屏与左侧供应商列表并排展示，窄屏优雅降级为整宽面板；支持 Esc 关闭。
 */
export function DirectDiffDrawer({
  agentName,
  configPath,
  preview,
  previewError,
  onClose,
}: DirectDiffDrawerProps) {
  const { t } = useI18n()
  const reduced = useEffectiveReducedMotion()

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose()
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [onClose])

  const totals = (preview?.files ?? []).reduce(
    (acc, file) => {
      for (const line of file.lines) {
        if (line.op === "+") acc.added += 1
        else if (line.op === "-") acc.removed += 1
      }
      return acc
    },
    { added: 0, removed: 0 },
  )

  return (
    <m.aside
      key="direct-diff-drawer"
      role="region"
      aria-label={t("{name} 配置 Diff 预览", { name: agentName })}
      initial={reduced ? { opacity: 0 } : { opacity: 0, x: 24 }}
      animate={reduced ? { opacity: 1 } : { opacity: 1, x: 0 }}
      exit={reduced ? { opacity: 0 } : { opacity: 0, x: 20 }}
      transition={{ duration: reduced ? DURATION.feedback : DURATION.slide, ease: EASE.standard }}
      className="flex min-w-0 flex-col gap-3 rounded-[18px] border border-jn-line bg-jn-surface p-4 shadow-[0_8px_28px_rgba(11,31,21,0.10)] dark:shadow-[0_12px_32px_rgba(0,0,0,0.45)] lg:sticky lg:top-0 lg:w-[360px] lg:shrink-0"
    >
      <div className="flex items-start justify-between gap-2">
        <div className="flex min-w-0 flex-col gap-0.5">
          <div className="flex items-center gap-2">
            <span className="text-[13.5px] font-bold text-jn-text">{t("配置 Diff 预览")}</span>
            {(totals.added > 0 || totals.removed > 0) && (
              <span className="rounded-full bg-jn-primary-soft px-2 py-0.5 font-mono text-[10.5px] font-semibold text-jn-primary-ink">
                +{totals.added} −{totals.removed}
              </span>
            )}
          </div>
          {configPath && (
            <span className="truncate font-mono text-[10.5px] text-jn-text-3" title={configPath}>
              {configPath}
            </span>
          )}
        </div>
        <button
          type="button"
          onClick={onClose}
          aria-label={t("收起 Diff")}
          title="Esc"
          className="jn-interactive grid size-7 shrink-0 place-items-center rounded-full bg-jn-well text-jn-text-2 hover:bg-jn-line/50 hover:text-jn-text"
        >
          <Icon name="close" size="xs" />
        </button>
      </div>

      {previewError ? (
        <p className="rounded-[12px] bg-jn-danger-soft px-3 py-2 text-[12px] text-jn-danger">
          {t("直连预览失败：{error}", { error: previewError })}
        </p>
      ) : !preview ? (
        <div className="flex items-center justify-center gap-2 rounded-[12px] border border-jn-line bg-jn-well/60 py-8 text-[12px] text-jn-text-3">
          <Icon name="loading" size="sm" className="animate-spin" />
          <span>{t("正在生成写入预览…")}</span>
        </div>
      ) : (
        <div className="flex flex-col gap-2.5">
          {preview.files.map((file) => (
            <DiffView
              key={file.path}
              file={file}
              caption={
                preview.mode === "wired"
                  ? t("已写入的直连改动 · 断开时还原左侧（-）")
                  : t("将要写入的直连配置预览")
              }
            />
          ))}
        </div>
      )}

      <div className="flex items-center justify-between gap-2 border-t border-jn-line pt-2.5 text-[11px] text-jn-text-3">
        <span className="flex items-center gap-1.5">
          <Icon name="shield" size="xs" className="text-jn-primary" />
          <span>{t("密钥已脱敏 · 断开逐键还原")}</span>
        </span>
        <span className="font-mono text-[10px]">Esc</span>
      </div>
    </m.aside>
  )
}
