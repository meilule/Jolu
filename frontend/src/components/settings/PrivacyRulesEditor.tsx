import { useState } from "react"
import { Pencil, Plus, Trash2 } from "lucide-react"
import { useI18n } from "@/i18n"
import { ActionButton } from "./settingsUi"
import { sanitizeRuleKind, validateCustomRule, type PrivacyCustomRule } from "./privacyMasking"

interface RuleDraft {
  index: number | null
  kind: string
  mode: "prefix" | "regex"
  value: string
}

const INPUT = "h-[34px] rounded-lg border border-jn-line bg-jn-surface px-2.5 font-mono text-xs text-jn-text outline-none placeholder:text-jn-text-3 focus-visible:border-jn-primary disabled:opacity-50"

/** 自定义脱敏规则列表（最多 32 条，支持前缀或 RE2 正则，新增 / 就地编辑 / 删除）。 */
export function PrivacyRulesEditor({
  rules,
  disabled,
  onSave,
}: {
  rules: readonly PrivacyCustomRule[]
  disabled: boolean
  onSave: (next: PrivacyCustomRule[]) => Promise<void>
}) {
  const { t } = useI18n()
  const [draft, setDraft] = useState<RuleDraft | null>(null)
  const [error, setError] = useState<string | null>(null)

  const beginAdd = () => {
    setError(null)
    setDraft({ index: null, kind: "", mode: "prefix", value: "" })
  }

  const beginEdit = (index: number, rule: PrivacyCustomRule) => {
    setError(null)
    const isRegex = Boolean(rule.regex && !rule.prefix)
    setDraft({
      index,
      kind: rule.kind,
      mode: isRegex ? "regex" : "prefix",
      value: isRegex ? rule.regex : rule.prefix,
    })
  }

  const commit = async () => {
    if (!draft) return
    const rule: PrivacyCustomRule = {
      kind: sanitizeRuleKind(draft.kind),
      prefix: draft.mode === "prefix" ? draft.value.trim() : "",
      regex: draft.mode === "regex" ? draft.value.trim() : "",
    }
    const err = validateCustomRule(rule)
    if (err) {
      setError(err)
      return
    }
    const next = draft.index === null
      ? [...rules, rule]
      : rules.map((item, idx) => (idx === draft.index ? rule : item))
    try {
      setError(null)
      await onSave(next)
      setDraft(null)
    } catch (reason) {
      setError(String(reason))
    }
  }

  const remove = async (index: number) => {
    const next = rules.filter((_, idx) => idx !== index)
    await onSave(next)
    if (draft?.index === index) setDraft(null)
  }

  return (
    <div className="flex flex-col gap-2.5 border-t border-jn-line py-3.5">
      <div className="flex items-center justify-between gap-2">
        <div className="flex flex-col gap-0.5">
          <span className="text-[13px] font-medium text-jn-text">{t("自定义脱敏规则")}</span>
          <span className="text-[11.5px] text-jn-text-3">
            {t("识别 Jolu 内置规则覆盖不到的私有密钥（如自建网关前缀或带捕获组的正则表达式），归属「脱敏密钥」开关，最多 32 条。")}
          </span>
        </div>
        <ActionButton disabled={disabled || rules.length >= 32 || draft !== null} onClick={beginAdd}>
          <Plus aria-hidden className="mr-1 inline size-3.5" />{t("添加规则")}
        </ActionButton>
      </div>

      {rules.length > 0 && (
        <ul className="flex flex-col gap-1.5">
          {rules.map((rule, index) => (
            <li
              key={`${rule.kind}-${index}`}
              className="flex items-center gap-2.5 rounded-xl border border-jn-line bg-jn-well px-3 py-2 text-xs"
            >
              <span className="rounded-md bg-jn-surface px-2 py-0.5 font-mono text-[11px] font-semibold text-jn-primary-ink">
                {rule.kind || "CUSTOM"}
              </span>
              <span className="rounded bg-jn-surface px-1.5 py-0.5 text-[10.5px] text-jn-text-3">
                {rule.prefix ? t("前缀") : t("正则")}
              </span>
              <code className="min-w-0 flex-1 truncate font-mono text-[11.5px] text-jn-text">
                {rule.prefix || rule.regex}
              </code>
              <button
                type="button"
                aria-label={t("编辑规则")}
                disabled={disabled}
                onClick={() => beginEdit(index, rule)}
                className="jn-interactive grid size-7 place-items-center rounded-lg text-jn-text-3 hover:bg-jn-surface hover:text-jn-text disabled:opacity-40"
              >
                <Pencil aria-hidden className="size-3.5" />
              </button>
              <button
                type="button"
                aria-label={t("删除规则")}
                disabled={disabled}
                onClick={() => void remove(index)}
                className="jn-interactive grid size-7 place-items-center rounded-lg text-jn-text-3 hover:bg-jn-danger-soft hover:text-jn-danger disabled:opacity-40"
              >
                <Trash2 aria-hidden className="size-3.5" />
              </button>
            </li>
          ))}
        </ul>
      )}

      {draft && (
        <div className="flex flex-col gap-2.5 rounded-xl border border-jn-primary-soft bg-jn-well p-3">
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-[150px_110px_1fr]">
            <input
              type="text"
              aria-label={t("规则种类名")}
              placeholder={t("类型名，如 CORP_KEY")}
              value={draft.kind}
              disabled={disabled}
              onChange={(event) => setDraft({ ...draft, kind: event.target.value })}
              className={INPUT}
            />
            <div className="flex rounded-lg border border-jn-line bg-jn-surface p-0.5 text-xs">
              {(["prefix", "regex"] as const).map((mode) => (
                <button
                  key={mode}
                  type="button"
                  onClick={() => setDraft({ ...draft, mode })}
                  className={`flex-1 rounded-md px-2 py-1 font-medium transition-colors ${
                    draft.mode === mode ? "bg-jn-primary-wash text-jn-primary-ink" : "text-jn-text-3 hover:text-jn-text"
                  }`}
                >
                  {mode === "prefix" ? t("前缀") : t("正则")}
                </button>
              ))}
            </div>
            <input
              type="text"
              aria-label={draft.mode === "prefix" ? t("密钥前缀") : t("正则表达式")}
              placeholder={draft.mode === "prefix" ? t("如 oc_sk_（3–64 字，后接 ≥8 位密钥字符）") : t("如 PROJ-(\\d{5})（支持捕获组 1）")}
              value={draft.value}
              disabled={disabled}
              onChange={(event) => setDraft({ ...draft, value: event.target.value })}
              className={INPUT}
            />
          </div>
          {error && <p className="text-[11.5px] text-jn-danger">{error}</p>}
          <div className="flex items-center justify-between gap-2">
            <span className="text-[11px] text-jn-text-3">
              {t("占位符示例：")}<code className="font-mono">{`{{${sanitizeRuleKind(draft.kind)}_k3v9x2mq}}`}</code>
            </span>
            <div className="flex gap-2">
              <ActionButton disabled={disabled} onClick={() => { setDraft(null); setError(null) }}>{t("取消")}</ActionButton>
              <ActionButton tone="accent" disabled={disabled} onClick={() => void commit()}>
                {draft.index === null ? t("添加") : t("更新")}
              </ActionButton>
            </div>
          </div>
        </div>
      )}
    </div>
  )
}
