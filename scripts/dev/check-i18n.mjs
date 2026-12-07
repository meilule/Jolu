#!/usr/bin/env node
import { readdir, readFile } from "node:fs/promises"
import path from "node:path"
import { pathToFileURL } from "node:url"
import ts from "../../frontend/node_modules/typescript/lib/typescript.js"

const ROOT = path.resolve(import.meta.dirname, "../..")
const SRC = path.join(ROOT, "frontend", "src")
const EN_DIR = path.join(SRC, "i18n", "locales", "en")
const EN_INDEX = path.join(EN_DIR, "index.ts")

const CJK_RE = /[\u4e00-\u9fff]/
const PLACEHOLDER_RE = /\{([a-zA-Z0-9_]+)\}/g
const LOCALE_CALL_METHODS = new Set(["toLocaleString", "toLocaleTimeString", "toLocaleDateString"])
const HOOK_CALLS = new Set(["useI18n", "useT", "useLocale"])

function placeholdersOf(text) {
  const set = new Set()
  for (const m of text.matchAll(PLACEHOLDER_RE)) {
    set.add(m[1])
  }
  return [...set].sort()
}

async function collectFiles(dir, out = []) {
  const entries = await readdir(dir, { withFileTypes: true })
  for (const entry of entries) {
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) {
      if (["node_modules", "snapshot", "mock", "i18n"].includes(entry.name)) continue
      await collectFiles(full, out)
    } else if (
      /\.(ts|tsx)$/.test(entry.name) &&
      !entry.name.endsWith(".test.ts") &&
      !entry.name.endsWith(".d.ts")
    ) {
      out.push(full)
    }
  }
  return out
}

function getLineCol(sf, pos) {
  const lc = sf.getLineAndCharacterOfPosition(pos)
  return { line: lc.line + 1, col: lc.character + 1 }
}

function hasIgnoreMarker(node, sf, text) {
  let cur = node
  for (let i = 0; i < 4 && cur; i++) {
    const start = cur.getFullStart()
    const leading = text.slice(start, cur.getStart(sf))
    if (/i18n-ignore|i18n-data/.test(leading)) return true
    cur = cur.parent
  }
  const { line } = sf.getLineAndCharacterOfPosition(node.getStart(sf))
  const lineStart = sf.getPositionOfLineAndCharacter(line, 0)
  const lineEnd = text.indexOf("\n", lineStart)
  const lineText = text.slice(lineStart, lineEnd === -1 ? text.length : lineEnd)
  return /i18n-ignore|i18n-data/.test(lineText)
}

function isInsideConsoleCall(node) {
  let cur = node.parent
  while (cur) {
    if (ts.isCallExpression(cur) && ts.isPropertyAccessExpression(cur.expression)) {
      const expr = cur.expression
      if (
        ts.isIdentifier(expr.expression) &&
        expr.expression.text === "console" &&
        ["log", "info", "warn", "error", "debug"].includes(expr.name.text)
      ) {
        return true
      }
    }
    cur = cur.parent
  }
  return false
}

function isRegexArg(node) {
  const p = node.parent
  if (!p) return false
  return (ts.isNewExpression(p) || ts.isCallExpression(p)) && ts.isIdentifier(p.expression) && p.expression.text === "RegExp"
}

function hasEnclosingFunction(node) {
  let cur = node.parent
  while (cur) {
    if (ts.isFunctionLike(cur)) return true
    cur = cur.parent
  }
  return false
}

function getTranslationCallName(callExpr) {
  if (ts.isIdentifier(callExpr.expression)) {
    const name = callExpr.expression.text
    if (name === "t" || name === "i18nKey") return name
  } else if (ts.isPropertyAccessExpression(callExpr.expression) && callExpr.expression.name.text === "t") {
    return "t"
  }
  return null
}

function collectHookBodyRefs(fnNode) {
  let usesT = false
  let usesDynamic = false
  let usesIntlLocale = false
  let usesIsEn = false
  function walkBody(n) {
    if (ts.isCallExpression(n)) {
      const cname = getTranslationCallName(n)
      if (cname === "t") usesT = true
      else if (ts.isIdentifier(n.expression) && n.expression.text === "translateDynamic") usesDynamic = true
      else if (ts.isIdentifier(n.expression) && n.expression.text === "intlLocale") usesIntlLocale = true
    } else if (ts.isIdentifier(n)) {
      if (n.text === "intlLocale") usesIntlLocale = true
      if (n.text === "isEn") usesIsEn = true
    }
    ts.forEachChild(n, walkBody)
  }
  walkBody(fnNode)
  return { usesT, usesDynamic, usesIntlLocale, usesIsEn }
}

function collectDepNames(arrayNode) {
  const names = new Set()
  for (const el of arrayNode.elements) {
    if (ts.isIdentifier(el)) names.add(el.text)
    else if (ts.isPropertyAccessExpression(el)) names.add(el.name.text)
  }
  return names
}

/** 检查英文词典源文件：单文件重复键、译文残留汉字。 */
export function checkEnDictionarySource(rel, text) {
  const sf = ts.createSourceFile(rel, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS)
  const issues = []
  function addIssue(kind, node, message) {
    const { line, col } = getLineCol(sf, node.getStart(sf))
    issues.push({ file: rel, line, col, kind, message })
  }
  function visit(node) {
    if (ts.isObjectLiteralExpression(node)) {
      const seen = new Set()
      for (const prop of node.properties) {
        if (!ts.isPropertyAssignment(prop)) continue
        if (ts.isStringLiteral(prop.name) || ts.isNoSubstitutionTemplateLiteral(prop.name)) {
          const k = prop.name.text
          if (seen.has(k)) {
            addIssue("duplicate-key-in-file", prop.name, `Duplicate key ${JSON.stringify(k)} in dictionary file`)
          }
          seen.add(k)
        }
        if (
          (ts.isStringLiteral(prop.initializer) || ts.isNoSubstitutionTemplateLiteral(prop.initializer)) &&
          CJK_RE.test(prop.initializer.text) &&
          !hasIgnoreMarker(prop, sf, text)
        ) {
          addIssue(
            "cjk-in-en-value",
            prop.initializer,
            `English dictionary value contains CJK characters: ${JSON.stringify(prop.initializer.text)}`,
          )
        }
      }
    }
    ts.forEachChild(node, visit)
  }
  visit(sf)
  return issues
}

/** 检查单个前端源码文件并收集静态引用的字典键。 */
export function checkFile(rel, text, enCatalog, usedKeys = null) {
  const sf = ts.createSourceFile(
    rel,
    text,
    ts.ScriptTarget.Latest,
    true,
    rel.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS,
  )
  const issues = []
  const isTsx = rel.endsWith(".tsx")
  const isLib = rel.startsWith("lib/")
  let directTImportNode = null
  let hasReactI18nHook = false

  function addIssue(kind, node, message, extra = {}) {
    const { line, col } = getLineCol(sf, node.getStart(sf))
    issues.push({ file: rel, line, col, kind, message, ...extra })
  }

  function visit(node) {
    if (ts.isImportDeclaration(node) && ts.isStringLiteral(node.moduleSpecifier)) {
      const spec = node.moduleSpecifier.text
      if (isLib && /^@\/i18n(\/|$)/.test(spec)) {
        addIssue("no-alias-i18n-in-lib", node.moduleSpecifier, `Use relative ../i18n/core.ts import in lib/ instead of ${JSON.stringify(spec)}`)
      }
      if (isTsx && /(?:^@\/i18n$|i18n(?:\/index(?:\.ts)?|\/core(?:\.ts)?)?$)/.test(spec) && node.importClause?.namedBindings && ts.isNamedImports(node.importClause.namedBindings)) {
        for (const el of node.importClause.namedBindings.elements) {
          const imported = el.propertyName?.text ?? el.name.text
          if (imported === "t") {
            directTImportNode = el
          }
        }
      }
    }

    if (ts.isCallExpression(node)) {
      if (ts.isIdentifier(node.expression) && HOOK_CALLS.has(node.expression.text)) {
        hasReactI18nHook = true
      }

      if (ts.isIdentifier(node.expression) && (node.expression.text === "useMemo" || node.expression.text === "useCallback") && node.arguments.length >= 2) {
        const hookName = node.expression.text
        const depsArg = node.arguments[1]
        if (ts.isArrayLiteralExpression(depsArg)) {
          const refs = collectHookBodyRefs(node.arguments[0])
          const deps = collectDepNames(depsArg)
          if (hookName === "useMemo" && (refs.usesT || refs.usesDynamic || refs.usesIntlLocale || refs.usesIsEn)) {
            if (!deps.has("t") && !deps.has("locale") && !deps.has("intlLocale") && !deps.has("isEn")) {
              addIssue("stale-hook-deps", depsArg, "useMemo uses i18n formatting/translation without t or locale in dependency array")
            }
          } else if (hookName === "useCallback" && ((refs.usesIntlLocale && !deps.has("intlLocale") && !deps.has("locale")) || (refs.usesIsEn && !deps.has("isEn") && !deps.has("locale")))) {
            addIssue("stale-hook-deps", depsArg, "useCallback captures intlLocale/isEn without listing it or locale in dependency array")
          }
        }
      }

      const callName = getTranslationCallName(node)
      if (callName && node.arguments.length > 0) {
        if (callName === "t" && !hasEnclosingFunction(node)) {
          addIssue("no-top-level-t", node, "Top-level t() call runs once at module load; use i18nKey() and translate at render/call time")
        }
        const arg0 = node.arguments[0]
        if (ts.isTemplateExpression(arg0)) {
          addIssue("dynamic-t-key", arg0, `${callName}() first argument must be a static string, not a template interpolation`)
        } else if (ts.isStringLiteral(arg0) || ts.isNoSubstitutionTemplateLiteral(arg0)) {
          const key = arg0.text
          const ctxArg = callName === "t" ? node.arguments[2] : node.arguments[1]
          const ctx = ctxArg && (ts.isStringLiteral(ctxArg) || ts.isNoSubstitutionTemplateLiteral(ctxArg)) ? ctxArg.text : undefined
          if (usedKeys) {
            if (ctx) {
              const scoped = `${ctx}\u0004${key}`
              usedKeys.add(scoped)
              if (enCatalog[scoped] === undefined && enCatalog[key] !== undefined) usedKeys.add(key)
            } else {
              usedKeys.add(key)
            }
          }
          if (CJK_RE.test(key)) {
            const lookupKey = ctx ? `${ctx}\u0004${key}` : key
            const enVal = enCatalog[lookupKey] ?? (ctx ? enCatalog[key] : undefined)
            if (enVal === undefined) {
              addIssue("missing-en-key", arg0, `Missing English translation for key: ${JSON.stringify(key)}${ctx ? ` (context: ${ctx})` : ""}`, { key })
            } else {
              const zhVars = placeholdersOf(key)
              const enVars = placeholdersOf(enVal)
              if (zhVars.join(",") !== enVars.join(",")) {
                addIssue(
                  "placeholder-mismatch",
                  arg0,
                  `Placeholder mismatch for ${JSON.stringify(key)}: zh={${zhVars.join(",")}} vs en={${enVars.join(",")}}`,
                )
              }
            }
          }
        }
      }

      if (
        ts.isPropertyAccessExpression(node.expression) &&
        LOCALE_CALL_METHODS.has(node.expression.name.text) &&
        node.arguments.length > 0 &&
        ts.isStringLiteral(node.arguments[0]) &&
        node.arguments[0].text === "zh-CN"
      ) {
        addIssue("hardcoded-locale", node.arguments[0], `Replace hardcoded "zh-CN" in .${node.expression.name.text}() with intlLocale()`)
      }
    }

    if (
      ts.isStringLiteral(node) ||
      ts.isNoSubstitutionTemplateLiteral(node) ||
      ts.isJsxText(node) ||
      ts.isTemplateHead(node) ||
      ts.isTemplateMiddle(node) ||
      ts.isTemplateTail(node)
    ) {
      const val = node.text
      if (CJK_RE.test(val)) {
        const isFirstArgOfT =
          node.parent &&
          ts.isCallExpression(node.parent) &&
          node.parent.arguments[0] === node &&
          Boolean(getTranslationCallName(node.parent))
        if (!isFirstArgOfT && !hasIgnoreMarker(node, sf, text) && !isInsideConsoleCall(node) && !isRegexArg(node)) {
          const preview = val.trim().replace(/\s+/g, " ").slice(0, 60)
          addIssue("untranslated-zh", node, `Untranslated Chinese literal: ${JSON.stringify(preview)}`)
        }
      }
    }

    ts.forEachChild(node, visit)
  }

  visit(sf)
  if (directTImportNode && !hasReactI18nHook) {
    addIssue("missing-react-i18n-hook", directTImportNode, ".tsx file imports static t without calling useI18n(), useT(), or useLocale()")
  }
  return issues
}

function parseArgs(argv) {
  const areas = []
  let summary = false
  let verbose = false
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i]
    if (a === "--area" && argv[i + 1]) {
      for (const part of argv[++i].split(",")) {
        const trimmed = part.trim().replace(/\\/g, "/").replace(/\/+$/, "")
        if (trimmed) areas.push(trimmed)
      }
    } else if (a === "--summary") {
      summary = true
    } else if (a === "--verbose") {
      verbose = true
    }
  }
  return { areas, summary, verbose }
}

function matchesArea(rel, areas) {
  if (areas.length === 0) return true
  return areas.some((area) => rel === area || rel.startsWith(`${area}/`) || rel.startsWith(area))
}

export async function runI18nCheck({ areas = [] } = {}) {
  const enMod = await import(pathToFileURL(EN_INDEX).href)
  const enCatalog = enMod.EN_CATALOG
  const domainModules = enMod.EN_DOMAIN_MODULES || {}

  const issues = []
  const seenKeys = new Map()
  if (areas.length === 0) {
    for (const [modName, dict] of Object.entries(domainModules)) {
      for (const [k, v] of Object.entries(dict)) {
        const prev = seenKeys.get(k)
        if (prev && prev.value !== v) {
          issues.push({
            file: `i18n/locales/en/${modName}.ts`,
            line: 1,
            col: 1,
            kind: "duplicate-conflict",
            message: `Conflicting English value for ${JSON.stringify(k)}: ${prev.mod}=${JSON.stringify(prev.value)} vs ${modName}=${JSON.stringify(v)}`,
          })
        } else if (!prev) {
          seenKeys.set(k, { mod: modName, value: v })
        }
      }
    }

    for (const entry of await readdir(EN_DIR, { withFileTypes: true })) {
      if (!entry.isFile() || !entry.name.endsWith(".ts") || entry.name === "index.ts") continue
      const full = path.join(EN_DIR, entry.name)
      const rel = path.relative(SRC, full).replace(/\\/g, "/")
      issues.push(...checkEnDictionarySource(rel, await readFile(full, "utf8")))
    }
  }

  const allFiles = await collectFiles(SRC)
  const usedKeys = areas.length === 0 ? new Set() : null
  let scanned = 0
  for (const full of allFiles) {
    const rel = path.relative(SRC, full).replace(/\\/g, "/")
    if (!matchesArea(rel, areas)) continue
    scanned++
    const text = await readFile(full, "utf8")
    issues.push(...checkFile(rel, text, enCatalog, usedKeys))
  }

  if (usedKeys) {
    for (const [modName, dict] of Object.entries(domainModules)) {
      if (modName === "dynamic") continue
      for (const key of Object.keys(dict)) {
        if (!usedKeys.has(key)) {
          issues.push({
            file: `i18n/locales/en/${modName}.ts`,
            line: 1,
            col: 1,
            kind: "unused-en-key",
            message: `Unused English dictionary key not matched by static t() or i18nKey(): ${JSON.stringify(key)}`,
          })
        }
      }
    }
  }

  return { scanned, issues }
}

const isCli = Boolean(process.argv[1]) && pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url

if (isCli) {
  const { areas, summary, verbose } = parseArgs(process.argv.slice(2))
  const { scanned, issues } = await runI18nCheck({ areas })

  if (summary) {
    const counts = new Map()
    for (const issue of issues) {
      const key = `${issue.file} [${issue.kind}]`
      counts.set(key, (counts.get(key) || 0) + 1)
    }
    console.log(`Scanned ${scanned} files, found ${issues.length} i18n issue(s):`)
    for (const [k, v] of [...counts.entries()].sort((a, b) => b[1] - a[1])) {
      console.log(`  ${String(v).padStart(4)}  ${k}`)
    }
    process.exit(0)
  }

  if (issues.length === 0) {
    console.log(`i18n check passed (${scanned} files scanned${areas.length ? `, areas: ${areas.join(", ")}` : ""}).`)
    process.exit(0)
  }

  console.error(`i18n check found ${issues.length} issue(s) across ${scanned} files:\n`)
  const limit = verbose ? issues.length : Math.min(issues.length, 80)
  for (let i = 0; i < limit; i++) {
    const item = issues[i]
    console.error(`  ${item.file}:${item.line}:${item.col} [${item.kind}] ${item.message}`)
  }
  if (issues.length > limit) {
    console.error(`\n  ... and ${issues.length - limit} more issue(s). Pass --verbose to list all.`)
  }
  process.exit(1)
}
