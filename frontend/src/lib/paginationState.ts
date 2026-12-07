import { t } from "../i18n/core.ts"

export type PageParseResult = { page: number; error: null } | { page: null; error: string }

export function parsePageInput(value: string, pageCount: number): PageParseResult {
  const trimmed = value.trim()
  if (!/^\d+$/.test(trimmed)) return { page: null, error: t("请输入整数页码") }
  const page = Number(trimmed)
  if (!Number.isSafeInteger(page) || page < 1 || page > pageCount) {
    return { page: null, error: t("页码范围为 1–{pageCount}", { pageCount }) }
  }
  return { page, error: null }
}
