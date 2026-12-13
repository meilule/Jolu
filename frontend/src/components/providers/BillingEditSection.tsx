import { SelectField } from "@/components/ui/SelectField"
import { useToast } from "@/components/ui/Toast"
import { i18nKey,t,useI18n } from "@/i18n"
import { Icon } from "@/icons"
import { api,isTauri,type PricingOverrideDto,type UpstreamPricingSyncResultDto } from "@/lib/api"
import { providersApi } from "@/lib/providersApi"
import { cn } from "@/lib/utils"
import { Collapse } from "@/motion"
import type { Connection } from "@/types"
import { Button,Input } from "@/ui"
import { useCallback,useEffect,useState } from "react"

export type BillingMode = "auto" | "api" | "subscription" | "free"

const BILLING_OPTIONS = [
  { value: "auto", label: i18nKey("自动（API 按量 / 订阅按等价）") },
  { value: "api", label: i18nKey("API 实付（计入实付支出）") },
  { value: "subscription", label: i18nKey("订阅等价（参考市场 API 价）") },
  { value: "free", label: i18nKey("免费 / 计 $0（明确计为免费）") },
]

const PRESET_MULTIPLIERS = [0.2, 0.5, 1, 1.5]

export function parseBillingMultiplier(raw: string): { value: number; valid: boolean } {
  const trimmed = raw.trim()
  if (!trimmed) return { value: 1, valid: true }
  const value = Number(trimmed)
  return { value, valid: Number.isFinite(value) && value >= 0 && value <= 1000 }
}

function summaryChipText(mode: BillingMode, multRaw: string, isApi: boolean): string {
  if (mode === "free") return t("免费 · 计 $0")
  const { value, valid } = parseBillingMultiplier(multRaw)
  const multLabel = valid ? `${Number(value.toFixed(2))}×` : t("倍率无效")
  if (mode === "api") return t("实付 · {mult}", { mult: multLabel })
  if (mode === "subscription") return t("订阅等价 · {mult}", { mult: multLabel })
  return isApi ? t("按量 · {mult}", { mult: multLabel }) : t("自动 · {mult}", { mult: multLabel })
}

/**
 * 连接编辑弹窗内的「费用计费」可折叠分区：
 * - 默认折叠为单行摘要，避免干扰改名/换 Key 等常规操作；
 * - 口径与倍率状态受控于编辑弹窗，跟随底部唯一「保存」按钮一并提交；
 * - API Key 且配置了上游地址时，支持探测 new-api `/api/pricing` 或 OpenRouter 自动同步单模型价目。
 */
export function BillingEditSection({
  account,
  billingMode,
  multDraft,
  dirty,
  onBillingModeChange,
  onMultDraftChange,
  onChanged,
}: {
  account: Connection
  billingMode: BillingMode
  multDraft: string
  dirty: boolean
  onBillingModeChange: (mode: BillingMode) => void
  onMultDraftChange: (value: string) => void
  onChanged: () => void
}) {
  const { t } = useI18n()
  const toast = useToast()
  const [expanded, setExpanded] = useState(false)

  const [overrides, setOverrides] = useState<PricingOverrideDto[]>([])
  const [adding, setAdding] = useState(false)
  const [modelId, setModelId] = useState("")
  const [inPrice, setInPrice] = useState("")
  const [outPrice, setOutPrice] = useState("")
  const [crPrice, setCrPrice] = useState("0")

  const [syncing, setSyncing] = useState(false)
  const [syncResult, setSyncResult] = useState<UpstreamPricingSyncResultDto | null>(null)
  const [syncError, setSyncError] = useState<string | null>(null)

  const loadOverrides = useCallback(async () => {
    if (!isTauri) return
    try {
      const cat = await api.pricingCatalog()
      setOverrides(cat.connection_overrides.filter((o) => o.scope === account.id))
    } catch {
      // 忽略静默错误
    }
  }, [account.id])

  useEffect(() => {
    setSyncResult(null)
    setSyncError(null)
    void loadOverrides()
  }, [account.id, loadOverrides])

  const parsed = parseBillingMultiplier(multDraft)
  const canSyncUpstream = account.kind === "api" && Boolean(account.baseUrl?.trim())

  const syncUpstream = async (group?: string) => {
    if (!isTauri) return toast.info(t("浏览器预览仅演示界面"))
    if (!parsed.valid) return toast.warn(t("请先填写 0 到 1000 之间的有效倍率"))
    setSyncing(true)
    setSyncError(null)
    try {
      const discount = billingMode === "free" ? 1 : parsed.value
      const result = await providersApi.connectionSyncUpstreamPricing(account.id, group ?? null, discount)
      setSyncResult(result)
      toast.success(t("上游价目同步完成"), result.note)
      await loadOverrides()
      onChanged()
    } catch (err) {
      const msg = String(err)
      setSyncError(msg)
      toast.warn(t("未自动获取到上游价目"), msg)
    } finally {
      setSyncing(false)
    }
  }

  const saveOverride = async () => {
    if (!isTauri) return
    const mid = modelId.trim()
    const i = Number(inPrice.trim())
    const o = Number(outPrice.trim())
    const cr = crPrice.trim() ? Number(crPrice.trim()) : 0
    if (!mid || !Number.isFinite(i) || i < 0 || !Number.isFinite(o) || o < 0 || !Number.isFinite(cr) || cr < 0) {
      return toast.warn(t("请填写模型 ID（或 *）和有效的非负美元单价"))
    }
    try {
      await api.pricingUpsertOverride({
        scope: account.id,
        model_id: mid,
        display_name: mid,
        input: i,
        output: o,
        cache_read: cr,
        cache_write: null,
        cache_write_1h: null,
        long_ctx_threshold: null,
        long_ctx_input: null,
        long_ctx_output: null,
        long_ctx_cache_read: null,
        long_ctx_cache_write: null,
      })
      toast.success(t("已为本连接设置「{modelId}」专属到手价", { modelId: mid }))
      setModelId("")
      setInPrice("")
      setOutPrice("")
      setCrPrice("0")
      setAdding(false)
      await loadOverrides()
      onChanged()
    } catch (err) {
      toast.danger(t("保存专属价目失败"), String(err))
    }
  }

  const deleteOverride = async (mid: string) => {
    if (!isTauri) return
    try {
      await api.pricingDeleteOverride(account.id, mid)
      toast.success(t("已移除本连接的「{modelId}」专属价目", { modelId: mid }))
      await loadOverrides()
      onChanged()
    } catch (err) {
      toast.danger(t("移除失败"), String(err))
    }
  }

  return (
    <section className="flex flex-col overflow-hidden rounded-[16px] border border-jn-line bg-jn-well">
      <button
        type="button"
        aria-expanded={expanded}
        onClick={() => setExpanded((v) => !v)}
        className="flex min-h-[44px] w-full items-center gap-2 px-3.5 py-2 text-left outline-none hover:bg-jn-track/40"
      >
        <Icon name={expanded ? "expand" : "next"} size="xs" className="shrink-0 text-jn-text-3" />
        <span className="text-[13px] font-bold text-jn-text">{t("费用计费")}</span>
        <span className="min-w-0 flex-1 truncate text-[11.5px] text-jn-text-3">
          {summaryChipText(billingMode, multDraft, account.kind === "api")}
          {overrides.length > 0 ? t(" · {count} 个专属价", { count: overrides.length }) : ""}
        </span>
        {dirty && (
          <span className="shrink-0 rounded-full bg-jn-primary-wash px-2 py-0.5 text-[10.5px] font-semibold text-jn-primary-ink">
            {t("未保存")}
          </span>
        )}
        <span className="shrink-0 text-[11.5px] font-semibold text-jn-primary-ink">
          {expanded ? t("收起") : t("展开设置")}
        </span>
      </button>

      <Collapse open={expanded}>
        <div className="flex flex-col gap-2.5 border-t border-jn-line/80 px-3.5 pt-3 pb-3.5">
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-[1fr_116px]">
            <div className="flex min-w-0 flex-col gap-1">
              <span className="text-note text-jn-text-3">{t("计费口径")}</span>
              <SelectField
                label={t("连接计费口径")}
                width="full"
                className="border border-jn-line/80 bg-jn-surface"
                value={billingMode}
                onValueChange={(v) => onBillingModeChange(v as BillingMode)}
                options={BILLING_OPTIONS.map((o) => ({ value: o.value, label: t(o.label) }))}
              />
            </div>
            <div className="flex flex-col gap-1">
              <span className="text-note text-jn-text-3">{t("价格倍率")}</span>
              <Input
                size="md"
                value={multDraft}
                disabled={billingMode === "free"}
                onChange={(e) => onMultDraftChange(e.target.value)}
                placeholder="1"
                className="border border-jn-line/80 bg-jn-surface"
              />
            </div>
          </div>

          {!parsed.valid && billingMode !== "free" && (
            <p role="alert" className="text-note text-jn-danger">{t("价格倍率须为 0 到 1000 之间的数字，留空按 1 倍。")}</p>
          )}

          {billingMode !== "free" && (
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-note text-jn-text-3">{t("常用倍率：")}</span>
              {PRESET_MULTIPLIERS.map((preset) => (
                <button
                  key={preset}
                  type="button"
                  onClick={() => onMultDraftChange(String(preset))}
                  className={cn(
                    "jn-interactive rounded-full px-2 py-0.5 text-note",
                    parsed.valid && Math.abs(parsed.value - preset) < 1e-6
                      ? "bg-jn-primary-soft font-semibold text-jn-primary-ink"
                      : "bg-jn-surface text-jn-text-2 hover:bg-jn-primary-wash hover:text-jn-primary-ink",
                  )}
                >
                  {preset}×
                </button>
              ))}
              <span className="text-note text-jn-text-3">{t("官方原价留 1；中转站若按 2 折充值填 0.2")}</span>
            </div>
          )}

          <div className="flex flex-col gap-2 border-t border-jn-line pt-2.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-note text-jn-text-3">{t("连接专属到手价（可用 * 覆盖全模型）")}</span>
              <div className="flex items-center gap-2.5">
                {canSyncUpstream && (
                  <button
                    type="button"
                    disabled={syncing || !parsed.valid}
                    onClick={() => void syncUpstream()}
                    className="inline-flex items-center gap-1 text-note font-semibold text-jn-primary-ink hover:underline disabled:opacity-45"
                  >
                    <Icon name="refresh" size="xs" className={syncing ? "animate-spin" : undefined} />
                    {syncing ? t("探测中…") : t("从站点同步价目")}
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => setAdding((v) => !v)}
                  className="text-note font-medium text-jn-primary-ink hover:underline"
                >
                  {adding ? t("收起输入") : t("+ 添加专属价")}
                </button>
              </div>
            </div>

            {syncResult && (
              <div className="flex flex-col gap-1.5 rounded-[10px] border border-jn-primary-soft bg-jn-primary-wash px-2.5 py-2 text-note text-jn-primary-ink">
                <span>{syncResult.note}</span>
                {syncResult.available_groups.length > 1 && (
                  <div className="flex flex-wrap items-center gap-1">
                    <span className="text-jn-text-3">{t("切换站点分组：")}</span>
                    {syncResult.available_groups.slice(0, 8).map((g) => (
                      <button
                        key={g.name}
                        type="button"
                        disabled={syncing}
                        onClick={() => void syncUpstream(g.name)}
                        className={cn(
                          "rounded-full px-2 py-0.5 text-[10.5px] font-semibold transition-colors",
                          syncResult.group_used === g.name
                            ? "bg-jn-primary text-jn-on-primary"
                            : "bg-jn-surface text-jn-text-2 hover:text-jn-text",
                        )}
                      >
                        {g.name} ({g.ratio}×)
                      </button>
                    ))}
                  </div>
                )}
              </div>
            )}

            {syncError && (
              <p role="alert" className="rounded-[10px] bg-jn-danger-soft px-2.5 py-1.5 text-note text-jn-danger">
                {syncError}
              </p>
            )}

            {adding && (
              <div className="grid grid-cols-2 gap-1.5 sm:grid-cols-[1.4fr_1fr_1fr_1fr_auto]">
                <Input size="md" value={modelId} onChange={(e) => setModelId(e.target.value)} placeholder={t("模型 ID 或 *")} className="border border-jn-line/80 bg-jn-surface" />
                <Input size="md" value={inPrice} onChange={(e) => setInPrice(e.target.value)} placeholder={t("输入 $/M")} className="border border-jn-line/80 bg-jn-surface" />
                <Input size="md" value={outPrice} onChange={(e) => setOutPrice(e.target.value)} placeholder={t("输出 $/M")} className="border border-jn-line/80 bg-jn-surface" />
                <Input size="md" value={crPrice} onChange={(e) => setCrPrice(e.target.value)} placeholder={t("缓存读 $/M")} className="border border-jn-line/80 bg-jn-surface" />
                <Button kind="primary" size="sm" onClick={() => void saveOverride()}>{t("添加")}</Button>
              </div>
            )}

            {overrides.length > 0 && (
              <div className="flex max-h-[132px] flex-col gap-1 overflow-y-auto pr-0.5">
                {overrides.map((ov) => (
                  <div key={ov.model_id} className="tnum flex items-center justify-between gap-2 rounded-lg bg-jn-surface px-2.5 py-1 text-note">
                    <span className="truncate font-mono text-jn-text">{ov.model_id}</span>
                    <span className="shrink-0 text-jn-text-2">{t("入 ${input} · 出 ${output} · 读 ${cacheRead}", { input: ov.input, output: ov.output, cacheRead: ov.cache_read })}</span>
                    <button type="button" onClick={() => void deleteOverride(ov.model_id)} className="shrink-0 text-jn-danger hover:underline">{t("移除")}</button>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      </Collapse>
    </section>
  )
}
