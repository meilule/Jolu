import { useToast } from "@/components/ui/Toast"
import { useI18n } from "@/i18n"
import { Icon } from "@/icons"
import { api,isTauri,type QuotaExtrasInput } from "@/lib/api"
import { quotaExtrasKindForUrl,type QuotaExtrasKind } from "@/lib/providerCatalog"
import { providersApi } from "@/lib/providersApi"
import { cn } from "@/lib/utils"
import { Collapse } from "@/motion"
import type { Connection } from "@/types"
import { Button,Input } from "@/ui"
import { useState } from "react"

export interface QuotaExtrasDraft {
  idField: string
  secretField: string
  stepPaste: string
}

export function emptyQuotaExtrasDraft(): QuotaExtrasDraft {
  return { idField: "", secretField: "", stepPaste: "" }
}

export function toQuotaExtrasPayload(
  kind: QuotaExtrasKind | null,
  draft: QuotaExtrasDraft,
): QuotaExtrasInput | null {
  if (!kind) return null
  if (kind === "volcengine") {
    const access_key_id = draft.idField.trim()
    const secret_access_key = draft.secretField.trim()
    return access_key_id && secret_access_key ? { kind: "volcengine", access_key_id, secret_access_key } : null
  }
  if (kind === "tencent") {
    const secret_id = draft.idField.trim()
    const secret_key = draft.secretField.trim()
    return secret_id && secret_key ? { kind: "tencent", secret_id, secret_key } : null
  }
  const paste = draft.stepPaste.trim()
  return paste ? { kind: "stepfun", paste } : null
}

/**
 * 新建连接弹窗内嵌的「选填：套餐额度凭据」折叠区（待确认，暂无 .pen 画板）。
 * 让用户在创建豆包 Coding/Agent Plan、腾讯云企业套餐、StepFun Step Plan 连接时一步绑定额度查询凭据。
 */
export function QuotaExtrasDraftSection({
  baseUrl,
  draft,
  onChange,
}: {
  baseUrl: string
  draft: QuotaExtrasDraft
  onChange: (next: QuotaExtrasDraft) => void
}) {
  const { t } = useI18n()
  const toast = useToast()
  const kind = quotaExtrasKindForUrl(baseUrl)
  const [expanded, setExpanded] = useState(false)
  if (!kind) return null

  const filled = toQuotaExtrasPayload(kind, draft) !== null
  const stepSiteUrl = baseUrl.toLowerCase().includes("api.stepfun.ai")
    ? "https://platform.stepfun.ai/step-plan"
    : "https://platform.stepfun.com/step-plan"

  const copyBookmarklet = async () => {
    try {
      const code = await api.stepfunPlanBookmarklet()
      await navigator.clipboard.writeText(code)
      toast.success(t("已复制书签脚本"), t("在浏览器书签栏新建书签粘贴为网址，打开 StepFun 登录后点击即可复制会话"))
    } catch (reason) {
      toast.danger(t("复制失败"), String(reason))
    }
  }

  return (
    <div className="rounded-[12px] border border-jn-line bg-jn-well/60">
      <button
        type="button"
        onClick={() => setExpanded((v) => !v)}
        className="jn-interactive flex w-full items-center justify-between gap-2 px-3 py-2.5 text-left"
      >
        <div className="flex min-w-0 items-center gap-2">
          <Icon name="shield" size="sm" className="shrink-0 text-jn-primary" />
          <span className="text-xs font-semibold text-jn-text">{t("套餐额度凭据（选填）")}</span>
          <span
            className={cn(
              "truncate rounded-full px-2 py-0.5 text-[11px] font-medium",
              filled ? "bg-jn-primary-wash text-jn-primary-ink" : "bg-jn-surface text-jn-text-3",
            )}
          >
            {filled ? t("已填写，保存时一并加密绑定") : kind === "stepfun" ? t("绑定官网会话查额度") : t("填只读密钥查套餐额度")}
          </span>
        </div>
        <Icon
          name="expand"
          size="xs"
          className={cn("shrink-0 text-jn-text-3 transition-transform", expanded && "rotate-180")}
        />
      </button>

      <Collapse open={expanded}>
        <div className="flex flex-col gap-2.5 border-t border-jn-line px-3 py-3 text-xs">
          <p className="leading-relaxed text-jn-text-3">
            {kind === "volcengine" &&
              t("推理仅需上方 API Key；填写火山 IAM 只读 AccessKey ID 与 Secret 后，可在账号管理与灵动岛实时展示 5h / 周 / 月套餐额度。")}
            {kind === "tencent" &&
              t("推理仅需上方 API Key；填写腾讯云 CAM 只读 SecretId 与 SecretKey 后，可实时展示企业 Token Plan 额度窗口。")}
            {kind === "stepfun" &&
              t("推理仅需上方 API Key；复制书签脚本并在已登录的 StepFun 官网运行后粘贴会话，可实时展示 5h / 周 / 积分额度并自动续期。")}
          </p>
          {kind === "stepfun" ? (
            <>
              <div className="flex flex-wrap items-center gap-2">
                <a
                  href={stepSiteUrl}
                  target="_blank"
                  rel="noreferrer"
                  className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-jn-line bg-jn-surface px-2.5 text-xs font-medium text-jn-text hover:border-jn-primary"
                >
                  <Icon name="external" size="xs" />
                  {t("打开 StepFun 套餐页")}
                </a>
                <Button kind="soft" size="sm" icon="copy" disabled={!isTauri} onClick={() => void copyBookmarklet()}>
                  {t("复制书签脚本")}
                </Button>
              </div>
              <Input
                size="md"
                type="password"
                value={draft.stepPaste}
                onChange={(e) => onChange({ ...draft, stepPaste: e.target.value })}
                placeholder={t("粘贴 jolu-stepfun:{...} 或 Oasis-Token 值")}
              />
            </>
          ) : (
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <Input
                size="md"
                value={draft.idField}
                onChange={(e) => onChange({ ...draft, idField: e.target.value })}
                placeholder={kind === "volcengine" ? t("AccessKey ID（AKLT...）") : t("SecretId（AKID...）")}
              />
              <Input
                size="md"
                type="password"
                value={draft.secretField}
                onChange={(e) => onChange({ ...draft, secretField: e.target.value })}
                placeholder={kind === "volcengine" ? t("SecretAccessKey（保存后不回显）") : t("SecretKey（保存后不回显）")}
              />
            </div>
          )}
        </div>
      </Collapse>
    </div>
  )
}

/**
 * 连接编辑弹窗内的「套餐额度凭据」可折叠分区（待确认，暂无 .pen 画板）。
 *
 * 仅对需要额外控制面密钥或官网会话才能查套餐额度的 3 类连接展示：
 * - 豆包（火山方舟 Coding / Agent Plan）：选填只读 IAM 子账号 AccessKey ID + Secret；
 * - 腾讯云 Token Plan 企业版：选填只读 CAM 子账号 SecretId + SecretKey；
 * - StepFun Step Plan：打开官网登录页并运行书签脚本，粘贴会话字符串绑定（后端自动续期）。
 *
 * 安全纪律：原始密钥与会话仅经 Tauri 命令传给 Rust 后端 DPAPI 加密落库，前端不缓存、不回显原文。
 */
export function QuotaExtrasSection({
  account,
  onChanged,
  defaultExpanded = false,
}: {
  account: Connection
  onChanged: () => void
  defaultExpanded?: boolean
}) {
  const { t } = useI18n()
  const toast = useToast()
  const kind = account.kind === "api" ? quotaExtrasKindForUrl(account.baseUrl) : null
  const [expanded, setExpanded] = useState(defaultExpanded)
  const [saving, setSaving] = useState(false)
  const [clearing, setClearing] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const [idField, setIdField] = useState("")
  const [secretField, setSecretField] = useState("")
  const [stepPaste, setStepPaste] = useState("")

  if (!kind) return null

  const configured = Boolean(account.hasQuotaExtras)
  const stepSiteUrl = account.baseUrl?.toLowerCase().includes("api.stepfun.ai")
    ? "https://platform.stepfun.ai/step-plan"
    : "https://platform.stepfun.com/step-plan"

  const copyBookmarklet = async () => {
    try {
      const code = await api.stepfunPlanBookmarklet()
      await navigator.clipboard.writeText(code)
      toast.success(t("已复制书签脚本"), t("在浏览器书签栏新建书签粘贴为网址，打开 StepFun 登录后点击即可复制会话"))
    } catch (reason) {
      toast.danger(t("复制失败"), String(reason))
    }
  }

  const handleSave = async () => {
    if (!isTauri || saving) return
    setSaving(true)
    setError(null)
    try {
      if (kind === "volcengine") {
        await providersApi.setConnectionQuotaExtras(account.id, {
          kind: "volcengine",
          access_key_id: idField.trim(),
          secret_access_key: secretField.trim(),
        })
        setIdField("")
        setSecretField("")
      } else if (kind === "tencent") {
        await providersApi.setConnectionQuotaExtras(account.id, {
          kind: "tencent",
          secret_id: idField.trim(),
          secret_key: secretField.trim(),
        })
        setIdField("")
        setSecretField("")
      } else {
        await providersApi.setConnectionQuotaExtras(account.id, {
          kind: "stepfun",
          paste: stepPaste.trim(),
        })
        setStepPaste("")
      }
      toast.success(t("已保存套餐额度凭据"), t("下次刷新额度时将自动查询实时窗口"))
      onChanged()
    } catch (reason) {
      setError(String(reason))
    } finally {
      setSaving(false)
    }
  }

  const handleClear = async () => {
    if (!isTauri || clearing) return
    setClearing(true)
    setError(null)
    try {
      await providersApi.setConnectionQuotaExtras(account.id, { kind: "clear" })
      toast.success(t("已清除套餐额度凭据"))
      onChanged()
    } catch (reason) {
      setError(String(reason))
    } finally {
      setClearing(false)
    }
  }

  const title =
    kind === "volcengine"
      ? t("火山方舟控制面 AK / SK")
      : kind === "tencent"
        ? t("腾讯云控制面 SecretId / SecretKey")
        : t("StepFun 官网登录会话")

  const canSave =
    kind === "stepfun"
      ? stepPaste.trim().length > 0
      : idField.trim().length > 0 && secretField.trim().length > 0

  return (
    <div className="rounded-[12px] border border-jn-line bg-jn-well/60">
      <button
        type="button"
        onClick={() => setExpanded((v) => !v)}
        className="jn-interactive flex w-full items-center justify-between gap-2 px-3 py-2.5 text-left"
      >
        <div className="flex min-w-0 items-center gap-2">
          <Icon name="shield" size="sm" className="shrink-0 text-jn-primary" />
          <span className="text-xs font-semibold text-jn-text">{t("套餐额度凭据")}</span>
          <span
            className={cn(
              "truncate rounded-full px-2 py-0.5 text-[11px] font-medium",
              configured
                ? "bg-jn-primary-wash text-jn-primary-ink"
                : "bg-jn-surface text-jn-text-3",
            )}
          >
            {configured ? account.quotaExtrasHint || t("已配置") : t("未配置（可选）")}
          </span>
        </div>
        <Icon
          name="expand"
          size="xs"
          className={cn("shrink-0 text-jn-text-3 transition-transform", expanded && "rotate-180")}
        />
      </button>

      <Collapse open={expanded}>
        <div className="flex flex-col gap-3 border-t border-jn-line px-3 py-3 text-xs">
          <p className="leading-relaxed text-jn-text-3">
            {kind === "volcengine" &&
              t("火山方舟 Coding / Agent Plan 的 5h、周、月额度需控制面 OpenAPI 查询。建议在火山 IAM 创建仅含 Ark 只读权限的子账号 AccessKey；凭据仅用 DPAPI 加密存本机后端。")}
            {kind === "tencent" &&
              t("腾讯云 Token Plan 企业版的月周期额度需 TokenHub 云 API 查询。建议在腾讯云 CAM 创建仅含 TokenHub 只读权限的子账号密钥；凭据仅加密存本机后端。")}
            {kind === "stepfun" &&
              t("StepFun Step Plan 的 5h / 7 天 / 积分窗口仅对官网登录会话开放。复制下方书签脚本，在已登录的 StepFun 页面点击运行后粘贴回此处，Jolu 将自动续期查询。")}
          </p>

          {kind === "stepfun" ? (
            <>
              <div className="flex flex-wrap items-center gap-2">
                <a
                  href={stepSiteUrl}
                  target="_blank"
                  rel="noreferrer"
                  className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-jn-line bg-jn-surface px-2.5 text-xs font-medium text-jn-text hover:border-jn-primary"
                >
                  <Icon name="external" size="xs" />
                  {t("打开 StepFun 套餐页")}
                </a>
                <Button kind="soft" size="sm" icon="copy" disabled={!isTauri} onClick={() => void copyBookmarklet()}>
                  {t("复制书签脚本")}
                </Button>
              </div>
              <label className="flex flex-col gap-1.5">
                <span className="font-medium text-jn-text">{title}</span>
                <Input
                  size="md"
                  type="password"
                  value={stepPaste}
                  onChange={(e) => setStepPaste(e.target.value)}
                  placeholder={t("粘贴 jolu-stepfun:{...} 或 Oasis-Token 值")}
                />
              </label>
            </>
          ) : (
            <div className="flex flex-col gap-2.5">
              <label className="flex flex-col gap-1">
                <span className="font-medium text-jn-text">
                  {kind === "volcengine" ? "AccessKey ID" : "SecretId"}
                </span>
                <Input
                  size="md"
                  value={idField}
                  onChange={(e) => setIdField(e.target.value)}
                  placeholder={kind === "volcengine" ? "AKLT..." : "AKID..."}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="font-medium text-jn-text">
                  {kind === "volcengine" ? "SecretAccessKey" : "SecretKey"}
                </span>
                <Input
                  size="md"
                  type="password"
                  value={secretField}
                  onChange={(e) => setSecretField(e.target.value)}
                  placeholder={t("粘贴只读密钥 Secret（保存后不回显）")}
                />
              </label>
            </div>
          )}

          {error && (
            <p role="alert" className="text-[11.5px] text-jn-danger">
              {error}
            </p>
          )}

          <div className="flex items-center justify-end gap-2">
            {configured && (
              <Button kind="ghost" size="sm" loading={clearing} disabled={saving || !isTauri} onClick={() => void handleClear()}>
                {t("清除已存凭据")}
              </Button>
            )}
            <Button kind="primary" size="sm" loading={saving} disabled={!canSave || clearing || !isTauri} onClick={() => void handleSave()}>
              {kind === "stepfun" ? t("验证并绑定会话") : t("保存额度凭据")}
            </Button>
          </div>
        </div>
      </Collapse>
    </div>
  )
}
