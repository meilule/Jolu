import assert from "node:assert/strict"
import test from "node:test"
import {
  _resetEnCatalogForTest,
  boundTForLocale,
  detectSystemLocale,
  getLocale,
  getLocaleSnapshot,
  i18nKey,
  intlLocale,
  loadEnCatalog,
  normalizeLanguagePreference,
  registerEnCatalog,
  resolveLocale,
  setLocale,
  subscribeLocale,
  t,
  translateDynamic,
} from "./core.ts"
import { EN_CATALOG, EN_DOMAIN_MODULES } from "./locales/en/index.ts"
import { pageLabel } from "../lib/mainNavigation.ts"
import { portError, importCountsText, importDoneText } from "../lib/settingsPage.ts"
import { noticeToast } from "../lib/appNotices.ts"

registerEnCatalog(EN_CATALOG)

test("language preference normalization and system detection", () => {
  assert.equal(normalizeLanguagePreference(undefined), "zh-CN")
  assert.equal(normalizeLanguagePreference("unknown"), "zh-CN")
  assert.equal(normalizeLanguagePreference("en"), "en")
  assert.equal(normalizeLanguagePreference("system"), "system")

  assert.equal(detectSystemLocale("zh-CN"), "zh-CN")
  assert.equal(detectSystemLocale("zh-TW"), "zh-CN")
  assert.equal(detectSystemLocale("en-US"), "en")
  assert.equal(detectSystemLocale("ja-JP"), "en")
  assert.equal(detectSystemLocale(""), "zh-CN")

  assert.equal(resolveLocale(undefined, "en"), "zh-CN")
  assert.equal(resolveLocale("zh-CN", "en"), "zh-CN")
  assert.equal(resolveLocale("en", "zh-CN"), "en")
  assert.equal(resolveLocale("system", "en"), "en")
  assert.equal(resolveLocale("system", "zh-CN"), "zh-CN")
})

test("t() translates, interpolates, and reacts to locale switching", () => {
  setLocale("zh-CN")
  assert.equal(getLocale(), "zh-CN")
  assert.equal(intlLocale(), "zh-CN")
  assert.equal(t("跟随系统"), "跟随系统")
  assert.equal(t("{n} 分钟", { n: 5 }), "5 分钟")
  assert.equal(i18nKey("跟随系统"), "跟随系统")

  let calls = 0
  const unsub = subscribeLocale(() => { calls++ })
  setLocale("en")
  assert.equal(calls, 1)
  assert.equal(getLocale(), "en")
  assert.equal(intlLocale(), "en-US")
  assert.equal(t("跟随系统"), "Follow System")
  assert.equal(t("{n} 分钟", { n: 5 }), "5 min")

  setLocale("zh-CN")
  unsub()
  assert.equal(calls, 2)
})

test("boundTForLocale keeps identity per locale and changes across locales", () => {
  assert.equal(boundTForLocale("zh-CN"), boundTForLocale("zh-CN"))
  assert.equal(boundTForLocale("en"), boundTForLocale("en"))
  assert.notEqual(boundTForLocale("zh-CN"), boundTForLocale("en"))
})

test("translateDynamic translates common quota window and duration phrases", () => {
  setLocale("en")
  assert.equal(translateDynamic("5 小时"), "5h")
  assert.equal(translateDynamic("7 天"), "7d")
  assert.equal(translateDynamic("5 小时剩余"), "5h Left")
  assert.equal(translateDynamic("CUSTOM"), "CUSTOM")
  setLocale("zh-CN")
  assert.equal(translateDynamic("5 小时"), "5 小时")
})

test("domain dictionaries have no conflicting duplicate translations", () => {
  const seen = new Map()
  for (const [mod, dict] of Object.entries(EN_DOMAIN_MODULES)) {
    for (const [k, v] of Object.entries(dict)) {
      if (seen.has(k)) {
        const prev = seen.get(k)
        assert.equal(v, prev.v, `Conflict for "${k}" between ${prev.mod} and ${mod}`)
      } else {
        seen.set(k, { mod, v })
      }
      assert.equal(EN_CATALOG[k], v)
    }
  }
})

test("pure lib helpers switch output between zh-CN and en", () => {
  try {
    setLocale("zh-CN")
    assert.equal(pageLabel("gateway"), "模型路由")
    assert.equal(portError("80"), "请输入 1024–65535 的整数")
    assert.equal(importCountsText({ valid: 1200, duplicate: 180, invalid: 2 }), "1,200 条有效 · 180 条重复 · 2 条无效")

    setLocale("en")
    assert.equal(pageLabel("gateway"), "Model Routing")
    assert.equal(pageLabel("settings"), "Settings")
    assert.equal(portError("80"), "Enter an integer between 1024 and 65535")
    assert.equal(importCountsText({ valid: 1200, duplicate: 180, invalid: 2 }), "1,200 valid · 180 duplicates · 2 invalid")
    assert.equal(importDoneText({ requests_changed: 10, skipped: 2 }), "Done: imported 10, skipped 2")

    const toast = noticeToast(
      { id: 1, kind: "task", task_id: 7, state: "completed", platform: "codex", task_name: "Daily sync", reason: null },
      { account: () => {}, task: () => {} },
    )
    assert.equal(toast.title, "Task Completed")
    assert.equal(toast.action?.label, "View Task")
  } finally {
    setLocale("zh-CN")
  }
})

test("loadEnCatalog dynamically loads English dictionary and notifies subscribers", async () => {
  try {
    _resetEnCatalogForTest()
    setLocale("en")
    assert.equal(getLocaleSnapshot(), "en:0")
    const beforeLoadT = boundTForLocale("en")
    assert.equal(t("跟随系统"), "跟随系统")

    let notified = 0
    const unsub = subscribeLocale(() => { notified++ })
    const loaded = await loadEnCatalog()
    unsub()

    assert.equal(loaded, EN_CATALOG)
    assert.equal(getLocaleSnapshot(), "en:1")
    assert.equal(notified, 1)
    assert.notEqual(boundTForLocale("en"), beforeLoadT)
    assert.equal(t("跟随系统"), "Follow System")
  } finally {
    registerEnCatalog(EN_CATALOG)
    setLocale("zh-CN")
  }
})
