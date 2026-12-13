import { createRequire } from "node:module"
import path from "node:path"
import { findCycles } from "./check-backend-architecture.mjs"
const require = createRequire(new URL("../../frontend/package.json", import.meta.url))
export const ts = require("typescript")

export function runtimeImports(text, file = "source.tsx") {
  const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true)
  const imports = []
  function visit(node) {
    if (ts.isImportDeclaration(node)) {
      const clause = node.importClause
      const bindings = clause?.namedBindings
      const onlyTypes = clause?.isTypeOnly || (bindings && ts.isNamedImports(bindings) && bindings.elements.length > 0 && !clause.name && bindings.elements.every(item => item.isTypeOnly))
      if (!onlyTypes) imports.push(node.moduleSpecifier.text)
    } else if (ts.isExportDeclaration(node) && node.moduleSpecifier && !node.isTypeOnly) {
      if (!node.exportClause || !ts.isNamedExports(node.exportClause) || node.exportClause.elements.some(item => !item.isTypeOnly)) imports.push(node.moduleSpecifier.text)
    } else if (ts.isCallExpression(node) && node.expression.kind === ts.SyntaxKind.ImportKeyword && ts.isStringLiteral(node.arguments[0])) {
      imports.push(node.arguments[0].text)
    }
    ts.forEachChild(node, visit)
  }
  visit(source)
  return imports
}

export function frontendEdges(sources, aliases = {"@/*": ["*"]}) {
  const edges = []
  for (const [file, text] of sources) {
    for (const specifier of runtimeImports(text, file)) {
      let base = specifier.startsWith(".") ? path.posix.join(path.posix.dirname(file), specifier) : null
      if (base === null) {
        for (const [pattern, targets] of Object.entries(aliases)) {
          const [prefix, suffix = ""] = pattern.split("*")
          if (pattern.includes("*") ? specifier.startsWith(prefix) && specifier.endsWith(suffix) : specifier === pattern) {
            const captured = pattern.includes("*") ? specifier.slice(prefix.length, specifier.length - suffix.length) : ""
            for (const target of targets) {
              const resolved = target.replace("*", captured)
              const normalized = resolved.replace(/\.jsx?$/, "")
              if ([resolved, normalized + ".ts", normalized + ".tsx", resolved + "/index.ts", resolved + "/index.tsx"].some(file => sources.has(file))) { base = resolved; break }
            }
          }
          if (base !== null) break
        }
      }
      if (base === null) continue
      const normalized = base.replace(/\.jsx?$/, "")
      const target = [base, normalized + ".ts", normalized + ".tsx", base + "/index.ts", base + "/index.tsx"].find(item => sources.has(item))
      if (target) edges.push({ from: file, to: target, via: specifier })
    }
  }
  return edges
}

// 保留换行，剥离嵌套注释、普通字符串与带任意 # 的 Rust 原始字符串。
export function rustCode(text) {
  let out = "", i = 0
  const blank = value => value.replace(/[^\n]/g, " ")
  while (i < text.length) {
    if (text.startsWith("//", i)) {
      const end = text.indexOf("\n", i)
      const stop = end < 0 ? text.length : end
      out += blank(text.slice(i, stop)); i = stop
    } else if (text.startsWith("/*", i)) {
      let depth = 1, end = i + 2
      while (end < text.length && depth) {
        if (text.startsWith("/*", end)) { depth++; end += 2 }
        else if (text.startsWith("*/", end)) { depth--; end += 2 }
        else end++
      }
      out += blank(text.slice(i, end)); i = end
    } else {
      const character = text.slice(i).match(/^'(?:\\(?:u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^'\\\r\n])'/u)
      if (character) { out += blank(character[0]); i += character[0].length; continue }
      const raw = text.slice(i).match(/^(?:b?r)(#*)"/)
      if (raw) {
        const end = text.indexOf('"' + raw[1], i + raw[0].length)
        const stop = end < 0 ? text.length : end + 1 + raw[1].length
        out += blank(text.slice(i, stop)); i = stop
      } else if (text[i] === '"') {
        let end = i + 1
        while (end < text.length) {
          if (text[end] === "\\") end += 2
          else if (text[end++] === '"') break
        }
        out += blank(text.slice(i, end)); i = end
      } else { out += text[i]; i++ }
    }
  }
  return out
}

export function expandUse(expression, prefix = []) {
  const tokens = expression.match(/[A-Za-z_][A-Za-z_0-9]*|::|[{},*]/g) ?? []
  let at = 0
  function entries(base, grouped) {
    const paths = []
    while (at < tokens.length && tokens[at] !== "}") {
      let parts = [...base]
      let alias
      while (at < tokens.length && ![",", "}", "{"].includes(tokens[at])) {
        const token = tokens[at++]
        if (token === "as") { alias = tokens[at++]; break }
        if (token !== "::") parts.push(token)
      }
      if (tokens[at] === "{") { at++; paths.push(...entries(parts, true)) }
      else if (parts.length) { if (alias) parts.alias = alias; paths.push(parts) }
      if (tokens[at] === ",") at++
      else if (tokens[at] !== "}" && at < tokens.length) at++
    }
    if (grouped && tokens[at] === "}") at++
    return paths
  }
  return entries(prefix, false)
}

// test=false，其余 cfg 未知。只有确定仅测试构建生效的项从生产图排除。
function cfgValue(expression) {
  const tokens = expression.match(/\w+|[(),]/g) ?? []
  let at = 0
  function value() {
    const name = tokens[at++]
    if (tokens[at] !== "(") return name === "test" ? false : null
    at++
    const values = []
    while (at < tokens.length && tokens[at] !== ")") {
      values.push(value())
      if (tokens[at] === ",") at++
    }
    at++
    if (name === "not") return values[0] === null ? null : !values[0]
    if (name === "all") return values.includes(false) ? false : values.every(v => v === true) ? true : null
    if (name === "any") return values.includes(true) ? true : values.every(v => v === false) ? false : null
    return null
  }
  return value()
}

export function rustProduction(text) {
  let code = rustCode(text)
  const pattern = /#\[\s*(?:cfg\s*\(([^\]]*)\)|(?:tokio::)?test(?:\([^\]]*\))?)\s*\]/g
  const excluded = [...code.matchAll(pattern)].filter(match => match[1] === undefined || cfgValue(match[1]) === false)
  const ranges = excluded.map(match => {
    let start = match.index + match[0].length
    while (/\s/.test(code[start] ?? "") && start < code.length) start++
    while (code.startsWith("#[", start)) { start = code.indexOf("]", start) + 1; while (/\s/.test(code[start] ?? "") && start < code.length) start++ }
    let end = start, depth = 0
    for (; end < code.length; end++) {
      if (code[end] === "{") depth++
      if (code[end] === "}" && --depth === 0) { end++; break }
      if (code[end] === ";" && depth === 0) { end++; break }
    }
    return {start: match.index, end}
  })
  for (const {start, end} of ranges.reverse()) {
    code = code.slice(0, start) + code.slice(start, end).replace(/[^\n]/g, " ") + code.slice(end)
  }
  return code
}

export function rustReferences(text, module) {
  const code = rustProduction(text)
  const references = []
  const scopes = []
  const stack = []
  for (const match of code.matchAll(/\bmod\s+(\w+)\s*\{|[{}]/g)) {
    if (match[0] === "}") { const scope = stack.pop(); if (scope?.name) scope.end = match.index }
    else { const scope = {name: match[1], start: match.index, end: code.length}; stack.push(scope); if (scope.name) scopes.push(scope) }
  }
  const normalize = (parts, position) => {
    const base = [...module, ...scopes.filter(scope => scope.start < position && position < scope.end).map(scope => scope.name)]
    if (parts[0] === "crate") return parts.slice(1)
    if (parts[0] === "self") return [...base, ...parts.slice(1)]
    const relative = parts[0] === "super"
    while (parts[0] === "super") { base.pop(); parts.shift() }
    return relative ? [...base, ...parts] : parts
  }
  for (const match of code.matchAll(/\buse\s+([^;]+);/g)) {
    for (const parts of expandUse(match[1])) references.push(normalize([...parts], match.index))
  }
  for (const match of code.matchAll(/\b(crate|self|super)(?:::[A-Za-z_][A-Za-z_0-9]*)+/g)) references.push(normalize(match[0].split("::"), match.index))
  return [...new Map(references.map(parts => [parts.join("::"), parts])).values()]
}

export function backendEdges(sources) {
  const domains = new Set([...sources.keys()].filter(file => file.includes("/")).map(file => file.split("/")[0]))
  const exports = new Map()
  const root = rustProduction(sources.get("lib.rs") ?? "")
  for (const match of root.matchAll(/pub(?:\([^)]*\))?\s+use\s+([^;]+);/g)) {
    for (const parts of expandUse(match[1])) {
      const normalized = parts[0] === "crate" ? parts.slice(1) : parts
      exports.set(parts.alias ?? normalized.at(-1), normalized[0])
    }
  }
  for (const match of root.matchAll(/pub(?:\([^)]*\))?\s+use\s+([^;{}]+?)\s+as\s+(\w+)\s*;/g)) {
    const parts = match[1].replace(/^crate::/, "").split("::")
    exports.set(match[2], parts[0])
  }
  const edges = []
  for (const [file, text] of sources) {
    if (/(^|\/)(?:tests(?:_[^/]*)?|[^/]*_tests)\.rs$|\/tests\//.test(file)) continue
    const from = file.split("/")[0]
    if (!domains.has(from)) continue
    const module = file.replace(/\.rs$/, "").split("/")
    if (module.at(-1) === "mod") module.pop()
    for (const parts of rustReferences(text, module)) {
      const to = domains.has(parts[0]) ? parts[0] : exports.get(parts[0])
      if (to && to !== from) edges.push({ from, to, via: file + " -> crate::" + parts.join("::") })
    }
  }
  return edges
}

export function cyclicEdges(edges) {
  const adjacency = new Map()
  for (const edge of edges) {
    if (!adjacency.has(edge.from)) adjacency.set(edge.from, new Set())
    if (!adjacency.has(edge.to)) adjacency.set(edge.to, new Set())
    adjacency.get(edge.from).add(edge.to)
  }
  const groups = findCycles(adjacency)
  return [...new Set(edges.filter(edge => groups.some(group => group.includes(edge.from) && group.includes(edge.to))).map(edge => edge.from + " -> " + edge.to))].sort()
}
