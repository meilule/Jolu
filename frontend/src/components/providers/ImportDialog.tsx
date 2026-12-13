import { useToast } from "@/components/ui/Toast"
import { useI18n } from "@/i18n"
import { Icon } from "@/icons"
import { isTauri } from "@/lib/api"
import { providersApi } from "@/lib/providersApi"
import { cn } from "@/lib/utils"
import {
  Banner,
  Button,
  Checkbox,
  Dialog,
  Input,
  Tabs,
  Tag
} from "@/ui"
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState
} from "react"
import {
  SOURCE_PATHS,
  buildSourceTabs,
  defaultSelectedDraftReferences,
  formatSelectionFooter,
  groupImportDrafts,
  importToastDetail,
  importToastTitle,
  initialSelectedReferences,
  mergeCustomMagpieItems,
  selectFreshInScope,
  selectableReferences,
  selectedHandoverCount,
  setScopeSelection,
  sourceLabel,
  splitSourceGroups,
  toggleReference,
  type ImportApplyFailure,
  type ImportScanItem,
  type ImportSkipped
} from "./importDrafts"
import {
  EmptyGuidance,
  ImportSourceIcon,
  SkippedNotice,
  SourceSectionCard,
  UnavailableSourcesNotice
} from "./ImportPreview"

export function ImportDialog({ onClose }: { onClose: () => void }) {
  const { t, locale } = useI18n()
  const toast = useToast()
  const [phase, setPhase] = useState<"scanning" | "ready" | "error">("scanning")
  const [scanError, setScanError] = useState<string | null>(null)
  const [rawItems, setRawItems] = useState<readonly ImportScanItem[]>([])
  const [skipped, setSkipped] = useState<readonly ImportSkipped[]>([])
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set())
  const [activeTab, setActiveTab] = useState<string>("all")
  const [autoServe, setAutoServe] = useState(true)
  const [applying, setApplying] = useState(false)
  const [applyFailures, setApplyFailures] = useState<readonly ImportApplyFailure[]>([])

  // 手动选择 Magpie 便携目录或加密 .magpie-backup 文件的状态
  const [magpieBusy, setMagpieBusy] = useState(false)
  const [magpieNotice, setMagpieNotice] = useState<string | null>(null)
  const [magpieError, setMagpieError] = useState<string | null>(null)
  const [pendingBackup, setPendingBackup] = useState<{ path: string; label: string } | null>(null)
  const [passphrase, setPassphrase] = useState("")
  const scan = useRef(0)

  const groups = useMemo(() => groupImportDrafts(rawItems), [rawItems])
  const { active: activeGroups, unavailable: unavailableGroups } = useMemo(
    () => splitSourceGroups(groups),
    [groups],
  )
  const tabs = useMemo(() => buildSourceTabs(groups, skipped), [groups, skipped, locale])

  const effectiveTab = tabs.some((tab) => tab.key === activeTab) ? activeTab : "all"

  const visibleGroups = useMemo(
    () => (effectiveTab === "all" ? activeGroups : activeGroups.filter((g) => g.source === effectiveTab)),
    [activeGroups, effectiveTab],
  )
  const visibleDrafts = useMemo(
    () => visibleGroups.flatMap((g) => g.drafts),
    [visibleGroups],
  )
  const visibleSkipped = useMemo(
    () => (effectiveTab === "all" ? skipped : skipped.filter((item) => item.source === effectiveTab)),
    [skipped, effectiveTab],
  )

  const load = useCallback(() => {
    const id = ++scan.current
    setPhase("scanning")
    setScanError(null)
    setMagpieError(null)
    setMagpieNotice(null)
    setApplyFailures([])
    setPendingBackup(null)
    setPassphrase("")
    providersApi.providersImportScan()
      .then((result) => {
        if (scan.current !== id) return
        const nextGroups = groupImportDrafts(result.drafts)
        setRawItems(result.drafts)
        setSkipped(result.skipped ?? [])
        setSelected(new Set(initialSelectedReferences(nextGroups)))
        setActiveTab("all")
        setPhase("ready")
      })
      .catch((reason) => {
        if (scan.current !== id) return
        setScanError(String(reason))
        setPhase("error")
      })
  }, [])
  useEffect(() => { load() }, [load])

  const loadCustomMagpie = async (path: string, pass?: string | null) => {
    setMagpieBusy(true)
    setMagpieError(null)
    setApplyFailures([])
    try {
      const res = await providersApi.providersImportScanMagpie(path, pass ?? null)
      if (res.needsPassphrase) {
        setPendingBackup({ path, label: res.fromLabel })
        setPassphrase("")
        setMagpieNotice(null)
        return
      }
      setPendingBackup(null)
      setPassphrase("")
      const merged = mergeCustomMagpieItems(rawItems, res.drafts)
      setRawItems(merged)
      setSkipped((prev) => [...prev.filter((item) => item.source !== "magpie"), ...res.skipped])
      const freshRefs = defaultSelectedDraftReferences(res.drafts)
      setSelected((prev) => {
        const next = new Set([...prev].filter((r) => !r.startsWith("magpie")))
        for (const r of freshRefs) next.add(r)
        return next
      })
      if (res.drafts.length > 0 || res.skipped.length > 0) {
        setActiveTab("magpie")
      }
      setMagpieNotice(
        res.drafts.length > 0
          ? t("已从 {from} 读取 {count} 条可导入条目", { from: res.fromLabel, count: res.drafts.length })
          : t("{from} 中没有可导入的供应商或订阅条目", { from: res.fromLabel }),
      )
      setPhase("ready")
    } catch (reason) {
      setMagpieError(String(reason))
    } finally {
      setMagpieBusy(false)
    }
  }

  const pickMagpie = async (mode: "folder" | "backup") => {
    if (applying || magpieBusy || !isTauri) return
    setMagpieError(null)
    try {
      const picked = await providersApi.providersImportPickMagpie(mode)
      if (!picked) return
      await loadCustomMagpie(picked, null)
    } catch (reason) {
      setMagpieError(String(reason))
    }
  }

  const total = selectableReferences(groups).length
  const visibleTotal = visibleDrafts.length
  const visibleSelectedCount = visibleDrafts.reduce(
    (count, item) => count + (selected.has(item.reference) ? 1 : 0),
    0,
  )
  const visibleAllChecked = visibleTotal > 0 && visibleSelectedCount === visibleTotal
  const visibleIndeterminate = visibleSelectedCount > 0 && visibleSelectedCount < visibleTotal
  const handoverSelected = selectedHandoverCount(groups, selected)

  const apply = () => {
    if (applying || selected.size === 0) return
    setApplying(true)
    setApplyFailures([])
    providersApi.providersImportApply([...selected], autoServe)
      .then(({ created, failed }) => {
        if (created.length > 0) {
          const detail = importToastDetail(created)
          toast.success(
            importToastTitle(created),
            autoServe && detail ? t("已自动加入模型池并拉取模型 · {detail}", { detail }) : detail,
          )
        }
        if (failed.length === 0) {
          onClose()
          return
        }
        const failedRefs = new Set(failed.map((item) => item.reference))
        const succeededRefs = new Set([...selected].filter((ref) => !failedRefs.has(ref)))
        if (succeededRefs.size > 0) {
          setRawItems((prev) =>
            prev.map((item) =>
              !("reference" in item) || !succeededRefs.has(item.reference)
                ? item
                : { ...item, alreadyExists: true },
            ),
          )
        }
        setSelected(failedRefs)
        setApplyFailures(failed)
      })
      .catch((reason) => toast.danger(t("导入未完成"), String(reason)))
      .finally(() => setApplying(false))
  }

  return (
    <Dialog
      open
      onOpenChange={(next) => { if (!next && !applying) onClose() }}
      preventClose={applying}
      width="lg"
      panelClassName="h-[min(620px,calc(100dvh-100px))]"
      title={t("从本机导入")}
      description={t("按来源整理 Magpie、CC Switch、Claude Code、Codex 的配置草稿；密钥只显示掩码，不改写来源文件。")}
      subheader={
        <div className="flex flex-wrap items-center justify-between gap-2">
          {phase === "ready" && tabs.length > 1 ? (
            <Tabs
              style="segment"
              value={effectiveTab}
              onChange={setActiveTab}
              items={tabs.map((tab) => ({
                key: tab.key,
                label: (
                  <span className="inline-flex items-center gap-1.5">
                    {tab.key !== "all" && <ImportSourceIcon source={tab.key} size={14} />}
                    <span>{tab.label}</span>
                    <span className="tnum font-mono text-[10.5px] opacity-75">{tab.count}</span>
                  </span>
                ),
              }))}
            />
          ) : (
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-xs font-medium text-jn-text-3">{t("扫描来源：")}</span>
              {SOURCE_PATHS.map((src) => (
                <Tag key={src.source} className="gap-1">
                  <ImportSourceIcon source={src.source} size={12} />
                  <span>{src.label}</span>
                </Tag>
              ))}
            </div>
          )}
          <Button kind="ghost" size="sm" icon="refresh" disabled={applying || magpieBusy || phase === "scanning"} onClick={load}>
            {t("重新扫描")}
          </Button>
        </div>
      }
      footerStart={formatSelectionFooter(groups, selected, total)}
      actions={
        <>
          <Button kind="ghost" size="md" disabled={applying} onClick={onClose}>{t("取消")}</Button>
          <Button kind="primary" size="md" icon="download" loading={applying} disabled={applying || selected.size === 0} onClick={apply}>
            {selected.size > 0 ? t("导入所选 {count} 条", { count: selected.size }) : t("导入所选")}
          </Button>
        </>
      }
    >
      {/* 第 2 行：当前范围批量勾选 + Magpie 便携目录/备份入口 */}
      <div className="flex flex-wrap items-center justify-between gap-2 px-0.5">
        {phase === "ready" && visibleTotal > 0 ? (
          <div className="flex items-center gap-2">
            <div
              onClick={() => { if (!applying) setSelected((cur) => setScopeSelection(cur, visibleDrafts, !visibleAllChecked)) }}
              className={cn(
                "inline-flex cursor-pointer select-none items-center gap-2 text-xs font-semibold text-jn-text",
                applying && "pointer-events-none opacity-50",
              )}
            >
              <span onClick={(e) => e.stopPropagation()}>
                <Checkbox
                  checked={visibleAllChecked}
                  indeterminate={visibleIndeterminate}
                  disabled={applying}
                  label={effectiveTab === "all" ? t("全选全部条目") : t("全选 {source} 条目", { source: sourceLabel(effectiveTab) })}
                  onChange={(checked) => setSelected((cur) => setScopeSelection(cur, visibleDrafts, checked))}
                />
              </span>
              <span>
                {effectiveTab === "all"
                  ? t("全选（{selected}/{total}）", { selected: visibleSelectedCount, total: visibleTotal })
                  : `${sourceLabel(effectiveTab)} (${visibleSelectedCount}/${visibleTotal})`}
              </span>
            </div>
            <Button
              kind="ghost"
              size="sm"
              disabled={applying}
              onClick={() => setSelected((cur) => selectFreshInScope(cur, visibleDrafts))}
            >
              {t("仅选新增")}
            </Button>
          </div>
        ) : (
          <span className="text-[11.5px] text-jn-text-3">{t("支持直接读取 Magpie 便携目录或加密备份")}</span>
        )}
        <div className="flex items-center gap-1">
          <Button
            kind="ghost"
            size="sm"
            icon="openFolder"
            disabled={applying || magpieBusy || !isTauri}
            onClick={() => void pickMagpie("folder")}
          >
            {t("Magpie 目录")}
          </Button>
          <Button
            kind="ghost"
            size="sm"
            icon="key"
            disabled={applying || magpieBusy || !isTauri}
            onClick={() => void pickMagpie("backup")}
          >
            {t("Magpie 备份")}
          </Button>
        </div>
      </div>

      {/* .magpie-backup 加密备份口令输入条 */}
      {pendingBackup && (
        <form
          className="flex flex-wrap items-center gap-2 rounded-[14px] border border-jn-line bg-jn-well p-3"
          onSubmit={(event) => {
            event.preventDefault()
            if (passphrase.trim() && !magpieBusy) void loadCustomMagpie(pendingBackup.path, passphrase)
          }}
        >
          <span className="w-full text-[12px] font-medium text-jn-text">
            {t("{label} 已加密，请输入 Magpie 备份口令（仅在后端内存解密，不保存口令）：", { label: pendingBackup.label })}
          </span>
          <Input
            type="password"
            size="md"
            value={passphrase}
            disabled={magpieBusy}
            onChange={(event) => { setPassphrase(event.target.value); setMagpieError(null) }}
            placeholder={t("输入 Magpie 备份口令")}
            aria-label={t("Magpie 备份口令")}
            className="min-w-[200px] flex-1"
          />
          <Button kind="primary" size="sm" type="submit" loading={magpieBusy} disabled={magpieBusy || !passphrase.trim()}>
            {t("解密读取")}
          </Button>
          <Button
            kind="ghost"
            size="sm"
            disabled={magpieBusy}
            onClick={() => { setPendingBackup(null); setPassphrase(""); setMagpieError(null) }}
          >
            {t("取消")}
          </Button>
        </form>
      )}

      {magpieError && (
        <Banner tone="danger">
          {t("Magpie 读取失败：{error}", { error: magpieError })}
        </Banner>
      )}

      {magpieNotice && !magpieError && (
        <Banner tone="info">
          {magpieNotice}
        </Banner>
      )}

      {phase === "scanning" && (
        <div role="status" className="flex items-center justify-center gap-2 py-12 text-xs text-jn-text-3">
          <Icon name="loading" size="md" className="animate-spin" />
          {t("正在扫描本机配置…")}
        </div>
      )}

      {phase === "error" && (
        <Banner tone="danger" action={<Button kind="ghost" size="sm" onClick={load}>{t("重新扫描")}</Button>}>
          {t("扫描失败：{error}", { error: scanError })}
        </Banner>
      )}

      {phase === "ready" && (
        <>
          {handoverSelected > 0 && (
            <Banner tone="warning">
              {t("已勾选 {count} 项订阅接管：导入时将验证或刷新令牌（Codex / 过期 Qoder 会轮换刷新令牌）；迁入后请在 Magpie 停用对应账号，避免双开互踢。", { count: handoverSelected })}
            </Banner>
          )}

          {applyFailures.length > 0 && (
            <Banner tone="danger">
              <div className="flex flex-col gap-1">
                <span className="font-semibold">{t("有 {count} 项未完成导入（已保留其勾选状态，已成功的条目已写入）：", { count: applyFailures.length })}</span>
                {applyFailures.map((item) => (
                  <span key={item.reference} className="text-[11px]">
                    {item.name}：{item.reason}
                  </span>
                ))}
              </div>
            </Banner>
          )}

          {total === 0 && <EmptyGuidance unavailable={unavailableGroups} />}

          {visibleGroups.length > 0 && (
            <div className="flex flex-col gap-3">
              {visibleGroups.map((group) => (
                <SourceSectionCard
                  key={group.source}
                  group={group}
                  selected={selected}
                  busy={applying}
                  onToggleOne={(reference) => setSelected((current) => toggleReference(current, reference))}
                  onToggleGroup={(checked) => setSelected((current) => setScopeSelection(current, group.drafts, checked))}
                />
              ))}
            </div>
          )}

          {visibleSkipped.length > 0 && (
            <SkippedNotice items={visibleSkipped} scopeSource={effectiveTab === "all" ? null : effectiveTab} />
          )}

          {total > 0 && effectiveTab === "all" && unavailableGroups.length > 0 && (
            <UnavailableSourcesNotice groups={unavailableGroups} />
          )}

          {total > 0 && (
            <div
              onClick={() => { if (!applying) setAutoServe((v) => !v) }}
              className="jn-interactive flex cursor-pointer items-center gap-2.5 rounded-[12px] bg-jn-well px-3 py-2.5"
            >
              <span onClick={(e) => e.stopPropagation()}>
                <Checkbox
                  checked={autoServe}
                  disabled={applying}
                  aria-label={t("导入后直接加入模型池")}
                  onChange={setAutoServe}
                />
              </span>
              <span className="min-w-0 flex-1 text-[12px] font-semibold text-jn-text">
                {t("导入后直接加入模型池并拉取模型（同厂商自动合并）")}
              </span>
            </div>
          )}

          <p className="text-[11.5px] text-jn-text-3">
            {t("指向本机回环的网关地址会自动跳过；已有相同密钥、地址或账号身份的连接会标为「已存在」且默认不勾选。")}
          </p>
        </>
      )}
    </Dialog>
  )
}
