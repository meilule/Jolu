import { useConnections } from "@/hooks/useConnections"
import { useSettings } from "@/hooks/useSettings"
import { t, useI18n } from "@/i18n"
import { UI_ICONS } from "@/icons"
import { cn } from "@/lib/utils"
import type { Connection, PlatformId } from "@/types"
import { createContext, useContext } from "react"

const { mail: Mail } = UI_ICONS

export const PrivacyContext = createContext(false)
export const PRIVACY_KEY = "jolu.accounts.hide-sensitive"

export function PrivacyMosaic({ label, length }: { label: string; length: number }) {
  const { t } = useI18n()
  return <span role="img" aria-label={t("{label}已隐藏", { label })} className="privacy-mosaic" style={{ width: `${Math.min(26, Math.max(8, length))}ch` }} />
}

export function SensitiveValue({ value, label, icon: IconComp = Mail, compact = false }: { value: string | null | undefined; label: string; icon?: typeof Mail; compact?: boolean }) {
  const { t } = useI18n()
  const hidden = useContext(PrivacyContext)
  return (
    <span className={cn("flex min-w-0 shrink-0 items-center gap-2 rounded-md bg-jn-surface px-2 text-[12px] text-jn-text-3", compact ? "h-5" : "h-7")}>
      <IconComp aria-hidden className="size-3.5 shrink-0" />
      {hidden && value ? <PrivacyMosaic label={label} length={value.length} /> : <span className="min-w-0 truncate" title={value || undefined}>{value || t("{label}未获取", { label })}</span>}
    </span>
  )
}

export function displayName(account: Connection, hidden: boolean) {
  return hidden && (account.baseName.includes("@") || (Boolean(account.accountEmail) && account.baseName.includes(account.accountEmail!))) ? t("账号") : account.baseName
}

export function billingSummaryText(account: Connection): string {
  const mode = account.billingMode ?? "auto"
  if (mode === "free") return t("免费计 $0")
  const mult = account.priceMultiplier ?? 1
  const multStr = `${Number(mult.toFixed(2))}x`
  const modeStr = mode === "api" ? t("实付") : mode === "subscription" ? t("等价") : t("自动")
  return `${multStr} ${modeStr}`
}

export function badgeToneFor(logoId: string, platformId: string, unauthorized: boolean): string {
  if (unauthorized) return "danger"
  if (logoId === "claude" || platformId === "claude") return "claude"
  if (logoId === "codex" || platformId === "codex") return "codex"
  if (logoId === "gemini" || platformId === "gemini") return "gemini"
  if (logoId === "zcode" || platformId === "zcode") return "zcode"
  if (logoId === "deepseek" || platformId === "deepseek") return "deepseek"
  if (logoId === "workbuddy" || logoId === "qoder" || logoId === "trae" || logoId === "croli" || platformId === "workbuddy" || platformId === "qoder" || platformId === "trae" || platformId === "croli") return "jade"
  if (logoId === "kimi" || logoId === "grok" || platformId === "kimi" || platformId === "grok") return "silver"
  return "violet"
}

export const CLI_PLATFORMS: readonly PlatformId[] = ["claude", "codex"]

export type PoolFilter = "all" | "serving" | "unpooled"
export type Conn = ReturnType<typeof useConnections>

export function islandUsers(id: string, settings: ReturnType<typeof useSettings>["settings"]): string[] {
  const users: string[] = []
  if (settings.island_connection_id === id) users.push(t("灵动岛本体"))
  settings.island_clones.forEach((clone, index) => { if (clone.connection_id === id) users.push(t("灵动岛分身 {index}", { index: index + 1 })) })
  return users
}

