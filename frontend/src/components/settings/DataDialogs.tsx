import { useEffect, useState } from "react"
import { useI18n } from "@/i18n"
import { api, isTauri, type CleanupPreviewDto } from "@/lib/api"
import { PLATFORMS } from "@/lib/platforms"
import { RETENTION_OPTIONS, cleanupCutoffDate, formatCount } from "@/lib/settingsPage"
import { rangeLabel, rangeToMillis, todayRange, type DateRange } from "@/lib/usageStats"
import { useToast } from "@/components/ui/Toast"
import { DateRangeDialog } from "@/components/usage/DateRangeDialog"
import { SelectButton } from "./settingsUi"
import { Banner, Button, Checkbox, Dialog } from "@/ui"

/** 导出本地数据：按供应商与日期范围导出 JSON；不选日期时导出全部 */
export function ExportDialog({ onClose }: { onClose: () => void }) {
  const { t } = useI18n()
  const toast = useToast()
  const [platform, setPlatform] = useState("all")
  const [range, setRange] = useState<DateRange | null>(null)
  const [picking, setPicking] = useState(false)
  const [busy, setBusy] = useState(false)

  const run = () => {
    setBusy(true)
    const millis = range ? rangeToMillis(range) : null
    api.exportDataFile(platform === "all" ? null : platform, millis?.start ?? null, millis?.end ?? null)
      .then((path) => {
        if (!path) return
        toast.success(t("导出完成"), path)
        onClose()
      })
      .catch((reason) => toast.danger(t("导出失败"), String(reason)))
      .finally(() => setBusy(false))
  }

  return (
    <>
      <Dialog
        open
        onOpenChange={(next) => { if (!next && !busy) onClose() }}
        preventClose={busy}
        width="md"
        title={t("导出本地数据")}
        description={t("导出统计记录与会话标题为 JSON，可在另一台设备导入。")}
        actions={
          <>
            <Button kind="ghost" size="md" disabled={busy} onClick={onClose}>{t("取消")}</Button>
            <Button kind="primary" size="md" icon="download" loading={busy} disabled={!isTauri || busy} onClick={run}>{t("导出数据")}</Button>
          </>
        }
      >
        <div className="flex flex-col gap-3 rounded-[16px] bg-jn-well p-4">
          <div className="flex items-center gap-4">
            <span className="flex-1 text-[13px] font-medium text-jn-text">{t("供应商", undefined, "export")}</span>
            <SelectButton
              label={t("导出范围")}
              value={platform}
              disabled={busy}
              onChange={setPlatform}
              options={[{ value: "all", label: t("全部供应商") }, ...PLATFORMS.map((p) => ({ value: p.id, label: p.name }))]}
            />
          </div>
          <div className="flex items-center gap-3 border-t border-jn-line pt-3">
            <span className="flex-1 text-[13px] font-medium text-jn-text">{t("日期范围")}</span>
            {range && (
              <button
                type="button"
                disabled={busy}
                onClick={() => setRange(null)}
                className="text-xs text-jn-text-3 outline-none hover:text-jn-primary-ink disabled:opacity-45"
              >
                {t("全部日期")}
              </button>
            )}
            <Button kind="ghost" size="sm" icon="calendar" disabled={busy} onClick={() => setPicking(true)}>
              {range ? rangeLabel(range) : t("全部日期")}
            </Button>
          </div>
        </div>
        <Banner tone="info">{t("导出文件不包含 API Key、登录凭证和原始会话正文。")}</Banner>
      </Dialog>

      {picking && (
        <DateRangeDialog
          value={range ?? todayRange()}
          currentLabel={range ? undefined : t("全部日期")}
          onConfirm={(next) => { setRange(next); setPicking(false) }}
          onClose={() => setPicking(false)}
        />
      )}
    </>
  )
}

/** 清理历史数据确认（R1-38）：先预览范围，勾选确认后才允许删除 */
export function CleanupDialog({ initialDays, onClose, onExport, onDone }: {
  initialDays: number
  onClose: () => void
  onExport: () => void
  onDone: () => void
}) {
  const { t, intlLocale } = useI18n()
  const toast = useToast()
  const [days, setDays] = useState(initialDays)
  const [preview, setPreview] = useState<CleanupPreviewDto | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [confirmed, setConfirmed] = useState(false)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    setPreview(null)
    setError(null)
    setConfirmed(false)
    if (!isTauri) return
    let stopped = false
    api.cleanupPreview(days)
      .then((next) => { if (!stopped) setPreview(next) })
      .catch((reason) => { if (!stopped) setError(String(reason)) })
    return () => { stopped = true }
  }, [days])

  const count = preview?.requests ?? null
  const run = () => {
    setBusy(true)
    api.cleanupHistory(days)
      .then((result) => {
        toast.success(
          t("已清理 {count} 条请求记录", { count: result.requests.toLocaleString(intlLocale) }),
          t("保留最近 {days} 天；采集位置保留，旧日志不会重新导入", { days }),
        )
        onDone()
      })
      .catch((reason) => toast.danger(t("历史清理失败"), String(reason)))
      .finally(() => setBusy(false))
  }

  return (
    <Dialog
      open
      onOpenChange={(next) => { if (!next && !busy) onClose() }}
      preventClose={busy}
      width="lg"
      title={t("清理历史数据")}
      description={t("先确认范围，再删除本地统计记录。")}
      footerStart={
        <Button kind="ghost" size="sm" icon="download" disabled={busy} onClick={onExport}>
          {t("先导出数据")}
        </Button>
      }
      actions={
        <>
          <Button kind="ghost" size="md" disabled={busy} onClick={onClose}>{t("取消")}</Button>
          <Button kind="danger" size="md" loading={busy} disabled={!confirmed || !count || busy} onClick={run}>
            {count === null ? t("清理") : count > 0 ? t("清理 {count} 条", { count: formatCount(count) }) : t("没有可清理的记录")}
          </Button>
        </>
      }
    >
      <section className="flex flex-col rounded-[16px] border border-jn-line px-4">
        <div className="flex min-h-[64px] items-center gap-4">
          <span className="flex flex-1 flex-col gap-0.5">
            <span className="text-[13px] font-medium text-jn-text">{t("保留最近")}</span>
            <span className="text-xs text-jn-text-3">{t("此日期之前的数据将被清理。")}</span>
          </span>
          <SelectButton
            label={t("保留最近")}
            value={String(days)}
            disabled={busy}
            onChange={(v) => setDays(Number(v))}
            options={RETENTION_OPTIONS.map((n) => ({ value: String(n), label: t("{n} 天", { n }) }))}
          />
        </div>
        <div className="flex min-h-[64px] items-center gap-4 border-t border-jn-line">
          <span className="flex flex-1 flex-col gap-0.5">
            <span className="text-[13px] font-medium text-jn-text">{t("截止日期")}</span>
            <span className="text-xs text-jn-text-3">{t("根据当前日期与时区计算。")}</span>
          </span>
          <span className="tnum font-mono text-xs text-jn-text-2">{cleanupCutoffDate(days, new Date(), preview?.cutoff_ms)}</span>
        </div>
      </section>

      <div className="grid grid-cols-2 gap-3 rounded-[16px] bg-jn-well p-4">
        <span className="flex flex-col gap-1">
          <span className="text-xs text-jn-text-3">{t("请求记录")}</span>
          <span className="tnum font-mono text-[22px] font-bold text-jn-text">{count === null ? (error ? "—" : t("读取中…")) : t("{count} 条", { count: formatCount(count) })}</span>
        </span>
        <span className="flex flex-col gap-1">
          <span className="text-xs text-jn-text-3">{t("预计释放")}</span>
          <span className="tnum font-mono text-[22px] font-bold text-jn-text">—</span>
          <span className="text-[11px] text-jn-text-3">{t("数据库文件不会立即缩小，释放量待确认")}</span>
        </span>
      </div>

      {error && <Banner tone="danger"><span role="alert">{t("清理预览失败：{error}", { error })}</span></Banner>}
      {preview && <p className="text-xs text-jn-text-3">{t("同时删除 {events} 条增量事件、{sessions} 条已结束会话信息。", { events: formatCount(preview.usage_events), sessions: formatCount(preview.sessions) })}</p>}

      <Banner tone="danger">
        {t("删除后无法撤销；原始会话文件、账号与 Skills 均会保留。采集位置会保留，旧日志不会在下一轮重新导入。")}
      </Banner>

      <div className="flex items-center gap-2.5 self-start">
        <Checkbox checked={confirmed} disabled={busy || !preview} label={t("我已了解本次清理范围")} onChange={setConfirmed} />
        <button type="button" disabled={busy || !preview} onClick={() => setConfirmed((v) => !v)} className="text-xs font-medium text-jn-text outline-none disabled:opacity-45">
          {t("我已了解本次清理范围")}
        </button>
      </div>
    </Dialog>
  )
}
