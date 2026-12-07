import assert from "node:assert/strict"
import test from "node:test"
import { checkEnDictionarySource, checkFile } from "./check-i18n.mjs"

const CATALOG = {
  "你好": "Hello",
  "共 {count} 条": "{count} total",
  "tray\u0004已开启": "On",
}

test("checkFile flags untranslated Chinese, dynamic t(), missing keys, placeholder mismatches, and hardcoded zh-CN", () => {
  const bad = [
    'import { useI18n } from "@/i18n"',
    "export function Demo({ count }: { count: number }) {",
    "  const { t } = useI18n()",
    '  const a = "未翻译文案"',
    "  const b = t(`模板 ${count}`)",
    '  const c = t("不存在的键")',
    '  const d = t("共 {count} 条", { n: count })',
    '  const e = new Date().toLocaleTimeString("zh-CN")',
    '  return <div>{a}{b}{c}{d}{e}</div>',
    "}",
  ].join("\n")
  const issues = checkFile("views/Demo.tsx", bad, { ...CATALOG, "共 {count} 条": "Total without placeholder" })
  const kinds = issues.map((i) => i.kind)
  assert.ok(kinds.includes("untranslated-zh"))
  assert.ok(kinds.includes("dynamic-t-key"))
  assert.ok(kinds.includes("missing-en-key"))
  assert.ok(kinds.includes("placeholder-mismatch"))
  assert.ok(kinds.includes("hardcoded-locale"))
})

test("checkFile catches top-level t(), missing hook in .tsx, stale hook deps, and @/i18n in lib/", () => {
  const topLevel = 'import { t } from "../i18n/core.ts"\nexport const LABEL = t("你好")\n'
  assert.deepEqual(
    checkFile("lib/sample.ts", topLevel, CATALOG).map((i) => i.kind),
    ["no-top-level-t"],
  )

  const aliasInLib = 'import { t } from "@/i18n"\nexport const fn = () => t("你好")\n'
  assert.deepEqual(
    checkFile("lib/sample.ts", aliasInLib, CATALOG).map((i) => i.kind),
    ["no-alias-i18n-in-lib"],
  )

  const missingHook = 'import { t } from "@/i18n"\nexport function Card() { return <span>{t("你好")}</span> }\n'
  assert.deepEqual(
    checkFile("components/Card.tsx", missingHook, CATALOG).map((i) => i.kind),
    ["missing-react-i18n-hook"],
  )

  const staleMemo = [
    'import { useMemo } from "react"',
    'import { useI18n } from "@/i18n"',
    "export function Card() {",
    "  const { t } = useI18n()",
    '  const v = useMemo(() => t("你好"), [])',
    "  return <span>{v}</span>",
    "}",
  ].join("\n")
  assert.deepEqual(
    checkFile("components/Card.tsx", staleMemo, CATALOG).map((i) => i.kind),
    ["stale-hook-deps"],
  )
})

test("checkFile accepts valid React and lib usage and tracks used keys", () => {
  const validLib = [
    'import { i18nKey, t } from "../i18n/core.ts"',
    'export const ITEMS = [{ label: i18nKey("你好") }]',
    'export function formatCount(count: number) { return t("共 {count} 条", { count }) }',
  ].join("\n")
  const used = new Set()
  assert.deepEqual(checkFile("lib/valid.ts", validLib, CATALOG, used), [])
  assert.ok(used.has("你好"))
  assert.ok(used.has("共 {count} 条"))

  const validTsx = [
    'import { useMemo } from "react"',
    'import { useI18n } from "@/i18n"',
    "export function Card() {",
    "  const { t } = useI18n()",
    '  const label = useMemo(() => t("已开启", undefined, "tray"), [t])',
    "  return <span>{label}</span>",
    "}",
  ].join("\n")
  const tsxUsed = new Set()
  assert.deepEqual(checkFile("components/Card.tsx", validTsx, CATALOG, tsxUsed), [])
  assert.ok(tsxUsed.has("tray\u0004已开启"))
})

test("checkEnDictionarySource catches duplicate keys and CJK inside EN values unless ignored", () => {
  const bad = [
    "export const sample = {",
    '  "你好": "Hello",',
    '  "你好": "Hi",',
    '  "示例": "Example with 汉字",',
    '  /* i18n-ignore */ "白名单": "Example with 汉字",',
    "}",
  ].join("\n")
  const kinds = checkEnDictionarySource("i18n/locales/en/sample.ts", bad).map((i) => i.kind)
  assert.deepEqual(kinds, ["duplicate-key-in-file", "cjk-in-en-value"])
})
