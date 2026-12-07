#!/usr/bin/env node
/**
 * 新版前端的架构检查。退出码非零即失败，用于提交前。
 *
 * ## 为什么不用 ESLint
 *
 * 前端架构文档 §8 把「是否引入 ESLint」列为待确认。在拍板之前，这里用一段
 * 扫描脚本把四条硬规矩落地——等真接 ESLint 时，前三条会变成
 * `no-restricted-imports` / lint 规则，脚本再随之收口。
 *
 * ## 检查范围覆盖新目录与已彻底拆分的旧区模块
 *
 * 规则对 `ui/` `icons/` `motion/` `features/` `theme/` 以及已重构收口的
 * `components/island/demo/` `views/island/` `views/IslandView.tsx` 生效。
 * 尚未重构的旧 `components/` `views/` `hooks/` 随后续拆页逐步纳入，避免一次
 * 制造存量红灯，同时保证新拆出的页面绝不退化回大单体。
 *
 * ## 四条规则
 *
 * 1. **图标只从 `@/icons` 拿。** 直接 import `lucide-react` 会让同一个语义
 *    出现两种画法（「刷新」曾有 RefreshCw 和 RotateCw 两版）。
 * 2. **动效只从 `@/motion` 拿。** 页面直接写 `<motion.div>` + 字面量参数，
 *    会让时长与曲线散落在各处；令牌必须同源（见 motion/tokens.test.mjs）。
 * 3. **不写色值字面量。** `#16A862`、`text-[#fff]`、`bg-[#000]` 这类写法规避了
 *    令牌，深色主题下不会跟着变。
 * 4. **单文件不超过 600 行。** 防止组件或视图在迭代中再次堆成千行单体文件，
 *    超过上限必须按场景/子视图/纯逻辑拆分。
 *
 * 用法（仓库根目录）：
 *     node scripts/dev/check-frontend-architecture.mjs
 */

import { readdir, readFile } from "node:fs/promises"
import { existsSync } from "node:fs"
import path from "node:path"
import { pathToFileURL } from "node:url"

const ROOT = path.resolve(import.meta.dirname, "../..")
const SRC = path.join(ROOT, "frontend", "src")

/** 单文件行数硬上限（所有纳入检查的 .ts/.tsx 文件）。 */
export const MAX_FILE_LINES = 600

/** 规则生效的目录（相对 frontend/src）。 */
export const ENFORCED_DIRS = [
  "ui",
  "icons",
  "motion",
  "features",
  "theme",
  "i18n",
  "components/island/demo",
  "views/island",
]

/** 规则生效的单文件（相对 frontend/src，用于已收口的顶层视图壳）。 */
export const ENFORCED_FILES = ["views/IslandView.tsx"]

/** 按规则精确放行（仅注册表与封装层本身，不再豁免行数上限）。 */
const RULE_ALLOW = {
  "no-direct-icon-import": new Set(["icons/ui.ts"]),
  "no-direct-motion-import": new Set(["motion/tokens.ts", "motion/components.tsx"]),
  "no-hex-color-literal": new Set(["icons/ui.ts", "motion/tokens.ts", "motion/components.tsx"]),
  "max-file-lines": new Set(),
}

/** 统计源码行数（按换行归一化，忽略末尾单个换行符）。 */
export function countLines(text) {
  if (!text) return 0
  const normalized = text.replace(/\r\n/g, "\n")
  const trimmed = normalized.endsWith("\n") ? normalized.slice(0, -1) : normalized
  return trimmed.length === 0 ? 0 : trimmed.split("\n").length
}

/** 对单个源码文件执行四条架构规则检查，返回违规列表。 */
export function checkSource(rel, text, options = {}) {
  const maxFileLines = options.maxFileLines ?? MAX_FILE_LINES
  const normalizedRel = rel.split(path.sep).join("/")
  const violations = []

  if (
    !RULE_ALLOW["no-direct-icon-import"].has(normalizedRel) &&
    /from\s+["']lucide-react["']/.test(text)
  ) {
    violations.push({
      file: normalizedRel,
      rule: "no-direct-icon-import",
      message: '直接 import lucide-react：改用 `import { Icon } from "@/icons"`，语义名见 icons/ui.ts',
    })
  }

  if (
    !RULE_ALLOW["no-direct-motion-import"].has(normalizedRel) &&
    /from\s+["'](?:framer-)?motion(?:\/react)?["']/.test(text)
  ) {
    violations.push({
      file: normalizedRel,
      rule: "no-direct-motion-import",
      message: '直接 import 动效库：改用 `import { … } from "@/motion"`，时长与曲线见 motion/tokens.ts',
    })
  }

  if (!RULE_ALLOW["no-hex-color-literal"].has(normalizedRel)) {
    const withoutComments = text
      .split("\n")
      .filter((line) => !line.trim().startsWith("//") && !line.trim().startsWith("*"))
      .join("\n")
    if (/#[0-9a-fA-F]{6}\b/.test(withoutComments) || /#[0-9a-fA-F]{3}\b/.test(withoutComments)) {
      violations.push({
        file: normalizedRel,
        rule: "no-hex-color-literal",
        message: "出现十六进制色值：改用 jn-* 令牌（bg-jn-primary / text-jn-text-2…），深色主题才会跟着变",
      })
    }
  }

  if (!RULE_ALLOW["max-file-lines"].has(normalizedRel)) {
    const lines = countLines(text)
    if (lines > maxFileLines) {
      violations.push({
        file: normalizedRel,
        rule: "max-file-lines",
        message: `文件共 ${lines} 行，超过单文件上限 ${maxFileLines} 行：请按职责拆分模块，避免继续堆积`,
      })
    }
  }

  return violations
}

/** 递归收集源码文件（跳过测试与快照）。 */
async function collect(dir, out = []) {
  const entries = await readdir(dir, { withFileTypes: true })
  for (const entry of entries) {
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) {
      if (entry.name === "node_modules" || entry.name === "snapshot") continue
      await collect(full, out)
    } else if (/\.(ts|tsx)$/.test(entry.name) && !entry.name.endsWith(".test.ts")) {
      out.push(full)
    }
  }
  return out
}

export async function runArchitectureCheck(srcDir = SRC) {
  const violations = []
  const scanned = []
  const seen = new Set()

  const filesToCheck = []
  for (const dirName of ENFORCED_DIRS) {
    const dir = path.join(srcDir, dirName)
    if (!existsSync(dir)) continue // 还没建起来的目录不算失败
    for (const file of await collect(dir)) {
      filesToCheck.push(file)
    }
  }
  for (const relFile of ENFORCED_FILES) {
    const full = path.join(srcDir, relFile)
    if (existsSync(full)) filesToCheck.push(full)
  }

  for (const file of filesToCheck) {
    const rel = path.relative(srcDir, file).split(path.sep).join("/")
    if (seen.has(rel)) continue
    seen.add(rel)
    const text = await readFile(file, "utf8")
    scanned.push(rel)
    violations.push(...checkSource(rel, text))
  }

  return { scanned, violations }
}

const isCli =
  Boolean(process.argv[1]) &&
  pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url

if (isCli) {
  const { scanned, violations } = await runArchitectureCheck()
  const scopeLabel = [...ENFORCED_DIRS, ...ENFORCED_FILES].join(" / ")

  if (violations.length === 0) {
    console.log(
      `架构检查通过（扫描 ${scanned.length} 个文件，单文件上限 ${MAX_FILE_LINES} 行，规则生效范围：${scopeLabel}）`,
    )
    process.exit(0)
  }

  console.error(`架构检查发现 ${violations.length} 处问题：\n`)
  for (const v of violations) {
    console.error(`  ${v.file}`)
    console.error(`    [${v.rule}] ${v.message}\n`)
  }
  process.exit(1)
}
