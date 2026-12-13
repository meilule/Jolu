import { readdir, readFile, writeFile } from "node:fs/promises"
import { execFileSync } from "node:child_process"
import path from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"
import { ENFORCED_DIRS, ENFORCED_FILES, checkSource, countLines } from "./check-frontend-architecture.mjs"
import { ts, rustCode, frontendEdges, backendEdges, cyclicEdges } from "./architecture-graph.mjs"
export const ROOT = fileURLToPath(new URL("../../", import.meta.url))
export const BASELINE = "scripts/dev/architecture-baseline.json"

export async function sourcesAt(directory, extension) {
  const result = new Map()
  async function visit(dir) {
    for (const entry of await readdir(dir, { withFileTypes: true })) {
      if (["node_modules", "snapshot", "testdata", "__snapshots__"].includes(entry.name)) continue
      const full = path.join(dir, entry.name)
      if (entry.isDirectory()) await visit(full)
      else if (extension.test(entry.name) && !/\.(?:test|spec)\./.test(entry.name)) result.set(path.relative(directory, full).split(path.sep).join("/"), await readFile(full, "utf8"))
    }
  }
  await visit(directory)
  return result
}

// 首次引入基线时，从目标版本的源码计算旧问题，防止新增违规混入初始清单。
export function sourcesAtRevision(revision, root = ROOT) {
  const git = (args, options = {}) => execFileSync("git", args, { cwd: root, maxBuffer: 64 * 1024 * 1024, ...options })
  const files = git(["ls-tree", "-r", "--name-only", revision, "--", "frontend/src", "backend/src"], { encoding: "utf8" }).trim().split("\n")
    .filter(file => /^(?:frontend|backend)\/src\//.test(file) && /\.(?:tsx?|rs)$/.test(file) && !/\.(?:test|spec)\./.test(file) && !/(?:^|\/)(?:snapshot|testdata|__snapshots__)(?:\/|$)/.test(file))
  const frontend = new Map(), backend = new Map()
  if (!files.length) return { frontend, backend }
  const objects = git(["cat-file", "--batch"], { input: files.map(file => revision + ":" + file).join("\n") + "\n" })
  let offset = 0
  for (const file of files) {
    const end = objects.indexOf(10, offset)
    const header = objects.subarray(offset, end).toString("utf8")
    const match = /^\S+ blob (\d+)$/.exec(header)
    if (!match) throw Error("无法读取目标版本源码 " + file + " " + header)
    const size = Number(match[1])
    const text = objects.subarray(end + 1, end + 1 + size).toString("utf8")
    offset = end + size + 2
    const [group, relative] = file.split("/src/")
    const target = group === "frontend" ? frontend : backend
    target.set(relative, text)
  }
  return { frontend, backend }
}

export function frontendIssues(file, text) {
  const violations = checkSource(file, text)
  const result = []
  const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true)
  for (const issue of violations) {
    if (issue.rule === "max-file-lines") { result.push({ file, rule: issue.rule, symbol: "file", ceiling: countLines(text) }); continue }
    if (issue.rule.includes("import")) {
      for (const node of source.statements) {
        if (!ts.isImportDeclaration(node) && !ts.isExportDeclaration(node)) continue
        const name = node.moduleSpecifier?.text
        const match = issue.rule === "no-direct-icon-import" ? name === "lucide-react" : /^(?:framer-)?motion(?:\/react)?$/.test(name ?? "")
        if (match) result.push({ file, rule: issue.rule, symbol: name + ":" + [...node.getText(source).matchAll(/[A-Za-z_$][\w$]*/g)].map(match => match[0]).filter(word => !["import", "export", "from", "type"].includes(word)).sort().join(",") })
      }
    } else {
      const counts = new Map()
      function visit(node, owner = "module") {
        const scope = node.name && (ts.isFunctionDeclaration(node) || ts.isVariableDeclaration(node)) ? node.name.getText(source) : owner
        if (ts.isStringLiteralLike(node) || ts.isTemplateHead(node) || ts.isTemplateMiddle(node) || ts.isTemplateTail(node) || ts.isJsxText(node)) {
          for (const match of node.text.matchAll(/#[0-9a-fA-F]{6}\b|#[0-9a-fA-F]{3}\b/g)) {
            const key = scope + ":" + match[0]
            counts.set(key, (counts.get(key) ?? 0) + 1)
          }
        }
        ts.forEachChild(node, child => visit(child, scope))
      }
      visit(source)
      for (const [symbol, ceiling] of counts) result.push({ file, rule: issue.rule, symbol, ceiling })
    }
  }
  return result
}

export const issueKey = issue => [issue.file, issue.rule, issue.symbol].join("|")
export function compareBaseline(actual, baseline) {
  const errors = []
  const expected = new Map(baseline.frontend.map(item => [issueKey(item), item]))
  for (const issue of actual.frontend) {
    const old = expected.get(issueKey(issue))
    if (!old || (issue.ceiling ?? 1) > (old.ceiling ?? 1)) errors.push("新增或恶化 " + issueKey(issue))
    else if ((issue.ceiling ?? 1) < (old.ceiling ?? 1)) errors.push("需要收紧基线 " + issueKey(issue))
    expected.delete(issueKey(issue))
  }
  errors.push(...[...expected.keys()].map(key => "需要删除已修复基线 " + key))
  for (const group of ["frontendCycles", "backendCycles", "ignoredRustTests"]) {
    const current = new Set(actual[group])
    const old = new Set(baseline[group])
    for (const key of current) if (!old.has(key)) errors.push("新增 " + group + " " + key)
    for (const key of old) if (!current.has(key)) errors.push("需要删除已修复基线 " + group + " " + key)
  }
  return errors
}

export function rejectsExpansion(current, previous) {
  const errors = []
  const old = new Map(previous.frontend.map(item => [issueKey(item), item]))
  for (const item of current.frontend) {
    if (!old.has(issueKey(item)) || (item.ceiling ?? 1) > (old.get(issueKey(item)).ceiling ?? 1)) errors.push("禁止扩大基线 " + issueKey(item))
  }
  for (const group of ["frontendCycles", "backendCycles", "ignoredRustTests"]) {
    for (const edge of current[group]) if (!previous[group].includes(edge)) errors.push("禁止扩大基线 " + group + " " + edge)
  }
  return errors
}

export function ignoredTestSymbols(file, text) {
  const symbols = []
  const code = rustCode(text)
  const functions = /((?:#\[[\s\S]*?\]\s*)+)(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)/g
  for (const match of code.matchAll(functions)) {
    if (/#\[\s*ignore\b|#\[\s*cfg_attr\s*\([^\]]*,\s*ignore\b/.test(match[1])) symbols.push(file + "::" + match[2])
  }
  return symbols
}

export async function inspect(frontend, backend) {
  frontend ??= await sourcesAt(path.join(ROOT, "frontend/src"), /\.tsx?$/)
  backend ??= await sourcesAt(path.join(ROOT, "backend/src"), /\.rs$/)
  const configFile = path.join(ROOT, "frontend/tsconfig.json")
  const config = ts.readConfigFile(configFile, ts.sys.readFile)
  if (config.error) throw Error(ts.flattenDiagnosticMessageText(config.error.messageText, "\n"))
  const options = ts.parseJsonConfigFileContent(config.config, ts.sys, path.dirname(configFile)).options
  const aliases = Object.fromEntries(Object.entries(options.paths ?? {}).map(([alias, targets]) => [alias, targets.map(target => path.relative(path.join(ROOT, "frontend/src"), path.resolve(options.baseUrl ?? path.dirname(configFile), target)).split(path.sep).join("/"))]))
  const frontEdges = frontendEdges(frontend, aliases)
  const production = new Map([...frontend].filter(([file]) => /^(?:components|views|hooks|lib|ui|icons|motion|features|theme|i18n)\//.test(file)))
  const issues = [...production].flatMap(([file, text]) => frontendIssues(file, text))
  const strict = issues.filter(issue => ENFORCED_FILES.includes(issue.file) || ENFORCED_DIRS.some(dir => issue.file.startsWith(dir + "/")))
  const ignored = []
  for (const [file, text] of backend) {
    ignored.push(...ignoredTestSymbols(file, text))
  }
  return {
    data: { frontend: issues.sort((a, b) => issueKey(a).localeCompare(issueKey(b))), frontendCycles: cyclicEdges(frontEdges), backendCycles: cyclicEdges(backendEdges(backend)), ignoredRustTests: ignored.sort() },
    strict, frontendEdges: frontEdges, backendEdges: backendEdges(backend),
  }
}

async function main() {
  const { data, strict, frontendEdges, backendEdges } = await inspect()
  let baseline
  try { baseline = JSON.parse(await readFile(path.join(ROOT, BASELINE), "utf8")) } catch (error) { if (error.code !== "ENOENT") throw error }
  if (process.argv.includes("--write-baseline")) {
    if (baseline) {
      const expansion = rejectsExpansion(data, baseline)
      if (expansion.length) throw Error(expansion.join("\n"))
    }
    if (strict.length) throw Error("严格目录出现违规 " + JSON.stringify(strict))
    await writeFile(path.join(ROOT, BASELINE), JSON.stringify(data, null, 2) + "\n")
    baseline = data
  }
  if (!baseline) throw Error("缺少架构基线")
  const errors = [...compareBaseline(data, baseline), ...strict.map(issue => "严格目录违规 " + issueKey(issue))]
  const base = process.env.ARCHITECTURE_BASE_SHA
  if (base) {
    const git = args => execFileSync("git", args, { cwd: ROOT, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] })
    git(["rev-parse", "--verify", base + "^{commit}"])
    const exists = git(["ls-tree", "--name-only", base, "--", BASELINE]).trim()
    if (exists) {
      const previous = JSON.parse(git(["show", base + ":" + BASELINE]))
      errors.push(...rejectsExpansion(baseline, previous))
    } else {
      const sources = sourcesAtRevision(base)
      const previous = await inspect(sources.frontend, sources.backend)
      errors.push(...rejectsExpansion(baseline, previous.data))
    }
  }
  for (const error of errors) console.error(error)
  if (errors.some(error => error.includes("Cycles"))) {
    for (const edge of [...frontendEdges, ...backendEdges]) console.error(edge.from + " -> " + edge.to + " via " + edge.via)
  }
  console.log("架构基线：" + data.frontend.length + " 条存量违规，前端循环边 " + data.frontendCycles.length + "，后端循环边 " + data.backendCycles.length + "，忽略测试 " + data.ignoredRustTests.length)
  if (errors.length) process.exitCode = 1
}
if (process.argv[1] && pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url) await main()
