import { readFile } from 'node:fs/promises'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import { ROOT, sourcesAt } from './check-incremental-architecture.mjs'
import { ts, rustCode } from './architecture-graph.mjs'

export function rustParameters(text, name) {
  const code = rustCode(text)
  const match = new RegExp('\\bfn\\s+' + name + '\\s*\\(').exec(code)
  if (!match) return null
  let end = match.index + match[0].length, depth = 1
  const start = end
  while (end < code.length && depth) {
    if (code[end] === '(') depth++
    if (code[end] === ')') depth--
    end++
  }
  const pieces = []
  let part = '', nesting = 0
  for (const char of code.slice(start, end - 1)) {
    if ('<(['.includes(char)) nesting++
    if ('>)]'.includes(char)) nesting--
    if (char === ',' && nesting === 0) { pieces.push(part); part = '' }
    else part += char
  }
  pieces.push(part)
  return pieces.flatMap(piece => {
    const value = piece.match(/^\s*(?:mut\s+)?(\w+)\s*:\s*([\s\S]+)$/)
    if (!value || /\b(?:State|AppHandle|Window|WebviewWindow)\b/.test(value[2])) return []
    return [{name: value[1].replace(/_([a-z0-9])/g, (_, letter) => letter.toUpperCase()), optional: /^\s*Option\s*</.test(value[2]), type: value[2].trim()}]
  })
}

export function compareParameters(name, args, rust) {
  const errors = []
  for (const arg of args) {
    const parameter = rust.find(value => value.name === arg.name)
    if (!parameter) errors.push(name + ' 多余参数 ' + arg.name)
    else if (!parameter.optional && (arg.optional || arg.nullable)) errors.push(name + ' 必填参数被声明为可空 ' + arg.name)
    else {
      const scalar = parameter.type.replace(/^Option\s*<\s*(.*?)\s*>$/, '$1')
      if (!/^(?:bool|String|[ui]\d+|f\d+)$/.test(scalar)) continue
      const expected = scalar === 'bool' ? 'boolean' : scalar === 'String' ? 'string' : 'number'
      if (arg.primitive !== expected) errors.push(name + ' 参数类型不一致 ' + arg.name)
    }
  }
  for (const parameter of rust) if (!parameter.optional && !args.some(arg => arg.name === parameter.name)) errors.push(name + ' 缺少参数 ' + parameter.name)
  return errors
}

export function hasUntypedProviderTransport(text, file = 'provider.ts') {
  const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true)
  const invokeNames = new Set(['invoke'])
  const namespaces = new Set()
  let directTransport = false
  for (const node of source.statements) {
    if (!ts.isImportDeclaration(node)) continue
    const module = node.moduleSpecifier.text
    if (module === '@tauri-apps/api/core' || /(?:^|\/)transport(?:\.ts)?$/.test(module)) {
      directTransport = true
    }
    const bindings = node.importClause?.namedBindings
    if (bindings && ts.isNamespaceImport(bindings)) namespaces.add(bindings.name.text)
    if (bindings && ts.isNamedImports(bindings)) {
      for (const item of bindings.elements) {
        if ((item.propertyName?.text ?? item.name.text) === 'invoke') invokeNames.add(item.name.text)
      }
    }
  }
  function callsUntyped(node) {
    if (ts.isCallExpression(node)) {
      const callee = node.expression
      if (ts.isIdentifier(callee) && invokeNames.has(callee.text)) return true
      if (ts.isPropertyAccessExpression(callee) && ts.isIdentifier(callee.expression) && namespaces.has(callee.expression.text) && callee.name.text === 'invoke') return true
      if (ts.isElementAccessExpression(callee) && ts.isIdentifier(callee.expression) && namespaces.has(callee.expression.text) && ts.isStringLiteral(callee.argumentExpression) && callee.argumentExpression.text === 'invoke') return true
    }
    return ts.forEachChild(node, callsUntyped) ?? false
  }
  return directTransport || callsUntyped(source)
}

export async function checkContracts() {
  const configPath = path.join(ROOT, 'frontend/tsconfig.json')
  const config = ts.readConfigFile(configPath, ts.sys.readFile)
  if (config.error) throw Error(ts.flattenDiagnosticMessageText(config.error.messageText, "\n"))
  const parsed = ts.parseJsonConfigFileContent(config.config, ts.sys, path.dirname(configPath))
  const program = ts.createProgram(parsed.fileNames, parsed.options)
  const checker = program.getTypeChecker()
  const source = program.getSourceFile(path.join(ROOT, 'frontend/src/lib/providerContracts.ts'))
  const declaration = source.statements.find(node => ts.isInterfaceDeclaration(node) && node.name.text === 'CommandMap')
  const commands = checker.getPropertiesOfType(checker.getTypeAtLocation(declaration))
  const rustFiles = await sourcesAt(path.join(ROOT, 'backend/src/commands'), /\.rs$/)
  const registry = rustCode(await readFile(path.join(ROOT, 'backend/src/commands/mod.rs'), 'utf8'))
  const handler = registry.match(/generate_handler!\[([\s\S]*?)\]/)?.[1] ?? ''
  const errors = []
  for (const command of commands) {
    const name = command.name
    if (!new RegExp('::' + name + '\\b').test(handler)) errors.push('未注册命令 ' + name)
    const signatures = [...rustFiles.values()].map(text => rustParameters(text, name)).filter(Boolean)
    if (signatures.length !== 1) { errors.push('命令定义不唯一 ' + name); continue }
    const commandType = checker.getTypeOfSymbolAtLocation(command, declaration)
    const argType = checker.getTypeOfSymbolAtLocation(commandType.getProperty('args'), declaration)
    const args = checker.getPropertiesOfType(argType).map(symbol => {
      const type = checker.getTypeOfSymbolAtLocation(symbol, declaration)
      const parts = type.isUnion() ? type.types : [type]
      const base = parts.filter(part => !(part.flags & (ts.TypeFlags.Null | ts.TypeFlags.Undefined)))
      const primitive = base.every(part => part.flags & ts.TypeFlags.StringLike) ? 'string' : base.every(part => part.flags & ts.TypeFlags.NumberLike) ? 'number' : base.every(part => part.flags & ts.TypeFlags.BooleanLike) ? 'boolean' : 'object'
      return {name: symbol.name, optional: !!(symbol.flags & ts.SymbolFlags.Optional), nullable: parts.some(part => part.flags & ts.TypeFlags.Null), primitive}
    })
    errors.push(...compareParameters(name, args, signatures[0]))
  }
  const covered = new Set(commands.map(command => command.name))
  for (const file of ["providers.rs", "quotas.rs", "browser_auth.rs"]) {
    const code = rustCode(rustFiles.get(file) ?? "")
    for (const match of code.matchAll(/#\[tauri::command(?:[^\]]*)\]\s*(?:(?:pub(?:\([^)]*\))?|async)\s+)*fn\s+(\w+)/g)) {
      if (!covered.has(match[1])) errors.push("供应商命令缺少类型契约 " + match[1])
    }
  }
  const frontend = await sourcesAt(path.join(ROOT, 'frontend/src'), /\.tsx?$/)
  for (const [file, text] of frontend) {
    const providerFile = file.startsWith('components/providers/')
      || /^lib\/(?:provider[^/]*|connectionIdentity)\.ts$/.test(file)
      || /^hooks\/use(?:BrowserAuthorization|Connections|Quota)\.ts$/.test(file)
    if (providerFile && hasUntypedProviderTransport(text, file)) {
      errors.push('供应商代码必须经类型化命令接口 ' + file)
    }
  }
  const samples = JSON.parse(await readFile(path.join(ROOT, 'scripts/dev/fixtures/provider-dtos.json'), 'utf8'))
  const fixture = path.join(ROOT, 'frontend/src/lib/__provider_contract_samples__.ts')
  const content = 'import type {QuotaStateDto, ObservedQuotaDto, BalanceStateDto, ConnectionDto, CommandMap} from "./providerContracts.ts"\n' +
    'const quota: QuotaStateDto = ' + JSON.stringify(samples.quota) + '\n' +
    'const observed: ObservedQuotaDto = ' + JSON.stringify(samples.observed) + '\n' +
    'const balance: BalanceStateDto = ' + JSON.stringify(samples.balance) + '\n' +
    'const status: CommandMap["browser_authorization_status"]["result"] = ' + JSON.stringify(samples.status) + '\n' +
    'const connection: ConnectionDto = ' + JSON.stringify(samples.connection) + '\n' +
    'const input: CommandMap["add_connection"]["args"]["input"] = ' + JSON.stringify(samples.newConnection) + '\n' +
    'import {invokeCommand} from "./invokeCommand.ts"\n' +
    'const models: Promise<string[]> = invokeCommand("gateway_refresh_models", {connectionId: "fixture"})\n' +
    '// @ts-expect-error invalid command\ninvokeCommand("unknown_provider_command")\n' +
    '// @ts-expect-error missing required argument\ninvokeCommand("connection_quota")\n' +
    '// @ts-expect-error invalid argument type\ninvokeCommand("remove_connection", {id: 123})\n' +
    '// @ts-expect-error invalid argument name\ninvokeCommand("gateway_refresh_models", {connection_id: "fixture"})\n' +
    'export {quota, observed, balance, status, connection, input, models}\n'
  const host = ts.createCompilerHost(parsed.options)
  const isFixture = file => path.resolve(file).toLowerCase() === path.resolve(fixture).toLowerCase()
  const originalRead = host.readFile, originalExists = host.fileExists
  host.readFile = file => isFixture(file) ? content : originalRead(file)
  host.fileExists = file => isFixture(file) || originalExists(file)
  const originalSourceFile = host.getSourceFile
  host.getSourceFile = (file, version, onError, shouldCreate) => isFixture(file) ? ts.createSourceFile(file, content, version, true) : originalSourceFile(file, version, onError, shouldCreate)
  const samplesProgram = ts.createProgram([fixture], {...parsed.options, noEmit: true, composite: false}, host)
  for (const diagnostic of ts.getPreEmitDiagnostics(samplesProgram)) errors.push(ts.flattenDiagnosticMessageText(diagnostic.messageText, '\n'))
  return {errors, count: commands.length}
}
if (process.argv[1] && pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url) {
  const {errors, count} = await checkContracts()
  for (const error of errors) console.error(error)
  console.log('供应商命令契约 ' + count + '，错误 ' + errors.length)
  if (errors.length) process.exitCode = 1
}
