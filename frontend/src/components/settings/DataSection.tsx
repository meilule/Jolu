import { useCallback, useEffect, useState } from "react"
import { Archive, ChevronRight, Database, Download, Info, Upload } from "lucide-react"
import { useI18n } from "@/i18n"
import { api, isTauri, type ImportPreviewDto, type ImportSummaryDto } from "@/lib/api"
import { queryCache } from "@/lib/queryCache"
import { settingsApi, type StorageCountsDto } from "@/lib/settingsApi"
import { RETENTION_OPTIONS, formatBytes, formatCount, importCountsText, importDoneText } from "@/lib/settingsPage"
import { useSettings } from "@/hooks/useSettings"
import { useToast } from "@/components/ui/Toast"
import { ActionButton, SelectButton, SettingsGroup, SettingsRow } from "./settingsUi"
import { CleanupDialog, ExportDialog } from "./DataDialogs"

type Cfg = ReturnType<typeof useSettings>

/** 读取中 / 失败 / 有值分别显示，未知值不以 0 代替 */
type Loaded<T> = { state: "loading" } | { state: "failed"; reason: string } | { state: "ok"; value: T }

/** 数据与存储（画板 92 / 98）：概览、导入导出、历史保留与存储位置 */
export function DataSection({ cfg, onOpenSkills }: { cfg: Cfg; onOpenSkills: () => void }) {
  const { t } = useI18n()
  const toast = useToast()
  const cachedInfo = isTauri ? queryCache.get<{ path: string; size_bytes: number }>("settings:dataInfo") : null
  const cachedCounts = isTauri ? queryCache.get<StorageCountsDto>("settings:storageCounts") : null
  const [size, setSize] = useState<Loaded<number>>(() => cachedInfo ? { state: "ok", value: cachedInfo.size_bytes } : { state: "loading" })
  const [counts, setCounts] = useState<Loaded<StorageCountsDto>>(() => cachedCounts ? { state: "ok", value: cachedCounts } : { state: "loading" })
  const [dataPath, setDataPath] = useState<string | null>(() => cachedInfo?.path ?? null)
  const [dialog, setDialog] = useState<null | "export" | "cleanup">(null)
  // 选择文件并预览中 / 已有预览（确认前可重新选择文件）
  const [previewing, setPreviewing] = useState(false)
  const [preview, setPreview] = useState<ImportPreviewDto | null>(null)
  const disabled = !cfg.ready

  const load = useCallback(() => {
    if (!isTauri) {
      setSize({ state: "failed", reason: t("浏览器预览不读取本机数据") })
      setCounts({ state: "failed", reason: t("浏览器预览不读取本机数据") })
      return
    }
    api.dataInfo().then((info) => { queryCache.set("settings:dataInfo", info); setSize({ state: "ok", value: info.size_bytes }); setDataPath(info.path) }, (reason) => setSize({ state: "failed", reason: String(reason) }))
    settingsApi.storageCounts().then((value) => { queryCache.set("settings:storageCounts", value); setCounts({ state: "ok", value }) }, (reason) => setCounts({ state: "failed", reason: String(reason) }))
  }, [t])
  useEffect(load, [load])

  // 导入分两步（D-26）：先选文件看预览，确认后才写入
  const pickImport = () => {
    setPreviewing(true)
    api.previewImportFile()
      .then((result) => {
        // 用户在文件选择器里取消，保留原来的预览
        if (result) setPreview(result)
      })
      // 格式不支持等整体错误：提示原因，导入按钮仍可重新选择文件
      .catch((reason) => toast.danger(t("无法读取备份"), String(reason)))
      .finally(() => setPreviewing(false))
  }

  const tile = (label: string, loaded: Loaded<unknown>, text: string | null) => (
    <div className="flex min-w-0 flex-1 flex-col justify-center gap-1 rounded-[14px] bg-jn-well px-3.5 py-2.5">
      <span className="text-[12px] text-jn-text-3">{label}</span>
      <span className="tnum truncate text-[20px] font-semibold text-jn-text" title={loaded.state === "failed" ? loaded.reason : undefined}>
        {loaded.state === "loading" ? t("读取中…") : loaded.state === "failed" ? "—" : text ?? "—"}
      </span>
    </div>
  )

  const failure = size.state === "failed" ? size.reason : counts.state === "failed" ? counts.reason : null
  const sizeText = size.state === "ok" ? formatBytes(size.value) : null
  const sizeValue = sizeText ? sizeText.replace(/\s*[A-Za-z]+$/, "") : "—"
  const sizeUnit = sizeText ? sizeText.match(/[A-Za-z]+$/)?.[0] ?? "" : size.state === "loading" ? t("读取中") : t("未知")

  return (
    <>
      <SettingsGroup icon={Database} title={t("存储位置")}>
        <div className="flex flex-col gap-3 border-t border-jn-line py-3">
          <div className="flex items-end gap-1.5">
            <span className="tnum text-[26px] leading-none font-bold text-jn-text">{sizeValue}</span>
            <span className="pb-0.5 text-[13px] font-semibold text-jn-text-2">{sizeUnit}</span>
            <span className="min-w-0 flex-1" />
            <span className="truncate text-[12px] font-medium text-jn-text-3" title={dataPath ?? "%LOCALAPPDATA%\\Jolu"}>{dataPath ?? "%LOCALAPPDATA%\\Jolu"}</span>
          </div>
          <div className="flex gap-3">
            {tile(t("统计数据"), size, sizeText)}
            {tile(t("请求记录"), counts, counts.state === "ok" ? t("{count} 条", { count: formatCount(counts.value.requests) }) : null)}
            {tile(t("会话索引"), counts, counts.state === "ok" ? t("{count} 个", { count: formatCount(counts.value.sessions) }) : null)}
          </div>
          {failure && isTauri && <p role="alert" className="text-[12px] text-jn-danger">{t("本地数据概览读取失败：{failure}", { failure })}</p>}
        </div>
        <SettingsRow
          title={t("Jolu 数据目录")}
          control={<ActionButton disabled={!isTauri} onClick={() => void api.openDataDirectory().catch((reason) => toast.danger(t("打开数据目录失败"), String(reason)))}>{t("打开文件夹")}</ActionButton>}
        />
        <SettingsRow
          title={t("Skills 扫描目录")}
          desc={t("项目与全局目录在 Skills 模块里改")}
          control={<ActionButton tone="soft" onClick={onOpenSkills}>{t("前往 Skills")}<ChevronRight aria-hidden className="size-3.5" /></ActionButton>}
        />
      </SettingsGroup>

      <SettingsGroup icon={Archive} title={t("历史数据保留")}>
        <SettingsRow
          title={t("自动清理规则")}
          desc={t("只清理 Jolu 自己的记录，不动原始会话文件")}
          control={
            <SelectButton
              label={t("自动清理规则")}
              value={String(cfg.settings.retention_days ?? "")}
              disabled={disabled || cfg.isSaving("retention_days")}
              onChange={(v) => void cfg.setRetentionDays(v ? Number(v) : null)}
              options={[{ value: "", label: t("不自动清理") }, ...RETENTION_OPTIONS.map((n) => ({ value: String(n), label: t("保留 {n} 天", { n }) }))]}
            />
          }
        />
        <SettingsRow
          title={t("手动清理历史")}
          desc={t("清理前会列出将删除的条目")}
          control={<ActionButton disabled={!isTauri} onClick={() => setDialog("cleanup")}>{t("预览清理")}</ActionButton>}
        />
      </SettingsGroup>

      <SettingsGroup icon={Upload} title={t("导入与导出")}>
        <SettingsRow
          title={t("导入已有数据")}
          desc={t("导入前先预览，同名账号不会被覆盖")}
          control={<ActionButton busy={previewing} disabled={!isTauri || preview !== null} onClick={pickImport}>{previewing ? t("读取中…") : t("导入数据")}</ActionButton>}
        />
        {preview && (
          <ImportPreviewCard
            key={preview.token}
            preview={preview}
            onImported={load}
            onExpired={() => setPreview(null)}
            onClose={() => {
              void api.discardImport(preview.token).catch(() => {})
              setPreview(null)
            }}
          />
        )}
        <SettingsRow
          title={t("导出本地数据")}
          desc={t("导出文件不含 API Key 和登录凭据")}
          control={<ActionButton icon={<Download aria-hidden className="size-3.5" />} disabled={!isTauri} onClick={() => setDialog("export")}>{t("导出数据")}</ActionButton>}
        />
        <div className="mb-4 flex items-center gap-2.5 rounded-[14px] bg-jn-well p-3.5 text-[12px] text-jn-text-3">
          <Info aria-hidden className="size-4 shrink-0" />
          {t("导出文件不包含 API Key、登录凭证和原始会话正文。")}
        </div>
      </SettingsGroup>

      {dialog === "export" && <ExportDialog onClose={() => setDialog(null)} />}
      {dialog === "cleanup" && (
        <CleanupDialog
          initialDays={cfg.settings.retention_days ?? 90}
          onClose={() => setDialog(null)}
          onExport={() => setDialog("export")}
          onDone={() => { setDialog(null); load() }}
        />
      )}
    </>
  )
}

/**
 * 导入预览卡片（画板 100 · 05）：文件名、有效 / 重复 / 无效三个数字，确认后只导入有效且不重复的记录。
 * 「查看原因」展开列表与「取消 / 关闭」按钮画板未画，待确认。
 */
function ImportPreviewCard({ preview, onImported, onExpired, onClose }: {
  preview: ImportPreviewDto
  onImported: () => void
  onExpired: () => void
  onClose: () => void
}) {
  const { t } = useI18n()
  const toast = useToast()
  const [busy, setBusy] = useState(false)
  const [done, setDone] = useState<ImportSummaryDto | null>(null)
  const [showReasons, setShowReasons] = useState(false)

  const confirm = () => {
    setBusy(true)
    api.confirmImport(preview.token)
      .then((summary) => { setDone(summary); onImported() })
      .catch((reason) => {
        toast.danger(t("导入失败", undefined, "settings"), String(reason))
        // 预览只能用一次：失败或过期后都要重新选择文件
        onExpired()
      })
      .finally(() => setBusy(false))
  }

  return (
    <section aria-label={t("导入预览")} className="mb-4 flex flex-col gap-3 rounded-[16px] border border-jn-line bg-jn-well p-4">
      <h4 className="text-sm font-semibold text-jn-text">{t("导入预览")}</h4>
      <p className="break-all text-[12px] leading-normal text-jn-text-3">{t("{file} · 校验完成后才能确认。", { file: preview.file_name || t("备份文件") })}</p>
      <p className="tnum text-xs text-jn-text">{importCountsText(preview)}</p>
      <p className="flex flex-wrap items-center gap-2 text-[12px] text-jn-text-3">
        {t("重复项跳过；无效项可查看原因。")}
        {preview.invalid > 0 && (
          <button type="button" aria-expanded={showReasons} onClick={() => setShowReasons((v) => !v)}
            className="rounded text-jn-primary-ink outline-none hover:underline focus-visible:outline-2 focus-visible:outline-jn-primary">
            {showReasons ? t("收起原因") : t("查看原因")}
          </button>
        )}
      </p>
      {showReasons && (
        <ul className="flex flex-col gap-1 rounded-[12px] bg-jn-surface p-3 text-[12px] text-jn-text-3">
          {preview.invalid_reasons.map((reason, index) => <li key={index} className="break-all">{reason}</li>)}
          {preview.invalid > preview.invalid_reasons.length && <li>{t("仅显示前 {count} 条原因。", { count: preview.invalid_reasons.length })}</li>}
        </ul>
      )}
      {done ? (
        <div className="flex items-center gap-3">
          <p role="status" className="flex-1 text-[12px] text-jn-primary-ink">{importDoneText(done)}</p>
          <ActionButton onClick={onClose}>{t("关闭")}</ActionButton>
        </div>
      ) : (
        <div className="flex gap-2">
          <ActionButton tone="accent" icon={<Upload aria-hidden className="size-4" />} busy={busy} disabled={preview.valid === 0} onClick={confirm}>
            {t("导入 {count} 条", { count: formatCount(preview.valid) })}
          </ActionButton>
          <ActionButton disabled={busy} onClick={onClose}>{t("取消")}</ActionButton>
        </div>
      )}
    </section>
  )
}
