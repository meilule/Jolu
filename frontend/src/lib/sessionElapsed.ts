import { t } from "../i18n/core.ts"

/** 仅用本轮任务开始时间计算耗时，不用日志更新时间代替。 */
export function sessionElapsed(startedAtMs: number | undefined, now: number): string {
  if (startedAtMs == null || !Number.isFinite(startedAtMs)) return t("耗时未知")
  const seconds = Math.max(0, Math.floor((now - startedAtMs) / 1000))
  const hours = Math.floor(seconds / 3600)
  const minutes = Math.floor(seconds % 3600 / 60)
  const remainder = seconds % 60
  const mm = String(minutes).padStart(2, "0")
  const ss = String(remainder).padStart(2, "0")
  return hours > 0
    ? t("{hours}时{mm}分{ss}秒", { hours, mm, ss })
    : t("{minutes}分{ss}秒", { minutes, ss })
}
