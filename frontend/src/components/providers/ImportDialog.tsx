import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { useI18n } from "@/i18n"
import { api, isTauri } from "@/lib/api"
import { cn } from "@/lib/utils"
import { useToast } from "@/components/ui/Toast"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import magpieLogo from "@/assets/platforms/magpie.png"
import ccSwitchLogo from "@/assets/platforms/cc-switch.png"
import { Icon } from "@/icons"
import { Banner, Button, Checkbox, Count, Dialog, Input, Tabs, Tag } from "@/ui"
import {
  SOURCE_PATHS, buildSourceTabs, defaultSelectedDraftReferences, draftOriginSubTag,
  draftSubtitle, formatSelectionFooter, groupImportDrafts, groupLocationHint,
  importToastDetail, importToastTitle, initialSelectedReferences, isLocalClientLink,
  isSubscriptionHandover, mergeCustomMagpieItems, partitionGroupDrafts, protocolLabel,
  selectFreshInScope, selectableReferences, selectedHandoverCount, setScopeSelection,
  sourceLabel, splitSourceGroups, toggleReference,
  type ImportApplyFailure, type ImportDraft, type ImportGroup, type ImportScanItem,
  type ImportSkipped,
} from "./importDrafts"

/** 各本机导入来源的品牌图标（Magpie / CC Switch / Claude Code / Codex） */
function ImportSourceIcon({ source, size = 16, className }: { source: string; size?: number; className?: string }) {
  if (source === "magpie") {
    return (
      <img
        src={magpieLogo}
        width={size}
        height={size}
        alt=""
        aria-hidden
        draggable={false}
        className={cn("shrink-0 rounded-[4px] object-contain", className)}
      />
    )
  }
  if (source === "cc-switch") {
    return (
      <img
        src={ccSwitchLogo}
        width={size}
        height={size}
        alt=""
        aria-hidden
        draggable={false}
        className={cn("shrink-0 object-contain", className)}
      />
    )
  }
  if (source === "claude-code") {
    return <PlatformLogo platform="claude" size={size} className={className} />
  }
  if (source === "codex") {
    return <PlatformLogo platform="codex" size={size} className={className} />
  }
  return <Icon name="layers" size={size <= 14 ? "xs" : "sm"} className={className} />
}

/**
 * 从本机导入（R1-41 + Magpie 一/二期）：按来源清晰分类展示 Magpie、CC Switch、Claude Code、Codex 的
 * API 上游与订阅/插件账号；支持顶部来源页签筛选、单来源整组全选与底栏按来源拆分计数；
 * 键与令牌均不出后端，草稿只显示掩码，成功后由后端广播 connections-changed 自动刷新。
 */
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
    api.providersImportScan()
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
      const res = await api.providersImportScanMagpie(path, pass ?? null)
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
      const picked = await api.providersImportPickMagpie(mode)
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
    api.providersImportApply([...selected], autoServe)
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

function SourceSectionCard({
  group,
  selected,
  busy,
  onToggleOne,
  onToggleGroup,
}: {
  group: ImportGroup
  selected: ReadonlySet<string>
  busy: boolean
  onToggleOne: (reference: string) => void
  onToggleGroup: (checked: boolean) => void
}) {
  const { t } = useI18n()
  const { api: apiDrafts, subscription: subDrafts } = partitionGroupDrafts(group.drafts)
  const hasBothKinds = apiDrafts.length > 0 && subDrafts.length > 0
  const selectedCount = group.drafts.reduce((n, d) => n + (selected.has(d.reference) ? 1 : 0), 0)
  const allChecked = group.drafts.length > 0 && selectedCount === group.drafts.length
  const indeterminate = selectedCount > 0 && selectedCount < group.drafts.length

  return (
    <section
      aria-label={t("来自 {label}", { label: group.label })}
      className="flex flex-col overflow-hidden rounded-[18px] border border-jn-line bg-jn-surface"
    >
      {/* 来源分组头：用品牌图标一眼区分 Magpie / CC Switch / Claude Code / Codex，并支持按来源一键全选 */}
      <header className="flex items-center gap-2.5 border-b border-jn-line bg-jn-well/65 px-3.5 py-2.5">
        <Checkbox
          checked={allChecked}
          indeterminate={indeterminate}
          disabled={busy}
          aria-label={t("全选 {label} 的条目", { label: group.label })}
          onChange={onToggleGroup}
        />
        {group.source === "magpie" ? (
          <span className="inline-flex size-6 shrink-0 items-center justify-center overflow-hidden rounded-[7px] shadow-jn-surface">
            <ImportSourceIcon source="magpie" size={24} className="rounded-none" />
          </span>
        ) : (
          <span className="inline-flex size-6 shrink-0 items-center justify-center rounded-[7px] bg-jn-surface text-jn-text-2 shadow-jn-surface">
            <ImportSourceIcon source={group.source} size={16} />
          </span>
        )}
        <div className="flex min-w-0 flex-1 items-baseline gap-2">
          <span className="shrink-0 text-[13px] font-bold text-jn-text">{group.label}</span>
          <span className="truncate font-mono text-[11px] text-jn-text-3">{groupLocationHint(group)}</span>
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {selectedCount > 0 && <Count tone="primary">{t("已选 {count}", { count: selectedCount })}</Count>}
          <Count>{t("{count} 条", { count: group.drafts.length })}</Count>
        </div>
      </header>

      <div className="flex flex-col gap-2.5 p-2.5">
        {apiDrafts.length > 0 && (
          <div className="flex flex-col gap-1.5">
            {hasBothKinds && (
              <div className="flex items-center justify-between px-1.5 pt-0.5 text-[11px] font-semibold text-jn-text-3">
                <span>{t("API 密钥 / 中转站")}</span>
                <span className="tnum font-mono">{apiDrafts.length}</span>
              </div>
            )}
            {apiDrafts.map((draft) => (
              <DraftRow
                key={draft.reference}
                draft={draft}
                checked={selected.has(draft.reference)}
                busy={busy}
                onToggle={() => onToggleOne(draft.reference)}
              />
            ))}
          </div>
        )}

        {subDrafts.length > 0 && (
          <div className="flex flex-col gap-1.5">
            {hasBothKinds && (
              <div className="flex items-center justify-between border-t border-jn-line/70 px-1.5 pt-2 text-[11px] font-semibold text-jn-text-3">
                <span>{t("订阅与插件账号")}</span>
                <span className="tnum font-mono">{subDrafts.length}</span>
              </div>
            )}
            {subDrafts.map((draft) => (
              <DraftRow
                key={draft.reference}
                draft={draft}
                checked={selected.has(draft.reference)}
                busy={busy}
                onToggle={() => onToggleOne(draft.reference)}
              />
            ))}
          </div>
        )}
      </div>
    </section>
  )
}

function DraftRow({
  draft,
  checked,
  busy,
  onToggle,
}: {
  draft: ImportDraft
  checked: boolean
  busy: boolean
  onToggle: () => void
}) {
  const { t } = useI18n()
  const subTag = draftOriginSubTag(draft)
  const handover = isSubscriptionHandover(draft)
  const localLink = isLocalClientLink(draft)

  return (
    <div
      onClick={() => { if (!busy) onToggle() }}
      className={cn(
        "jn-interactive flex cursor-pointer items-center gap-3 rounded-[12px] px-3 py-2",
        checked ? "bg-jn-primary-wash" : "bg-jn-well/70 hover:bg-jn-track/60",
        draft.alreadyExists && !checked && "opacity-75",
        busy && "pointer-events-none opacity-60",
      )}
    >
      <span onClick={(e) => e.stopPropagation()}>
        <Checkbox
          checked={checked}
          disabled={busy}
          aria-label={t("导入 {name}", { name: draft.name })}
          onChange={onToggle}
        />
      </span>
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="flex min-w-0 flex-wrap items-center gap-1.5">
          <span className="truncate text-[13px] font-semibold text-jn-text">{draft.name}</span>
          {subTag && <Tag>{subTag}</Tag>}
          {handover ? (
            <span className="inline-flex h-5 shrink-0 items-center rounded-[6px] bg-jn-warning-soft px-1.5 text-[10px] font-semibold text-jn-warning whitespace-nowrap">
              {t("订阅接管")}
            </span>
          ) : localLink ? (
            <span className="inline-flex h-5 shrink-0 items-center rounded-[6px] bg-jn-info-soft px-1.5 text-[10px] font-semibold text-jn-info whitespace-nowrap">
              {t("本机关联")}
            </span>
          ) : (
            <Tag>{protocolLabel(draft.protocol)}</Tag>
          )}
          {!handover && !localLink && draft.platform === "zcode" && <Tag>Coding Plan</Tag>}
          {draft.alreadyExists && <Tag>{t("已存在")}</Tag>}
        </span>
        <span className="truncate font-mono text-[11.5px] text-jn-text-3">
          {draftSubtitle(draft)}
        </span>
      </span>
      <span className="shrink-0 font-mono text-[11.5px] font-medium text-jn-text-2">{draft.keyMasked}</span>
    </div>
  )
}

function SkippedNotice({
  items,
  scopeSource,
}: {
  items: readonly ImportSkipped[]
  scopeSource: string | null
}) {
  const { t } = useI18n()
  const scopeLabel = scopeSource ? sourceLabel(scopeSource) : ""
  return (
    <details className="rounded-[14px] border border-jn-line bg-jn-well/70 px-3.5 py-2.5 text-[11.5px] text-jn-text-2">
      <summary className="cursor-pointer select-none font-medium text-jn-text">
        {scopeLabel
          ? t("另有 {count} 项 {scope} 暂不支持直接迁移（点击查看）", { count: items.length, scope: scopeLabel })
          : t("另有 {count} 项暂不支持直接迁移（点击查看）", { count: items.length })}
      </summary>
      <ul className="mt-2 flex flex-col gap-1.5 border-t border-jn-line pt-2">
        {items.map((item, index) => (
          <li key={`${item.source}-${item.name}-${index}`} className="flex flex-col gap-0.5">
            <span className="flex flex-wrap items-center gap-1.5 font-medium text-jn-text">
              <span>{item.name}</span>
              {!scopeSource && (
                <Tag className="gap-1">
                  <ImportSourceIcon source={item.source} size={11} />
                  <span>{sourceLabel(item.source)}</span>
                </Tag>
              )}
            </span>
            <span className="text-jn-text-3">{item.reason}</span>
          </li>
        ))}
      </ul>
    </details>
  )
}

function UnavailableSourcesNotice({ groups }: { groups: readonly ImportGroup[] }) {
  const { t } = useI18n()
  return (
    <details className="rounded-[14px] border border-jn-line/80 bg-jn-well/50 px-3.5 py-2 text-[11.5px] text-jn-text-3">
      <summary className="cursor-pointer select-none">
        {t("未检出可导入项：{sources}（查看原因）", { sources: groups.map((g) => g.label).join(t("、")) })}
      </summary>
      <ul className="mt-2 flex flex-col gap-1.5 border-t border-jn-line/80 pt-2">
        {groups.map((group) => (
          <li key={group.source} className="flex flex-col gap-0.5">
            <span className="inline-flex items-center gap-1.5 font-medium text-jn-text-2">
              <ImportSourceIcon source={group.source} size={13} />
              <span>{group.label}</span>
            </span>
            {group.errors.map((err, i) => (
              <span key={i} className="text-jn-text-3">{err}</span>
            ))}
          </li>
        ))}
      </ul>
    </details>
  )
}

function EmptyGuidance({ unavailable }: { unavailable: readonly ImportGroup[] }) {
  const { t } = useI18n()
  return (
    <div className="flex flex-col gap-2.5 rounded-[16px] bg-jn-well p-4 text-xs">
      <span className="font-semibold text-jn-text">{t("没有找到可导入的上游")}</span>
      <span className="text-jn-text-3">{t("会读取以下本机配置里的地址与密钥，只读原文：")}</span>
      <ul className="flex flex-col gap-1.5 pt-1">
        {SOURCE_PATHS.map((item) => (
          <li key={item.source} className="flex items-center gap-2 text-[11.5px]">
            <Tag className="gap-1">
              <ImportSourceIcon source={item.source} size={12} />
              <span>{item.label}</span>
            </Tag>
            <code className="truncate font-mono text-jn-text-2">{t(item.path)}</code>
          </li>
        ))}
      </ul>
      {unavailable.length > 0 && (
        <div className="flex flex-col gap-1 border-t border-jn-line pt-2 text-[11.5px]">
          {unavailable.map((group) => (
            <div key={group.source} className="flex items-baseline gap-2">
              <span className="shrink-0 font-medium text-jn-text-2">{group.label}：</span>
              <span className="text-jn-text-3">{group.errors.join("；")}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}
