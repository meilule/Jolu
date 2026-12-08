export type LanguagePreference = "system" | "zh-CN" | "en"
export type Locale = "zh-CN" | "en"
export type Params = Record<string, string | number | boolean | null | undefined>

let currentLocale: Locale = "zh-CN"
let enCatalog: Record<string, string> | null = null
let enCatalogPromise: Promise<Record<string, string>> | null = null
const listeners = new Set<() => void>()

function notifyLocaleListeners(): void {
  listeners.forEach((listener) => listener())
}

export function registerEnCatalog(catalog: Record<string, string>): void {
  if (enCatalog === catalog) return
  enCatalog = catalog
  enCatalogPromise = Promise.resolve(catalog)
  notifyLocaleListeners()
}

export function loadEnCatalog(): Promise<Record<string, string>> {
  if (enCatalog) return Promise.resolve(enCatalog)
  if (!enCatalogPromise) {
    enCatalogPromise = import("./locales/en/index.ts")
      .then((mod) => {
        registerEnCatalog(mod.EN_CATALOG)
        return mod.EN_CATALOG
      })
      .catch((error) => {
        enCatalogPromise = null
        throw error
      })
  }
  return enCatalogPromise
}

export function _resetEnCatalogForTest(): void {
  enCatalog = null
  enCatalogPromise = null
  notifyLocaleListeners()
}

export function normalizeLanguagePreference(value: string | null | undefined): LanguagePreference {
  if (value === "system" || value === "zh-CN" || value === "en") return value
  return "zh-CN"
}

export function detectSystemLocale(navLang?: string | null): Locale {
  const raw = (navLang ?? (typeof navigator !== "undefined" ? navigator.language : "")).trim().toLowerCase()
  if (!raw || raw.startsWith("zh")) return "zh-CN"
  return "en"
}

export function resolveLocale(pref: string | null | undefined, systemLocale?: Locale): Locale {
  if (pref === "en") return "en"
  if (pref === "zh-CN") return "zh-CN"
  if (pref === "system") return systemLocale ?? detectSystemLocale()
  return "zh-CN"
}

export function getLocale(): Locale {
  return currentLocale
}

export function getLocaleSnapshot(): string {
  return currentLocale === "en" ? `en:${enCatalog ? 1 : 0}` : "zh-CN"
}

export function setLocale(next: Locale): void {
  if (typeof document !== "undefined" && document.documentElement.lang !== next) {
    document.documentElement.lang = next
  }
  if (next === "en" && !enCatalog) {
    void loadEnCatalog().catch(() => {})
  }
  if (currentLocale === next) return
  currentLocale = next
  notifyLocaleListeners()
}

export function subscribeLocale(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function intlLocale(locale: Locale = currentLocale): "zh-CN" | "en-US" {
  return locale === "en" ? "en-US" : "zh-CN"
}

function interpolate(template: string, params?: Params): string {
  if (!params) return template
  return template.replace(/\{([a-zA-Z0-9_]+)\}/g, (full, key: string) => {
    if (!Object.prototype.hasOwnProperty.call(params, key)) return full
    const value = params[key]
    return value === undefined || value === null ? full : String(value)
  })
}

/** 标记仍须保留原中文常量值（供单测或下游 `t(item.label)` 使用）的字典键，保证静态检查能核对译文。 */
export function i18nKey<T extends string>(text: T, _context?: string): T {
  return text
}

export function t(text: string, params?: Params, context?: string): string {
  const dict = enCatalog
  const template = currentLocale === "en" && dict
    ? ((context ? dict[`${context}\u0004${text}`] : undefined) ?? dict[text] ?? text)
    : text
  return interpolate(template, params)
}

const LOCALE_T: Record<Locale, typeof t> = {
  "zh-CN": (text: string, params?: Params, context?: string) => t(text, params, context),
  en: (text: string, params?: Params, context?: string) => t(text, params, context),
}
const EN_LOADED_T: typeof t = (text: string, params?: Params, context?: string) => t(text, params, context)

/** 按当前语言返回引用稳定的翻译函数：同一语言内引用不变，切换语言或英文词典异步就绪时引用变化，驱动 `useMemo` 等钩子重算。 */
export function boundTForLocale(locale: Locale): typeof t {
  if (locale === "en" && enCatalog !== null) return EN_LOADED_T
  return LOCALE_T[locale]
}

export function translateDynamic(text: string): string {
  if (currentLocale === "zh-CN" || !text) return text
  const trimmed = text.trim()
  if (!trimmed) return text
  const direct = enCatalog?.[trimmed]
  if (direct) return direct

  let m = trimmed.match(/^(\d+(?:\.\d+)?)\s*小时剩余$/)
  if (m) return `${m[1]}h Left`
  m = trimmed.match(/^(\d+(?:\.\d+)?)\s*天剩余$/)
  if (m) return `${m[1]}d Left`
  m = trimmed.match(/^(\d+(?:\.\d+)?)\s*小时$/)
  if (m) return `${m[1]}h`
  m = trimmed.match(/^(\d+(?:\.\d+)?)\s*天$/)
  if (m) return `${m[1]}d`
  m = trimmed.match(/^(\d+)\s*分钟$/)
  if (m) return `${m[1]} min`
  m = trimmed.match(/^(.+?)剩余\s*(\d+(?:\.\d+)?)%$/)
  if (m) return `${translateDynamic(m[1])}: ${m[2]}% left`
  m = trimmed.match(/^(.+?)\s*剩余$/)
  if (m) return `${translateDynamic(m[1])} Left`

  return text
}
