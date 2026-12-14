import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { useToast } from "@/components/ui/Toast"
import { useI18n } from "@/i18n"
import { Icon } from "@/icons"
import { isTauri, type LoginDetectionDto } from "@/lib/api"
import {
  API_PROTOCOLS,
  PROVIDERS,
  filterModels,
  protocolBaseUrlHint,
  protocolLabel,
  type ApiProtocol,
  type ProviderId
} from "@/lib/providerCatalog"
import { cn } from "@/lib/utils"
import { Collapse, useGlidePill } from "@/motion"
import type { PlatformId } from "@/types"
import { Button, Tag } from "@/ui"
import * as Menu from "@radix-ui/react-dropdown-menu"
import {
  useEffect,
  useId,
  useRef,
  useState,
  type ReactNode
} from "react"

export function SubscriptionSection({ providerName, detecting, detection, onDetect, tabs, browserPending, browserMessage, browserLoginUrl, browserSupported, browserReady, onBrowser }: {
  platform: PlatformId
  providerName: string
  detecting: boolean
  detection: LoginDetectionDto | null
  onDetect: () => void
  tabs: boolean
  browserPending: boolean
  browserMessage: string | null
  browserLoginUrl: string | null
  browserSupported: boolean
  browserReady: boolean
  onBrowser: () => void
}) {
  const { t } = useI18n()
  const detectButton = (
    <Button kind="primary" size="md" icon="refresh" loading={detecting} disabled={detecting || !isTauri} onClick={onDetect}>
      {t("读取本地登录信息")}
    </Button>
  )
  const browserButton = (
    <Button aria-label={t("浏览器授权")} kind="soft" size="md" icon="external" loading={browserPending} disabled={detecting || browserPending || !browserSupported || !isTauri} onClick={onBrowser}>
      {t("浏览器授权")}
    </Button>
  )

  if (detection?.found) {
    const account = detection.account ?? (detection.sources.length ? detection.sources.join(t("、")) : t("未获取账号"))
    return (
      <>
        <div className="flex flex-col gap-3 rounded-[16px] bg-jn-primary-wash p-5">
          <span className="flex items-center gap-2 text-[13px] font-semibold text-jn-primary-ink">
            <Icon name="success" size="md" />
            {browserReady ? t("浏览器账号已验证") : detection.sources.length && !detection.account ? t("已检测到本机来源") : t("已检测到账号")}
          </span>
          <div className="flex flex-wrap items-center gap-3">
            <span className="break-all text-base font-bold text-jn-text">{account}</span>
            {detection.plan && <Tag>{detection.plan}</Tag>}
          </div>
          <div className="flex gap-6 text-xs">
            <Info label={t("凭证标识")} value={detection.masked ?? t("未获取")} />
            <Info label={t("套餐")} value={detection.plan ?? t("未获取")} />
          </div>
          <span className="text-xs text-jn-text-3">{browserReady ? t("账号已通过官方身份验证；套餐与额度按平台实际能力显示。") : t("账号与套餐以本机客户端记录为准，未记录时显示「未获取」。")}</span>
          {browserReady && detection.message && <span className="text-xs leading-relaxed text-jn-text-3">{detection.message}</span>}
        </div>
        <div className="flex flex-wrap gap-2.5">
          {detectButton}
          {browserButton}
        </div>
        {!tabs && <p className="text-xs text-jn-text-3">{t("只提供订阅连接")}</p>}
      </>
    )
  }

  return (
    <>
      <div className="flex flex-col gap-3.5 rounded-[16px] bg-jn-well p-5">
        <Icon name="connect" size="lg" className="text-jn-primary-ink" />
        <span className="text-base font-bold text-jn-text">{t("使用 {providerName} 账号连接", { providerName })}</span>
        <span className="text-xs leading-relaxed text-jn-text-3">{browserSupported ? t("读取官方客户端的当前登录，或在浏览器授权页切换账号，分别保存多个账号。") : t("读取官方客户端的本地登录；此供应商的浏览器授权待接入。")}</span>
        <div className="flex flex-wrap gap-2.5">
          {detectButton}
          {browserButton}
        </div>
      </div>
      <div className="flex items-center gap-3 rounded-[16px] border border-jn-line p-4">
        <Icon name="loading" size="md" className={cn("shrink-0 text-jn-text-3", detecting && "animate-spin text-jn-primary")} />
        <div className="flex min-w-0 flex-col gap-1">
          <span className="text-[13px] font-medium text-jn-text">{browserPending ? t("等待浏览器授权与额度验证") : detecting ? t("正在读取本地登录") : t("尚未获取有效登录")}</span>
          <span role="status" className="text-xs text-jn-text-3">{browserPending ? browserMessage ?? t("请在系统默认浏览器完成官方登录，验证成功后会自动返回。") : detection?.message ?? t("读取或授权成功后才能保存连接。")}</span>
          {browserPending && browserLoginUrl && <CopyLoginUrl url={browserLoginUrl} />}
        </div>
      </div>
    </>
  )
}

export function CopyLoginUrl({ url }: { url: string }) {
  const { t } = useI18n()
  const toast = useToast()
  const [copied, setCopied] = useState(false)
  useEffect(() => {
    if (!copied) return
    const timer = window.setTimeout(() => setCopied(false), 2_000)
    return () => window.clearTimeout(timer)
  }, [copied])
  const copy = () => {
    void navigator.clipboard.writeText(url).then(() => {
      setCopied(true)
      toast.success(t("已复制"), t("粘贴到浏览器地址栏打开；完成后这里会自动继续"))
    }, () => toast.danger(t("复制失败"), t("请重试")))
  }
  return (
    <div className="mt-1 flex flex-wrap items-center gap-2">
      <span className="text-xs text-jn-text-3">{t("浏览器没有弹出？")}</span>
      <Button kind="ghost" size="sm" icon={copied ? "check" : "copy"} onClick={copy}>
        {copied ? t("已复制") : t("复制授权链接")}
      </Button>
    </div>
  )
}

export function SupportedProtocolsField({
  primary,
  selected,
  protocols = API_PROTOCOLS,
  onChange,
  showAllPreset = true,
}: {
  primary: ApiProtocol
  selected: readonly ApiProtocol[]
  protocols?: readonly ApiProtocol[]
  onChange: (nextSelected: ApiProtocol[], nextPrimary: ApiProtocol) => void
  showAllPreset?: boolean
}) {
  const { t } = useI18n()
  const labelId = useId()
  const allSelected = protocols.every((p) => selected.includes(p))

  const toggle = (item: ApiProtocol) => {
    if (selected.includes(item)) {
      if (selected.length <= 1) return
      const next = selected.filter((p) => p !== item)
      const nextPrimary = item === primary ? next[0] : primary
      onChange(next, nextPrimary)
    } else {
      const set = new Set([...selected, item])
      const next = protocols.filter((p) => set.has(p))
      onChange(next, primary)
    }
  }

  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center justify-between gap-2">
        <span id={labelId} className="text-xs font-medium text-jn-text">{t("支持协议 *")}</span>
        {showAllPreset && (
          <Button
            type="button"
            size="sm"
            kind={allSelected ? "soft" : "ghost"}
            disabled={allSelected}
            onClick={() => onChange([...protocols], selected.includes(primary) ? primary : protocols[0])}
          >
            {t("中转站全协议")}
          </Button>
        )}
      </div>
      <div role="group" aria-labelledby={labelId} className="grid grid-cols-2 gap-2">
        {protocols.map((item) => {
          const checked = selected.includes(item)
          const isPrimary = checked && item === primary
          return (
            <button
              key={item}
              type="button"
              role="checkbox"
              aria-checked={checked}
              onClick={() => toggle(item)}
              className={cn(
                "jn-interactive flex h-9 items-center gap-2 rounded-lg border px-2.5 text-left text-xs font-medium",
                checked
                  ? "border-jn-primary bg-jn-primary-wash text-jn-primary-ink"
                  : "border-jn-line bg-jn-stage text-jn-text-2 hover:text-jn-text",
              )}
            >
              <span
                className={cn(
                  "grid size-4 shrink-0 place-items-center rounded border",
                  checked ? "border-jn-primary bg-jn-primary text-jn-on-primary" : "border-jn-line bg-jn-surface",
                )}
              >
                {checked && <Icon name="check" size="xs" />}
              </span>
              <span className="min-w-0 flex-1 truncate">{protocolLabel(item)}</span>
              {isPrimary && selected.length > 1 && (
                <span className="shrink-0 rounded bg-jn-primary-soft px-1.5 py-0.5 text-[10px] font-semibold text-jn-primary-ink">
                  {t("主")}
                </span>
              )}
            </button>
          )
        })}
      </div>
      {selected.length > 1 && (
        <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-jn-text-3">
          <span>{t("默认主协议：")}</span>
          {selected.map((item) => (
            <button
              key={item}
              type="button"
              onClick={() => onChange([...selected], item)}
              className={cn(
                "jn-interactive rounded-full px-2 py-0.5 text-[11px] font-medium",
                item === primary ? "bg-jn-primary-soft text-jn-primary-ink" : "bg-jn-well text-jn-text-2 hover:text-jn-text",
              )}
            >
              {protocolLabel(item)}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

export function ProtocolUrlsField({
  protocols,
  urls,
  onChange,
  defaultOpen = false,
}: {
  protocols: readonly ApiProtocol[]
  urls: Partial<Record<ApiProtocol, string>>
  onChange: (next: Partial<Record<ApiProtocol, string>>) => void
  defaultOpen?: boolean
}) {
  const { t } = useI18n()
  const [open, setOpen] = useState(defaultOpen)
  const filledCount = protocols.filter((p) => Boolean(urls[p]?.trim())).length

  return (
    <div className="rounded-[12px] border border-jn-line bg-jn-well/50">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="flex w-full items-center justify-between gap-2 px-3 py-2.5 text-left text-xs font-medium text-jn-text"
      >
        <span className="flex items-center gap-1.5">
          <Icon name="expand" size="xs" className={cn("text-jn-text-3 transition-transform", open && "rotate-180")} />
          {t("分协议地址覆盖（可选）")}
        </span>
        {filledCount > 0 && (
          <span className="rounded-full bg-jn-primary-wash px-2 py-0.5 text-[10.5px] font-semibold text-jn-primary-ink">
            {t("已覆盖 {count} 项", { count: filledCount })}
          </span>
        )}
      </button>
      <Collapse open={open}>
        <div className="flex flex-col gap-2.5 border-t border-jn-line px-3 pt-2.5 pb-3">
          <span className="text-[11px] text-jn-text-3">{t("针对不同协议填写独立端点；留空则自动继承上方主 Base URL。")}</span>
          {protocols.map((proto) => {
            const val = urls[proto] ?? ""
            const invalid = Boolean(val.trim()) && !/^https?:\/\/[^\s/]+/i.test(val.trim())
            return (
              <Field
                key={proto}
                label={protocolLabel(proto)}
                error={invalid ? t("请输入完整地址，例如 https://api.example.com/v1") : null}
              >
                {(id) => (
                  <TextInput
                    id={id}
                    value={val}
                    onChange={(next) => onChange({ ...urls, [proto]: next })}
                    placeholder={t("留空继承主地址，例如 {hint}", { hint: protocolBaseUrlHint(proto) })}
                    mono
                  />
                )}
              </Field>
            )
          })}
        </div>
      </Collapse>
    </div>
  )
}

export function ProtocolPicker({ value, onChange, protocols = ["openai", "anthropic"] }: { value: ApiProtocol; onChange: (protocol: ApiProtocol) => void; protocols?: readonly ApiProtocol[] }) {
  const { t } = useI18n()
  const labelId = useId()
  return (
    <div className="flex flex-col gap-[7px]">
      <span id={labelId} className="text-xs font-medium text-jn-text">{t("协议 *")}</span>
      <div role="radiogroup" aria-labelledby={labelId} className="inline-flex items-center gap-0.5 rounded-full bg-jn-well p-[3px] h-[38px] w-full">
        {protocols.map((item) => (
          <button
            key={item}
            type="button"
            role="radio"
            aria-checked={value === item}
            onClick={() => onChange(item)}
            className={cn(
              "jn-interactive inline-flex h-[30px] flex-1 items-center justify-center gap-1.5 rounded-full text-[13px] font-semibold",
              value === item ? "bg-jn-surface text-jn-text" : "text-jn-text-2 hover:text-jn-text",
            )}
          >
            {protocolLabel(item)}
          </button>
        ))}
      </div>
    </div>
  )
}

export function Info({ label, value }: { label: string; value: string }) {
  return (
    <span className="flex min-w-0 flex-1 gap-2">
      <span className="shrink-0 text-jn-text-3">{label}</span>
      <span className="truncate font-medium text-jn-text">{value}</span>
    </span>
  )
}

export function PlatformSwitcher({ current, onPick }: { current: ProviderId; onPick: (platform: ProviderId) => void }) {
  const { t } = useI18n()
  const glide = useGlidePill()
  // 必须是模态菜单：菜单挂在 body 上、在弹窗外，弹窗的滚动锁会吞掉弹窗外的滚轮事件；
  // 模态菜单自带一层滚动锁，并放行菜单自身的滚动（与 SelectField 相同）。
  return (
    <Menu.Root>
      <Menu.Trigger asChild>
        <Button kind="ghost" size="sm">{t("更换平台")}</Button>
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content ref={glide} align="end" sideOffset={6} collisionPadding={12} style={{ maxHeight: "var(--radix-dropdown-menu-content-available-height)" }} className="jn-popover jn-scroll z-[160] w-[220px] overflow-y-auto overscroll-contain rounded-[16px] border border-jn-line bg-jn-surface p-1.5 shadow-jn-surface">
          {PROVIDERS.map((item) => {
            const pending = item.subscription !== "ready" && item.apiKey !== "ready"
            return (
              <Menu.Item
                key={item.id}
                disabled={pending}
                onSelect={() => onPick(item.id)}
                className="flex h-8 cursor-pointer select-none items-center gap-2 rounded-[10px] px-2.5 text-xs text-jn-text outline-none data-[highlighted]:bg-jn-well data-[disabled]:opacity-45"
              >
                <PlatformLogo platform={item.id} />
                <span className="min-w-0 flex-1">{t(item.name)}</span>
                {pending ? <span className="text-[11px] text-jn-text-3">{t("待接入")}</span> : item.id === current && <Icon name="check" size="xs" className="text-jn-primary-ink" />}
              </Menu.Item>
            )
          })}
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  )
}

export function ModelPicker({ models, value, onChange }: { models: string[]; value: string; onChange: (model: string) => void }) {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState("")
  const [active, setActive] = useState(0)
  const rootRef = useRef<HTMLDivElement>(null)
  const listId = useId()
  const visible = filterModels(models, query)

  useEffect(() => {
    if (!open) return
    const onPointerDown = (event: PointerEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false)
    }
    document.addEventListener("pointerdown", onPointerDown)
    return () => document.removeEventListener("pointerdown", onPointerDown)
  }, [open])

  useEffect(() => { setActive(Math.max(0, visible.indexOf(value))) }, [query, open]) // eslint-disable-line react-hooks/exhaustive-deps

  const pick = (model: string) => {
    onChange(model)
    setOpen(false)
    setQuery("")
  }

  return (
    <div ref={rootRef} className="relative min-w-0 flex-1">
      <button
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={listId}
        disabled={!models.length}
        onClick={() => setOpen((v) => !v)}
        className={cn(
          "flex h-10 w-full items-center gap-2.5 rounded-lg border bg-jn-stage px-3 text-left text-[13px] outline-none focus-visible:border-jn-primary",
          open ? "border-jn-primary" : "border-jn-line",
          "disabled:cursor-not-allowed",
        )}
      >
        <span className={cn("min-w-0 flex-1 truncate", value ? "font-mono text-jn-text" : "text-jn-text-3")}>
          {value || (models.length ? t("选择模型") : t("请先获取模型"))}
        </span>
        <Icon name="expand" aria-hidden className={cn("size-4 shrink-0 text-jn-text-3 transition-transform", open && "rotate-180")} />
      </button>
      {open && (
        <div className="motion-popover absolute inset-x-0 top-full z-10 mt-1.5 flex flex-col gap-1.5 rounded-xl border border-jn-line bg-jn-surface p-1.5 shadow-popover">
          <label className="flex h-8 items-center gap-2 rounded-md bg-jn-surface px-2">
            <Icon name="search" aria-hidden className="size-3.5 shrink-0 text-jn-text-3" />
            <input
              autoFocus
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "ArrowDown") { event.preventDefault(); setActive((i) => Math.min(i + 1, visible.length - 1)) }
                else if (event.key === "ArrowUp") { event.preventDefault(); setActive((i) => Math.max(i - 1, 0)) }
                else if (event.key === "Enter" && visible[active]) { event.preventDefault(); pick(visible[active]) }
                else if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); setOpen(false) }
              }}
              placeholder={t("搜索模型")}
              aria-label={t("搜索模型")}
              aria-activedescendant={visible[active] ? `${listId}-${active}` : undefined}
              className="min-w-0 flex-1 bg-transparent text-[12px] text-jn-text outline-none placeholder:text-jn-text-3"
            />
          </label>
          <ul id={listId} role="listbox" aria-label={t("模型")} className="max-h-[196px] overflow-y-auto">
            {visible.map((item, index) => (
              <li
                key={item}
                id={`${listId}-${index}`}
                role="option"
                aria-selected={item === value}
                onMouseEnter={() => setActive(index)}
                onClick={() => pick(item)}
                className={cn(
                  "flex min-h-[34px] cursor-default items-center gap-2 rounded-[7px] px-2 py-1.5 font-mono text-xs",
                  item === value ? "bg-jn-primary-wash text-jn-primary-ink" : index === active ? "bg-jn-surface text-jn-text" : "text-jn-text",
                )}
              >
                <span className="min-w-0 flex-1 truncate">{item}</span>
                {item === value && <Icon name="check" aria-hidden className="size-[15px] shrink-0" />}
              </li>
            ))}
            {!visible.length && <li className="px-2 py-1.5 text-[12px] text-jn-text-3">{t("没有匹配的模型")}</li>}
          </ul>
        </div>
      )}
    </div>
  )
}

export function Field({ label, hint, error, children }: { label: string; hint?: string; error?: string | null; children: (id: string) => ReactNode }) {
  const id = useId()
  return (
    <div className="flex flex-col gap-[7px]">
      <label htmlFor={id} className="text-xs font-medium text-jn-text">{label}</label>
      {children(id)}
      {error ? <span className="text-[12px] text-jn-danger">{error}</span> : hint && <span className="text-[12px] text-jn-text-3">{hint}</span>}
    </div>
  )
}

export function TextInput({ id, value, onChange, onBlur, placeholder, type = "text", readOnly, disabled, mono, trailing }: {
  id: string
  value: string
  onChange: (value: string) => void
  onBlur?: () => void
  placeholder?: string
  type?: "text" | "password"
  readOnly?: boolean
  disabled?: boolean
  mono?: boolean
  trailing?: ReactNode
}) {
  return (
    <div className={cn(
      "flex h-10 items-center gap-2.5 rounded-lg border border-jn-line px-3 focus-within:border-jn-primary",
      readOnly ? "bg-jn-surface" : "bg-jn-stage",
    )}>
      <input
        id={id}
        type={type}
        value={value}
        readOnly={readOnly}
        disabled={disabled}
        onChange={(event) => onChange(event.target.value)}
        onBlur={onBlur}
        placeholder={placeholder}
        spellCheck={false}
        autoComplete="off"
        className={cn("min-w-0 flex-1 bg-transparent text-[13px] text-jn-text outline-none placeholder:text-jn-text-3", mono && "font-mono", readOnly && "text-jn-text-3")}
      />
      {trailing}
    </div>
  )
}
