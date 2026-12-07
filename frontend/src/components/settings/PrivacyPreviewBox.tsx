import { useEffect, useState, type ReactNode } from "react"
import { FlaskConical } from "lucide-react"
import { useI18n } from "@/i18n"
import { settingsApi } from "@/lib/settingsApi"
import { SettingsGroup } from "./settingsUi"
import {
  MASK_ACTIONS,
  byLabel,
  kindName,
  type PrivacyConfigInput,
  type PrivacyPreviewDto,
} from "./privacyMasking"

const SAMPLE_TEXT =
  "Deploy Nightjar with OPENAI_API_KEY=sk-proj-8fK2mQx7Lp4Rt9Vw3Yz6Ab1Cd, mail li.wei@acme-corp.cn or call 13800138000."

function renderHighlighted(text: string): ReactNode {
  const parts = text.split(/(\{\{[A-Z0-9_]+_[a-z2-7]{8}\}\})/g)
  return parts.map((part, i) =>
    /^\{\{[A-Z0-9_]+_[a-z2-7]{8}\}\}$/.test(part)
      ? <mark key={i} className="rounded bg-jn-primary-wash px-1 py-px font-semibold text-jn-primary-ink">{part}</mark>
      : <span key={i}>{part}</span>,
  )
}

/** 试一试（Try it）：实时预览发给上游的内容，纯内存无副作用，不保存、不写入脱敏记录。 */
export function PrivacyPreviewBox({ config }: { config: PrivacyConfigInput }) {
  const { t } = useI18n()
  const [input, setInput] = useState("")
  const [result, setResult] = useState<PrivacyPreviewDto | null>(null)
  const [error, setError] = useState<string | null>(null)

  const configSig = JSON.stringify(config)

  useEffect(() => {
    const trimmed = input.trim()
    if (!trimmed) {
      setResult(null)
      setError(null)
      return
    }
    let cancelled = false
    const timer = window.setTimeout(() => {
      settingsApi.privacyPreview(input, config)
        .then((next) => { if (!cancelled) { setResult(next); setError(null) } })
        .catch((reason) => { if (!cancelled) setError(String(reason)) })
    }, 220)
    return () => { cancelled = true; window.clearTimeout(timer) }
  }, [input, configSig])

  return (
    <SettingsGroup
      icon={FlaskConical}
      title={t("试一试")}
      desc={t("粘贴一段示例文本，立即查看厂商实际会收到的内容；不会保存，也不会写入脱敏记录。")}
    >
      <div className="flex flex-col gap-3 py-3.5">
        <div className="flex items-center justify-between gap-2">
          <span className="text-[12px] text-jn-text-3">{t("测试文本")}</span>
          <button
            type="button"
            onClick={() => setInput(SAMPLE_TEXT)}
            className="text-[11.5px] font-medium text-jn-primary-ink hover:underline"
          >
            {t("填入示例")}
          </button>
        </div>
        <textarea
          aria-label={t("脱敏试跑测试文本")}
          value={input}
          onChange={(event) => setInput(event.target.value)}
          rows={3}
          placeholder={t("粘贴包含 API Key、邮箱、手机号或自定义脱敏词的片段…")}
          className="w-full resize-y rounded-xl border border-jn-line bg-jn-well px-3 py-2 font-mono text-xs text-jn-text outline-none placeholder:text-jn-text-3 focus-visible:border-jn-primary focus-visible:bg-jn-surface"
        />

        {error && <p className="text-xs text-jn-danger">{t("预览失败：{error}", { error })}</p>}

        {result && (
          <div className="flex flex-col gap-2.5">
            {result.demo_mode && (
              <div className="rounded-xl bg-jn-well px-3 py-2 text-[11.5px] text-jn-text-2">
                {t("当前脱敏处于关闭状态，以下按「脱敏密钥 + 脱敏个人信息」演示预览效果。")}
              </div>
            )}
            {result.blocked.length > 0 && (
              <div className="rounded-xl bg-jn-danger-soft px-3 py-2 text-[12px] font-medium text-jn-danger">
                {t("此请求会被拦截（返回 400）：命中设为「拦下」的 {kinds}。", { kinds: result.blocked.map(kindName).join(t("、", undefined, "list")) })}
              </div>
            )}
            <div className="flex flex-col gap-1">
              <span className="text-[11.5px] font-medium text-jn-text-3">{t("厂商实际收到")}</span>
              <pre className="max-h-40 overflow-auto whitespace-pre-wrap break-all rounded-xl border border-jn-line bg-jn-well px-3 py-2.5 font-mono text-xs text-jn-text">
                {renderHighlighted(result.masked_text)}
              </pre>
            </div>
            {result.hits.length === 0 ? (
              <span className="text-[11.5px] text-jn-text-3">{t("当前规则下未命中任何敏感值。")}</span>
            ) : (
              <ul className="flex flex-wrap gap-1.5">
                {result.hits.map((hit, idx) => {
                  const actionLabel = MASK_ACTIONS.find((a) => a.value === hit.action)?.label
                  return (
                    <li
                      key={`${hit.kind}-${idx}`}
                      className="flex items-center gap-1.5 rounded-full border border-jn-line bg-jn-surface px-2.5 py-1 text-[11px]"
                    >
                      <span className="font-semibold text-jn-text">{kindName(hit.kind)}</span>
                      <span className="font-mono text-jn-text-3">{t("{preview}（{length} 字）", { preview: hit.preview, length: hit.length })}</span>
                      <span className="rounded-full bg-jn-well px-1.5 py-px text-[10.5px] text-jn-text-2">
                        {byLabel(hit.by)}
                      </span>
                      <span className={`rounded-full px-1.5 py-px text-[10.5px] font-medium ${
                        hit.action === "block"
                          ? "bg-jn-danger-soft text-jn-danger"
                          : hit.action === "warn"
                            ? "bg-jn-warning-soft text-jn-warning-ink"
                            : "bg-jn-primary-wash text-jn-primary-ink"
                      }`}>
                        {actionLabel ? t(actionLabel) : hit.action}
                      </span>
                    </li>
                  )
                })}
              </ul>
            )}
          </div>
        )}
      </div>
    </SettingsGroup>
  )
}
