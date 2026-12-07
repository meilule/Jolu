import { useEffect, useState } from "react"
import { BellRing, CircleDollarSign, Moon } from "lucide-react"
import { cn } from "@/lib/utils"
import { useI18n } from "@/i18n"
import { api } from "@/lib/api"
import { parseThreshold } from "@/lib/settingsPage"
import { useSettings } from "@/hooks/useSettings"
import { useToast } from "@/components/ui/Toast"
import { ActionButton, SettingsGroup, SettingsRow, Switch } from "./settingsUi"

type Cfg = ReturnType<typeof useSettings>
type SetDirty = (key: string, dirty: boolean) => void

/** 通知（画板 94）：免打扰、余额提醒与自动化任务提醒；前台显示卡片，后台系统通知支持定位账号或任务。 */
export function NotificationSection({ cfg, setDirty }: { cfg: Cfg; setDirty: SetDirty }) {
  const { t } = useI18n()
  const toast = useToast()
  const s = cfg.settings
  const disabled = !cfg.ready
  const saved = s.balance_alert_threshold
  const [amount, setAmount] = useState(String(saved ?? 5))
  const currency = s.balance_alert_currency
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState<string | null>(null)

  useEffect(() => {
    if (saved != null) setAmount(String(saved))
  }, [saved])

  const value = parseThreshold(amount)
  const dirty = saved != null && value !== saved
  useEffect(() => { setDirty("balance-alert", dirty) }, [dirty, setDirty])
  useEffect(() => () => setDirty("balance-alert", false), [setDirty])

  const save = (threshold: number | null) => {
    if (threshold !== null && !/^[A-Z]{3}$/.test(currency)) {
      setMessage(t("币种须为三位大写字母，例如 USD、CNY"))
      return
    }
    setBusy(true)
    setMessage(null)
    // 余额提醒保存会推送 settings-changed，共享设置随之更新
    api.setBalanceAlert(threshold, currency)
      .then(() => toast.success(threshold === null ? t("已关闭低余额提醒") : t("余额低于 {threshold} {currency} 时提醒", { threshold, currency })))
      .catch((reason) => toast.danger(t("余额提醒保存失败"), String(reason)))
      .finally(() => setBusy(false))
  }

  const toggle = (on: boolean) => {
    if (!on) return save(null)
    if (value === null) {
      setMessage(t("请输入大于 0、不超过 10 亿的阈值"))
      return
    }
    save(value)
  }

  return (
    <>
      <SettingsGroup icon={BellRing} title={t("任务提醒")}>
        <SettingsRow
          className="min-h-[72px]"
          title={t("额度恢复与任务继续")}
          control={<Switch liquid label={t("额度恢复与任务继续")} on={s.notify_task_resumed} disabled={disabled || cfg.isSaving("notify_task_resumed")} onChange={(on) => void cfg.setTaskNotify({ resumed: on })} />}
        />
        <SettingsRow
          className="min-h-[72px]"
          title={t("任务完成与失败")}
          control={<Switch liquid label={t("任务完成与失败")} on={s.notify_task_finished} disabled={disabled || cfg.isSaving("notify_task_finished")} onChange={(on) => void cfg.setTaskNotify({ finished: on })} />}
        />
        {/* 待确认：Jolu.pen 画板 94 没有这一行（P2-2 管家主动提醒） */}
        <SettingsRow
          className="min-h-[72px]"
          title={t("额度将尽与失效（待确认）")}
          desc={t("用到 80%、登录失效或连续两次查询失败；同账号 24 小时不重复")}
          control={<Switch liquid label={t("额度将尽与失效")} on={s.notify_quota_alerts !== false} disabled={disabled || cfg.isSaving("notify_quota_alerts")} onChange={(on) => void cfg.setTaskNotify({ quota: on })} />}
        />
      </SettingsGroup>

      <SettingsGroup icon={CircleDollarSign} title={t("额度与余额提醒")}>
        <SettingsRow
          className="min-h-[72px]"
          title={t("低余额提醒")}
          desc={t("仅限能取到余额的 API 连接")}
          control={<Switch liquid label={t("低余额提醒")} on={saved != null} disabled={disabled || busy} onChange={toggle} />}
        />
        <div className="flex min-h-[72px] flex-col justify-center gap-1.5 border-t border-jn-line py-3">
          <div className="flex items-center gap-5">
            <div className="flex min-w-0 flex-1 flex-col gap-1.5">
              <span className="text-[13px] font-medium text-jn-text">{t("提醒阈值")}</span>
              <span className="text-[12px] text-jn-text-3">{t("按原币种比较")}</span>
            </div>
            <span className={cn("inline-flex h-[34px] shrink-0 items-center gap-1.5 rounded-lg border bg-jn-surface px-3 focus-within:border-jn-primary", message ? "border-jn-danger" : "border-jn-line")}>
              <input aria-label={t("提醒阈值")} inputMode="decimal" value={amount} disabled={disabled || busy}
                onChange={(e) => { setAmount(e.target.value); setMessage(null) }}
                style={{ width: `calc(${Math.max(1, amount.length)}ch + 2px)`, maxWidth: "28ch" }}
                className="tnum min-w-0 shrink-0 bg-transparent p-0 text-right text-xs text-jn-text outline-none" />
              <span aria-label={t("币种")} className="select-none text-xs text-jn-text-3">{currency}</span>
            </span>
            <ActionButton tone="soft" busy={busy} disabled={disabled || value === null || (saved != null && !dirty)} onClick={() => value !== null && save(value)}>{t("保存阈值")}</ActionButton>
          </div>
          {message && <span role="alert" className="text-right text-[12px] text-jn-danger">{message}</span>}
          {saved == null && !message && <span className="text-right text-[12px] text-jn-text-3">{t("当前未开启；保存阈值即开启提醒")}</span>}
        </div>
      </SettingsGroup>

      <SettingsGroup icon={Moon} title={t("免打扰")}>
        <SettingsRow
          className="min-h-[72px]"
          title={t("启用免打扰")}
          control={<Switch liquid label={t("启用免打扰")} on={s.dnd} disabled={disabled || cfg.isSaving("dnd")} onChange={(on) => void cfg.setDnd(on)} />}
        />
      </SettingsGroup>

    </>
  )
}
