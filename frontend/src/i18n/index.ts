import { useEffect, useLayoutEffect, useSyncExternalStore } from "react"
import { boundTForLocale, getLocaleSnapshot, intlLocale, resolveLocale, setLocale, subscribeLocale, type Locale } from "./core.ts"

export * from "./core.ts"

const serverSnapshot = (): string => "zh-CN"

export function useLocale(): Locale {
  return useSyncExternalStore(subscribeLocale, getLocaleSnapshot, serverSnapshot) === "zh-CN" ? "zh-CN" : "en"
}

export function useI18n() {
  const locale = useLocale()
  return {
    locale,
    intlLocale: intlLocale(locale),
    isEn: locale === "en",
    t: boundTForLocale(locale),
  }
}

export function useT() {
  const locale = useLocale()
  return boundTForLocale(locale)
}

export function useSyncLanguage(pref: string | null | undefined): void {
  useLayoutEffect(() => {
    setLocale(resolveLocale(pref))
  }, [pref])

  useEffect(() => {
    if (pref !== "system" || typeof window === "undefined") return
    const onChange = () => setLocale(resolveLocale("system"))
    window.addEventListener("languagechange", onChange)
    return () => window.removeEventListener("languagechange", onChange)
  }, [pref])
}
