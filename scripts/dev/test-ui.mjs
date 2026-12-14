import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { chromium } from 'playwright'
const require = createRequire(new URL('../../frontend/package.json', import.meta.url))
const { createServer } = await import(pathToFileURL(require.resolve('vite')).href)
const frontend = fileURLToPath(new URL('../../frontend/', import.meta.url))
let server, browser, page
const errors = []
try {
  const fixture = await readFile(new URL('../acceptance/quality.fixture.mjs', import.meta.url), 'utf8')
  const fixtureId = '/__quality_fixture.mjs'
  const resolvedFixtureId = '\0quality-fixture.mjs'
  server = await createServer({
    root: frontend,
    configFile: frontend + 'vite.config.ts',
    ...(process.env.JOLU_UI_TEST_CACHE_DIR ? {cacheDir: process.env.JOLU_UI_TEST_CACHE_DIR} : {}),
    optimizeDeps: {include: ['react', 'react-dom/client']},
    plugins: [{
      name: 'jolu-quality-fixture',
      resolveId(id) {
        if (id === fixtureId) return resolvedFixtureId
      },
      load(id) {
        if (id === resolvedFixtureId) return fixture
      },
    }],
    server: {host: '127.0.0.1', port: 0, open: false, hmr: false},
  })
  await server.listen()
  const address = server.httpServer.address()
  const base = 'http://127.0.0.1:' + address.port
  browser = await chromium.launch({headless: true})
  page = await browser.newPage({viewport: {width: 1440, height: 1100}, locale: 'zh-CN', reducedMotion: 'reduce'})
  page.on('pageerror', error => errors.push(error.message))
  await page.addInitScript(() => {
    let nextCbId = 1
    const callbacks = new Map()
    const eventListeners = new Map()
    window.__joluEmitEvent = (event, payload) => {
      const ids = eventListeners.get(event) ?? []
      for (const id of ids) {
        const cb = callbacks.get(id)
        if (typeof cb === 'function') cb({ event, id, payload })
      }
    }
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
      unregisterListener: (event, id) => {
        const ids = eventListeners.get(event)
        if (ids) eventListeners.set(event, ids.filter(x => x !== id))
      },
    }
    window.__TAURI_INTERNALS__ = {
      metadata: {
        currentWindow: { label: 'main' },
        currentWebview: { windowLabel: 'main', label: 'main' },
      },
      invoke: async (command, args) => {
        if (command === 'plugin:event|listen') {
          const list = eventListeners.get(args.event) ?? []
          list.push(args.handler)
          eventListeners.set(args.event, list)
          return args.handler
        }
        if (command === 'plugin:event|unlisten') {
          const list = eventListeners.get(args.event)
          if (list) eventListeners.set(args.event, list.filter(x => x !== args.eventId))
          return null
        }
        if (command.startsWith('plugin:event|')) return 1
        if (command === 'plugin:window|scale_factor') return 1
        if (command.startsWith('plugin:window|')) return { x: 0, y: 0 }
        if (typeof window.__joluMockInvoke === 'function') {
          return window.__joluMockInvoke(command, args)
        }
        throw new Error('unexpected native command ' + command)
      },
      transformCallback: fn => {
        const id = nextCbId++
        callbacks.set(id, fn)
        return id
      },
      unregisterCallback: id => {
        callbacks.delete(id)
      },
    }
  })
  await page.route('**/__quality', route => route.fulfill({contentType: 'text/html', body: '<div id="root"></div><script type="module">import RefreshRuntime from "/@react-refresh"; RefreshRuntime.injectIntoGlobalHook(window); window.$RefreshReg$=()=>{}; window.$RefreshSig$=()=>type=>type; window.__vite_plugin_react_preamble_installed__=true; await import("/__quality_fixture.mjs");</script>'}))
  await page.goto(base + '/__quality')
  await page.waitForFunction(() => !!window.fixture)
  const call = (method, ...args) => page.evaluate(([method, args]) => window.fixture[method](...args), [method, args])
  const count = n => page.waitForFunction(n => window.fixture.count() === n, n)
  const state = expected => page.waitForFunction(expected => Object.entries(expected).every(([key, value]) => window.fixture.state()[key] === value), expected)
  const flushEffects = () => page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))))
  const settle = async (method, ...args) => { await call(method, ...args); await flushEffects() }

  await call('showQuery', 'A'); await count(1)
  await call('showQuery', 'B'); await count(2)
  await settle('resolve', 1, 'B value'); await settle('reject', 0, 'late A error')
  await state({data: 'B value', error: null, loading: false})
  await call('showQuery', 'C'); await count(3); await state({data: null})
  await call('showQuery', 'D'); await count(4)
  await settle('resolve', 3, 'D value'); await settle('resolve', 2, 'late C value')
  await state({data: 'D value', error: null})
  await call('refresh'); await count(5); await state({data: 'D value', refreshing: true})
  await call('refresh'); await settle('resolve', 4, 'D refreshed'); await count(6)
  await settle('resolve', 5, 'D final'); await state({data: 'D final', refreshing: false})
  await call('showQuery', 'p1', 'account1/platform1/search1'); await count(7)
  await settle('resolve', 6, 'page one'); await state({data: 'page one'})
  await call('showQuery', 'p2', 'account1/platform1/search1'); await count(8)
  await state({data: 'page one', isPlaceholderData: true})
  await settle('reject', 7, 'page two failed'); await state({data: 'page one', error: 'page two failed', isPlaceholderData: true})
  await call('showQuery', 'other', 'account2/platform1/search1'); await count(9)
  await state({data: null, error: null, isPlaceholderData: false})
  await call('showQuery', 'other', 'account2/platform1/search1', false)
  await state({data: null, loading: false}); await flushEffects()
  await settle('resolve', 8, 'disabled late'); await state({data: null, loading: false})
  await call('showQuery', 'platform-other', 'account2/platform2/search1'); await count(10)
  await state({data: null, error: null, isPlaceholderData: false})
  await settle('resolve', 9, 'platform two'); await state({data: 'platform two'})
  await call('seed', 'cached', 'cached value'); await call('showQuery', 'cached'); await count(11)
  await state({data: 'cached value'})
  await call('unmount'); await page.waitForFunction(() => !document.getElementById('query-state')); await flushEffects()
  await settle('reject', 10, 'unmounted late')
  console.log('PASS 查询隔离、缓存、分页占位、补刷新、禁用和卸载')

  await call('showAccounts')
  await page.getByText('合成账号 alpha', {exact: true}).first().waitFor()
  await page.getByText('合成账号 beta', {exact: true}).first().waitFor()
  await page.getByText('合成 Pro', {exact: true}).first().waitFor()
  await page.getByRole('button', {name: '全部供应商', exact: true}).click()
  await page.getByRole('menuitem', {name: /^Claude Code ·/}).click()
  await page.getByText('合成账号 alpha', {exact: true}).first().waitFor()
  assert.equal(await page.getByText('合成账号 beta', {exact: true}).count(), 0)
  await page.getByRole('button', {name: 'Claude Code', exact: true}).click()
  await page.getByRole('menuitem', {name: /^全部供应商 ·/}).click()
  await page.getByText('合成账号 beta', {exact: true}).first().waitFor()
  const accountTypes = page.getByRole('group', {name: '账号类型', exact: true})
  await accountTypes.getByRole('button', {name: '第三方 API Key', exact: true}).click()
  assert.equal(await page.getByText('合成账号 alpha', {exact: true}).count(), 0)
  assert.equal(await page.getByText('合成账号 beta', {exact: true}).count(), 0)
  await accountTypes.getByRole('button', {name: '全部类型', exact: true}).click()
  await page.getByText('合成账号 alpha', {exact: true}).first().waitFor()
  const search = page.getByPlaceholder(/搜索/)
  await search.fill('alpha')
  await page.waitForFunction(() => !document.body.textContent.includes('合成账号 beta'))
  await search.fill('')
  await page.getByRole('button', {name: '批量管理', exact: true}).click()
  await page.getByRole('checkbox', {name: /alpha/}).locator('..').click()
  assert.equal(await page.getByRole('checkbox', {name: /alpha/}).isChecked(), true)
  await search.fill('beta')
  await page.getByRole('checkbox', {name: /beta/}).waitFor()
  assert.equal(await page.getByRole('checkbox', {checked: true}).count(), 0)
  await page.getByRole('button', {name: '取消选择', exact: true}).click()
  await search.fill('alpha')
  await page.getByRole('button', {name: /翻转.*alpha/}).click()
  await page.getByRole('button', {name: '编辑连接', exact: true}).click()
  await page.getByRole('dialog').getByRole('textbox').first().fill('合成账号 renamed')
  await page.getByRole('dialog').getByRole('button', {name: /保存/}).click()
  await search.fill('renamed')
  await page.getByText('合成账号 renamed', {exact: true}).first().waitFor()
  await page.getByRole('button', {name: '删除账号', exact: true}).click()
  await page.getByRole('dialog').getByRole('button', {name: /删除/}).click()
  await page.waitForFunction(() => window.fixture.actions().some(action => action[0] === 'remove' && action[1] === 'alpha'))
  assert.deepEqual(errors, [])
  console.log('PASS 账号筛选、选择裁剪、额度、编辑与删除')

  // Helper builders for R3-R7 Direct-Connect & E-01 UI scenarios
  const makeWiring = (agent, overrides = {}) => ({
    agent,
    wired: false,
    config_path: `~/.${agent}/config.json`,
    notice: null,
    reason: null,
    state: 'idle',
    drift: null,
    codex_mode: null,
    current_model: null,
    current_resolved: null,
    supports_direct: true,
    wiring_mode: null,
    direct_connection_id: null,
    direct_connection_name: null,
    direct_kind: null,
    is_relay_wired: false,
    is_direct_wired: false,
    ...overrides,
  })
  const makeDiscovery = (agent, name, state = 'installed') => ({
    agent,
    name,
    installed: state !== 'not_found',
    state,
    evidence: state === 'installed' ? 'bin' : state === 'cli_missing' ? 'config_file' : null,
    cli_found: state === 'installed',
    cli_path: state === 'installed' ? `/usr/bin/${agent}` : null,
  })
  const makeCandidate = (id, name, platform, overrides = {}) => ({
    connection_id: id,
    name,
    platform,
    kind: 'api',
    protocol: platform === 'claude' ? 'anthropic' : platform === 'gemini' ? 'gemini' : 'openai',
    base_url: null,
    masked: 'sk-***1234',
    default_model: null,
    models: [],
    compatible: true,
    reason: null,
    ...overrides,
  })

  // 1. R3: installed CLI without existing config file is unblocked in DirectSwitchStage; not_found stays blocked
  await call('configureDirectMock', {
    candidatesByAgent: {
      kimi: [makeCandidate('conn-kimi', 'Kimi API', 'custom', { models: ['kimi-k2'] })],
      codex: [makeCandidate('conn-codex', 'Codex API', 'codex', { models: ['gpt-5'] })],
    },
  })
  await call('resetInvokeLog')
  await call('showDirectStage', {
    activeAgent: 'kimi',
    wiring: [
      makeWiring('kimi', { reason: '尚未安装或未生成配置文件', config_path: '~/.kimi/config.toml' }),
      makeWiring('codex', { reason: '尚未安装或未生成配置文件', config_path: '~/.codex/config.toml' }),
    ],
    discovery: [
      makeDiscovery('kimi', 'Kimi CLI', 'installed'),
      makeDiscovery('codex', 'Codex', 'not_found'),
    ],
  })
  const kimiCard = page.locator('[data-direct-card="conn-kimi"]')
  await kimiCard.waitFor()
  assert.equal(await page.getByText(/未在本机检测到/).count(), 0)
  assert.equal(await kimiCard.getByRole('button', { name: '启用', exact: true }).isEnabled(), true)
  assert.equal(await page.getByRole('tab', { name: 'Codex (CLI)', exact: true }).count(), 0)
  await page.getByRole('button', { name: '管理 Dock 显示的 Agent', exact: true }).click()
  await page.getByRole('switch', { name: '显示未安装工具', exact: true }).click()
  await page.getByRole('tab', { name: 'Codex (CLI)', exact: true }).click()
  const codexCard = page.locator('[data-direct-card="conn-codex"]')
  await codexCard.waitFor()
  await page.getByText(/未在本机检测到 Codex/).waitFor()
  assert.equal(await codexCard.getByRole('button', { name: '启用', exact: true }).isDisabled(), true)
  console.log('PASS R3 已安装 CLI 无配置文件可启用直连，默认隐藏未安装工具，开启显示后 not_found 保持禁用')

  // 2. R4: DirectSwitchStage on openclaw pre-enable model dropdown (omits 工具默认模型) & empty models inline input
  await call('configureDirectMock', {
    candidatesByAgent: {
      openclaw: [
        makeCandidate('conn-oc-models', 'OpenClaw Pool', 'custom', { models: ['gpt-5', 'gpt-5-mini'] }),
        makeCandidate('conn-oc-empty', 'OpenClaw Custom', 'custom', { models: [] }),
      ],
    },
  })
  await call('resetInvokeLog')
  await call('showDirectStage', {
    activeAgent: 'openclaw',
    wiring: [makeWiring('openclaw', { config_path: '~/.openclaw/openclaw.json' })],
    discovery: [makeDiscovery('openclaw', 'OpenClaw', 'installed')],
  })
  const ocModelsCard = page.locator('[data-direct-card="conn-oc-models"]')
  await ocModelsCard.waitFor()
  await ocModelsCard.getByRole('button', { name: '默认模型（可选）' }).click()
  await page.getByRole('menuitem', { name: 'gpt-5-mini', exact: true }).waitFor()
  assert.equal(await page.getByRole('menuitem', { name: '工具默认模型' }).count(), 0)
  await page.getByRole('menuitem', { name: 'gpt-5-mini', exact: true }).click()
  await ocModelsCard.getByRole('button', { name: '启用', exact: true }).click()
  await page.waitForFunction(() => window.fixture.invokeLog().some(c => c.command === 'agent_wiring_set_direct' && c.args?.connectionId === 'conn-oc-models'))
  const ocModelCall = (await call('invokeLog')).find(c => c.command === 'agent_wiring_set_direct' && c.args?.connectionId === 'conn-oc-models')
  assert.equal(ocModelCall.args.agent, 'openclaw')
  assert.equal(ocModelCall.args.model, 'gpt-5-mini')

  const ocEmptyCard = page.locator('[data-direct-card="conn-oc-empty"]')
  await ocEmptyCard.waitFor()
  const ocEmptyInput = ocEmptyCard.getByPlaceholder('输入模型 ID（必填）')
  await ocEmptyInput.waitFor()
  assert.equal(await ocEmptyCard.getByRole('button', { name: '启用', exact: true }).isDisabled(), true)
  await ocEmptyInput.fill('kimi-k2')
  assert.equal(await ocEmptyCard.getByRole('button', { name: '启用', exact: true }).isEnabled(), true)
  await call('resetInvokeLog')
  await ocEmptyCard.getByRole('button', { name: '启用', exact: true }).click()
  await page.waitForFunction(() => window.fixture.invokeLog().some(c => c.command === 'agent_wiring_set_direct' && c.args?.connectionId === 'conn-oc-empty'))
  const ocEmptyCall = (await call('invokeLog')).find(c => c.command === 'agent_wiring_set_direct' && c.args?.connectionId === 'conn-oc-empty')
  assert.equal(ocEmptyCall.args.agent, 'openclaw')
  assert.equal(ocEmptyCall.args.model, 'kimi-k2')
  console.log('PASS R4 OpenClaw 启用前模型下拉（无默认空项）与手填校验')

  // 3. R5: AgentDirectory separates direct-wired count from relay count & sections
  await call('showAgentList', {
    wiring: [
      makeWiring('claude-code', { wired: true, state: 'wired', wiring_mode: 'relay', is_relay_wired: true, is_direct_wired: false, current_model: 'sonnet' }),
      makeWiring('codex', { wired: true, state: 'wired', wiring_mode: 'direct', is_relay_wired: false, is_direct_wired: true, direct_connection_id: 'conn-codex', direct_connection_name: 'My OpenAI', direct_kind: 'api' }),
      makeWiring('gemini', { wired: false, state: 'idle' }),
      makeWiring('kimi', { wired: false, state: 'idle' }),
    ],
    discovery: [
      makeDiscovery('claude-code', 'Claude Code', 'installed'),
      makeDiscovery('codex', 'Codex', 'installed'),
      makeDiscovery('gemini', 'Gemini CLI', 'installed'),
      makeDiscovery('kimi', 'Kimi CLI', 'installed'),
    ],
  })
  await page.getByText(/^另有 1 个在直连/).waitFor()
  const overviewCountText = await page.locator('span', { hasText: /^已接入/ }).filter({ hasText: /\/ 4/ }).first().innerText()
  assert.match(overviewCountText.replace(/\s+/g, ' '), /已接入\s*1\s*\/\s*4/)
  const relaySection = page.locator('section[aria-label="已接入工具"]')
  await relaySection.getByText('Claude Code', { exact: true }).waitFor()
  assert.equal(await relaySection.getByText('Codex', { exact: true }).count(), 0)
  const directSection = page.locator('section[aria-label="当前直连中"]')
  await directSection.getByText('Codex', { exact: true }).waitFor()
  assert.equal(await page.getByRole('switch', { name: '切换 Codex 到模型路由', exact: true }).getAttribute('aria-checked'), 'false')
  await page.getByRole('button', { name: '已接入 1', exact: true }).click()
  await page.getByText('Claude Code', { exact: true }).waitFor()
  assert.equal(await page.getByText('Codex', { exact: true }).count(), 0)
  assert.equal(await page.getByText('Gemini CLI', { exact: true }).count(), 0)

  await call('showAgentList', {
    wiring: [
      makeWiring('codex', { wired: true, state: 'wired', wiring_mode: 'direct', is_relay_wired: false, is_direct_wired: true, direct_connection_id: 'conn-codex', direct_connection_name: 'My OpenAI', direct_kind: 'api' }),
      makeWiring('gemini', { wired: false, state: 'idle' }),
      makeWiring('kimi', { wired: false, state: 'idle' }),
    ],
    discovery: [
      makeDiscovery('codex', 'Codex', 'installed'),
      makeDiscovery('gemini', 'Gemini CLI', 'installed'),
      makeDiscovery('kimi', 'Kimi CLI', 'installed'),
    ],
  })
  await page.getByRole('button', { name: '已接入 0', exact: true }).click()
  await page.getByText('还没有接入模型路由的工具', { exact: true }).waitFor()
  console.log('PASS R5 路由接入页不重复计数直连工具、独立分区且筛选互斥')

  // 4. R6: Gemini preflight confirmation in DirectSwitchStage and DirectConnectDialog
  const geminiPreflight = ['将写入 ~/.gemini/.env 并把 ~/.gemini/settings.json 的 security.auth.selectedType 切换为 gemini-api-key。']
  await call('configureDirectMock', {
    candidatesByAgent: {
      gemini: [makeCandidate('conn-gem', 'Gemini Official API', 'gemini', { models: ['gemini-2.5-pro'] })],
    },
    preflightByAgent: { gemini: geminiPreflight },
  })
  await call('resetInvokeLog')
  await call('showDirectStage', {
    activeAgent: 'gemini',
    wiring: [makeWiring('gemini', { config_path: '~/.gemini/.env' })],
    discovery: [makeDiscovery('gemini', 'Gemini CLI', 'installed')],
  })
  const gemCard = page.locator('[data-direct-card="conn-gem"]')
  await gemCard.waitFor()
  await gemCard.getByRole('button', { name: '启用', exact: true }).click()
  await page.waitForFunction(() => window.fixture.invokeLog().some(c => c.command === 'gateway_wiring_preflight' && c.args?.agent === 'gemini'))
  const stageDialog = page.getByRole('dialog')
  await stageDialog.getByText('接入 Gemini CLI 前请确认', { exact: true }).waitFor()
  await stageDialog.getByText(/~\/\.gemini\/\.env/).waitFor()
  await stageDialog.getByText(/security\.auth\.selectedType/).waitFor()
  assert.equal((await call('invokeLog')).some(c => c.command === 'agent_wiring_set_direct'), false)
  await stageDialog.getByRole('button', { name: '仍然接入', exact: true }).click()
  await page.waitForFunction(() => window.fixture.invokeLog().some(c => c.command === 'agent_wiring_set_direct' && c.args?.agent === 'gemini'))

  await call('configureDirectMock', {
    candidatesByAgent: {
      gemini: [makeCandidate('acc-gem', 'Gemini Key', 'gemini', { models: ['gemini-2.5-pro'] })],
    },
    preflightByAgent: { gemini: geminiPreflight },
  })
  await call('resetInvokeLog')
  await call('showDirectConnectDialog', {
    account: {
      id: 'acc-gem', platformId: 'gemini', kind: 'api', name: 'Gemini Key', baseName: 'Gemini Key',
      label: 'API Key', masked: 'AIza***89', status: 'ok', lastSyncText: '', baseUrl: null,
      model: null, effort: null, context1m: null, protocol: 'gemini', serve_enabled: false,
    },
    wiring: [makeWiring('gemini')],
    discovery: [makeDiscovery('gemini', 'Gemini CLI', 'installed')],
  })
  const connectDialog = page.getByRole('dialog')
  await connectDialog.getByRole('button', { name: '确认直连', exact: true }).click()
  await page.waitForFunction(() => window.fixture.invokeLog().some(c => c.command === 'gateway_wiring_preflight' && c.args?.agent === 'gemini'))
  await connectDialog.getByText('接入 Gemini CLI 前请确认', { exact: true }).waitFor()
  await connectDialog.getByText(/~\/\.gemini\/\.env/).waitFor()
  await connectDialog.getByText(/security\.auth\.selectedType/).waitFor()
  assert.equal((await call('invokeLog')).some(c => c.command === 'agent_wiring_set_direct'), false)
  await connectDialog.getByRole('button', { name: '仍然接入', exact: true }).click()
  await page.waitForFunction(() => window.fixture.invokeLog().some(c => c.command === 'agent_wiring_set_direct' && c.args?.agent === 'gemini' && c.args?.connectionId === 'acc-gem'))
  console.log('PASS R6 Gemini 直连在工作台与弹窗均先触发 preflight 确认')

  // 5. R7: Claude Code subagent_model & tiers in DirectSwitchStage; AgentDetail hides legacy direct switcher
  const claudeModels = ['claude-sonnet-4-5', 'claude-haiku-4-5', 'claude-opus-4-6']
  await call('configureDirectMock', {
    candidatesByAgent: {
      'claude-code': [makeCandidate('conn-claude-api', 'Claude API', 'claude', { models: claudeModels, default_model: null })],
    },
    appliedByAgent: {
      'claude-code': {
        model: null, subagent_model: null, tiers: null,
        wiring_mode: 'direct', direct_connection_id: 'conn-claude-api', direct_connection_name: 'Claude API', direct_kind: 'api',
      },
    },
  })
  await call('resetInvokeLog')
  await call('showDirectStage', {
    activeAgent: 'claude-code',
    wiring: [makeWiring('claude-code', {
      wired: true, state: 'wired', wiring_mode: 'direct', is_direct_wired: true,
      direct_connection_id: 'conn-claude-api', direct_connection_name: 'Claude API', direct_kind: 'api',
      config_path: '~/.claude/settings.json',
    })],
    discovery: [makeDiscovery('claude-code', 'Claude Code', 'installed')],
  })
  const claudeCard = page.locator('[data-direct-card="conn-claude-api"]')
  await claudeCard.waitFor()
  const stageTiers = claudeCard.locator('[data-direct-tiers]')
  await stageTiers.getByRole('button', { name: /模型档位与子代理/ }).click()
  await stageTiers.getByText('请先选择或填写主模型，再配置档位与子代理', { exact: true }).waitFor()
  assert.equal(await stageTiers.getByRole('textbox', { name: '子代理模型', exact: true }).isDisabled(), true)
  assert.equal(await stageTiers.getByRole('button', { name: '子代理模型', exact: true }).isDisabled(), true)
  assert.equal(await stageTiers.getByRole('textbox', { name: 'haiku 档调用模型', exact: true }).isDisabled(), true)
  assert.equal(await stageTiers.getByRole('button', { name: '应用档位与子代理', exact: true }).isDisabled(), true)

  await claudeCard.getByRole('button', { name: '默认模型（可选）' }).click()
  await page.getByRole('menuitem', { name: 'claude-sonnet-4-5', exact: true }).click()
  await page.waitForFunction(() => !document.body.textContent.includes('请先选择或填写主模型，再配置档位与子代理'))
  assert.equal(await stageTiers.getByRole('textbox', { name: '子代理模型', exact: true }).isDisabled(), false)
  await stageTiers.getByRole('textbox', { name: '子代理模型', exact: true }).fill('claude-haiku-4-5')
  await stageTiers.getByRole('textbox', { name: 'haiku 档调用模型', exact: true }).fill('claude-haiku-4-5')
  await stageTiers.getByRole('textbox', { name: 'opus 档调用模型', exact: true }).fill('claude-opus-4-6')
  await stageTiers.getByRole('button', { name: '自动模式模型' }).click()
  await page.getByRole('menuitem', { name: '指定模型', exact: true }).click()
  await stageTiers.getByRole('textbox', { name: '指定模型', exact: true }).fill('claude-sonnet-4-5')
  await call('resetInvokeLog')
  await stageTiers.getByRole('button', { name: '应用档位与子代理', exact: true }).click()
  await page.waitForFunction(() => window.fixture.invokeLog().some(c => c.command === 'agent_wiring_set_direct'))
  const stageSetCall = (await call('invokeLog')).find(c => c.command === 'agent_wiring_set_direct')
  assert.equal(stageSetCall.args.agent, 'claude-code')
  assert.equal(stageSetCall.args.model, 'claude-sonnet-4-5')
  assert.equal(stageSetCall.args.subagentModel, 'claude-haiku-4-5')
  assert.deepEqual(stageSetCall.args.tiers, {
    opus: 'claude-opus-4-6',
    haiku: 'claude-haiku-4-5',
    autoMode: 'claude-sonnet-4-5',
  })

  await call('resetActions')
  await call('showAgentDetail', {
    agent: 'claude-code',
    wiring: [makeWiring('claude-code', {
      wired: true,
      state: 'wired',
      config_path: '~/.claude/settings.json',
      wiring_mode: 'direct_bridge',
      direct_connection_id: 'conn-1',
      direct_connection_name: '华龙claude',
      direct_kind: 'api',
      is_direct_wired: true,
      is_direct_bridge: true,
    })],
    discovery: [makeDiscovery('claude-code', 'Claude Code', 'installed')],
  })
  await page.getByText('当前正通过「直连切换」使用单连接路由（华龙claude）；在此开启接入将切换为模型路由转发。', { exact: true }).waitFor()
  assert.equal(await page.getByRole('tab', { name: '直连单一供应商' }).count(), 0)
  assert.equal(await page.getByRole('tab', { name: '模型路由转发' }).count(), 0)
  await page.getByRole('button', { name: '去直连切换', exact: true }).click()
  assert.deepEqual(await call('actions'), [['openDirect', 'claude-code']])
  assert.deepEqual(errors, [])
  console.log('PASS R7 Claude Code 直连工作台透传 subagent_model 与 tiers，详情弹窗移除重复直连入口')

  // 6. CCS M1: ConnectDialog & EditDialog multi-protocol selection, all-protocol shortcut, collapsible URL overrides, edit without secret
  await call('resetActions')
  await call('configureDirectMock', { remoteModels: ['gpt-5', 'claude-sonnet-4-6'] })
  await call('showConnectDialog', { platform: 'custom', connections: [] })
  const addDialog = page.getByRole('dialog')
  await addDialog.getByText('新建自定义供应商连接', { exact: true }).waitFor()
  for (const label of ['OpenAI 兼容', 'OpenAI Responses', 'Anthropic 兼容', 'Gemini 兼容']) {
    await addDialog.getByRole('checkbox', { name: new RegExp('^' + label) }).waitFor()
  }
  assert.equal(await addDialog.getByRole('checkbox', { name: /^OpenAI 兼容/ }).getAttribute('aria-checked'), 'true')
  assert.equal(await addDialog.getByRole('checkbox', { name: /^Anthropic 兼容/ }).getAttribute('aria-checked'), 'false')
  await addDialog.getByRole('button', { name: '中转站全协议', exact: true }).click()
  for (const label of ['OpenAI 兼容', 'OpenAI Responses', 'Anthropic 兼容', 'Gemini 兼容']) {
    assert.equal(await addDialog.getByRole('checkbox', { name: new RegExp('^' + label) }).getAttribute('aria-checked'), 'true')
  }
  assert.equal(await addDialog.getByRole('button', { name: '中转站全协议', exact: true }).isDisabled(), true)

  const addUrlsToggle = addDialog.getByRole('button', { name: /分协议地址覆盖（可选）/ })
  assert.equal(await addUrlsToggle.getAttribute('aria-expanded'), 'false')
  await addUrlsToggle.click()
  assert.equal(await addUrlsToggle.getAttribute('aria-expanded'), 'true')
  await addDialog.getByRole('textbox', { name: 'OpenAI Responses', exact: true }).fill('https://resp.override.test/v1')
  await addDialog.getByRole('textbox', { name: 'Anthropic 兼容', exact: true }).fill('https://anth.override.test')
  await addDialog.getByText('已覆盖 2 项', { exact: true }).waitFor()

  await addDialog.getByLabel('名称 *', { exact: true }).fill('全协议中转站')
  await addDialog.getByLabel('Base URL *', { exact: true }).fill('https://main.relay.test/v1')
  await addDialog.getByLabel('API Key *', { exact: true }).fill('sk-multi-secret')
  await addDialog.getByRole('button', { name: '获取模型', exact: true }).click()
  await addDialog.getByRole('button', { name: /选择模型/ }).click()
  await addDialog.getByRole('option', { name: 'gpt-5', exact: true }).click()
  await addDialog.getByRole('button', { name: '保存连接', exact: true }).click()
  await page.waitForFunction(() => window.fixture.actions().some(a => a[0] === 'add'))
  const addPayload = (await call('actions')).find(a => a[0] === 'add')[1]
  assert.deepEqual(addPayload.supported_protocols, ['openai', 'openai_responses', 'anthropic', 'gemini'])
  assert.deepEqual(addPayload.protocol_urls, {
    openai_responses: 'https://resp.override.test/v1',
    anthropic: 'https://anth.override.test',
  })

  await call('resetActions')
  await call('showEditDialog', {
    account: {
      id: 'conn-edit-multi', platformId: 'custom', kind: 'api', name: '旧中转', baseName: '旧中转',
      label: 'API Key', masked: 'sk-***88', status: 'ok', lastSyncText: '',
      baseUrl: 'https://main.relay.test/v1', model: 'gpt-5', effort: null, context1m: null,
      protocol: 'openai', supportedProtocols: ['openai'], protocolUrls: {}, serve_enabled: false,
    },
    directAgents: ['Claude Code'],
  })
  const editMultiDialog = page.getByRole('dialog')
  await editMultiDialog.getByText('编辑已保存的连接', { exact: true }).waitFor()
  await editMultiDialog.getByRole('checkbox', { name: /^Anthropic 兼容/ }).click()
  await editMultiDialog.getByRole('button', { name: /分协议地址覆盖（可选）/ }).click()
  await editMultiDialog.getByRole('textbox', { name: 'Anthropic 兼容', exact: true }).fill('https://anth.edit.test')
  assert.equal(await editMultiDialog.getByRole('button', { name: '保存', exact: true }).isEnabled(), true)
  await editMultiDialog.getByRole('button', { name: '保存', exact: true }).click()
  await page.waitForFunction(() => window.fixture.actions().some(a => a[0] === 'editSave'))
  const editPayload = (await call('actions')).find(a => a[0] === 'editSave')[1]
  assert.equal(editPayload.secret, null)
  assert.deepEqual(editPayload.supportedProtocols, ['openai', 'anthropic'])
  assert.deepEqual(editPayload.protocolUrls, { anthropic: 'https://anth.edit.test' })
  console.log('PASS CCS-M1 多协议勾选、全协议快捷与分协议地址覆盖（含无密钥编辑）')

  // 7. CCS M3/M4: DirectSwitchStage empty state deduplication + deterministic ordering + native/bridge/incompatible badges
  await call('configureDirectMock', { candidatesByAgent: { 'claude-code': [] } })
  await call('showDirectStage', {
    activeAgent: 'claude-code',
    wiring: [makeWiring('claude-code', { config_path: '~/.claude/settings.json' })],
    discovery: [makeDiscovery('claude-code', 'Claude Code', 'installed')],
  })
  await page.getByText('还没有可用于 Claude Code 的直连来源', { exact: true }).waitFor()
  assert.equal(await page.getByRole('button', { name: '去添加连接', exact: true }).count(), 1)
  assert.equal(await page.getByRole('button', { name: /添加新的 .* 直连供应商/ }).count(), 0)

  await call('configureDirectMock', {
    candidatesByAgent: {
      'claude-code': [
        makeCandidate('c-incompat', 'Gemini Only', 'custom', {
          protocol: 'gemini', supported_protocols: ['gemini'], compatible: false, transport: 'none',
          reason: '暂不支持从 Anthropic 协议转换到 Gemini', bridge_reason: '暂不支持从 Anthropic 协议转换到 Gemini',
        }),
        makeCandidate('c-bridge', 'OpenAI Bridge', 'custom', {
          protocol: 'openai', supported_protocols: ['openai'], compatible: true, transport: 'bridge',
          bridge_caller_protocol: 'anthropic', bridge_upstream_protocol: 'openai',
        }),
        makeCandidate('c-paused', 'Paused Anthropic', 'custom', {
          protocol: 'anthropic', supported_protocols: ['anthropic'], compatible: false, transport: 'native',
          reason: '连接已暂停，请先恢复连接',
        }),
        makeCandidate('c-native', 'Anthropic Direct', 'custom', {
          protocol: 'anthropic', supported_protocols: ['anthropic'], compatible: true, transport: 'native',
        }),
        makeCandidate('c-active', 'Active Bridge', 'custom', {
          protocol: 'openai', supported_protocols: ['openai'], compatible: true, transport: 'bridge',
          bridge_caller_protocol: 'anthropic', bridge_upstream_protocol: 'openai', active: true,
        }),
      ],
    },
  })
  await call('showDirectStage', {
    activeAgent: 'claude-code',
    wiring: [makeWiring('claude-code', {
      wired: true, state: 'wired', wiring_mode: 'direct_bridge', is_direct_wired: true,
      is_direct_bridge: true, is_native_direct: false, direct_transport: 'bridge',
      direct_connection_id: 'c-active', direct_connection_name: 'Active Bridge',
      direct_caller_protocol: 'anthropic', direct_upstream_protocol: 'openai',
      config_path: '~/.claude/settings.json',
    })],
    discovery: [makeDiscovery('claude-code', 'Claude Code', 'installed')],
  })
  await page.locator('[data-direct-card="c-active"]').waitFor()
  const renderedOrder = await page.locator('[data-direct-candidates] [data-direct-card]').evaluateAll(
    els => els.map(el => el.getAttribute('data-direct-card')),
  )
  assert.deepEqual(renderedOrder, ['c-active', 'c-native', 'c-bridge', 'c-incompat', 'c-paused'])
  assert.equal(await page.getByRole('button', { name: '添加新的 Claude Code 直连供应商（API Key / 官方订阅）' }).count(), 1)
  await page.getByText('Anthropic → OpenAI Chat', { exact: true }).first().waitFor()
  await page.locator('[data-direct-card="c-native"]').getByText('直连模式 · 离线可用', { exact: true }).waitFor()
  const bridgeCard = page.locator('[data-direct-card="c-bridge"]')
  await bridgeCard.getByText('单连接路由 · 协议转换（需保持 Jolu 运行）', { exact: true }).waitFor()
  await bridgeCard.getByText('若中转支持原生协议，编辑勾选后可离线直连', { exact: true }).waitFor()
  const incompatCard = page.locator('[data-direct-card="c-incompat"]')
  await incompatCard.getByText('暂不支持从 Anthropic 协议转换到 Gemini', { exact: true }).waitFor()
  assert.equal(await incompatCard.getByRole('button', { name: '不兼容', exact: true }).isDisabled(), true)
  const pausedCard = page.locator('[data-direct-card="c-paused"]')
  await pausedCard.getByText('连接已暂停，请先恢复连接', { exact: true }).waitFor()
  assert.equal(await pausedCard.getByRole('button', { name: '不兼容', exact: true }).isDisabled(), true)
  console.log('PASS CCS-M3/M4 DirectSwitchStage 空态去重、候选排序与三态徽标/禁用')

  // 8. CCS R5.7: AccountsPanel front card AccountCardDirectBadge & DirectConnectDialog 9-CLI transport labels
  const directAccounts = [
    {
      id: 'acc-native', platformId: 'custom', kind: 'api', name: '原生全协议', baseName: '原生全协议',
      label: 'API Key', masked: 'sk-***11', status: 'ok', lastSyncText: '', baseUrl: 'https://native.test/v1',
      model: 'claude-sonnet-4-6', effort: null, context1m: null, protocol: 'anthropic',
      supportedProtocols: ['openai', 'anthropic'], protocolUrls: {}, serve_enabled: false,
    },
    {
      id: 'acc-bridge', platformId: 'custom', kind: 'api', name: '单协议桥接', baseName: '单协议桥接',
      label: 'API Key', masked: 'sk-***22', status: 'ok', lastSyncText: '', baseUrl: 'https://bridge.test/v1',
      model: 'gpt-5', effort: null, context1m: null, protocol: 'openai',
      supportedProtocols: ['openai'], protocolUrls: {}, serve_enabled: false,
    },
  ]
  const frontWiring = [
    makeWiring('claude-code', {
      wired: true, state: 'wired', wiring_mode: 'direct', is_direct_wired: true,
      is_native_direct: true, is_direct_bridge: false, direct_transport: 'native',
      direct_connection_id: 'acc-native', direct_connection_name: '原生全协议',
    }),
    makeWiring('codex', {
      wired: true, state: 'wired', wiring_mode: 'direct_bridge', is_direct_wired: true,
      is_native_direct: false, is_direct_bridge: true, direct_transport: 'bridge',
      direct_connection_id: 'acc-bridge', direct_connection_name: '单协议桥接',
      direct_caller_protocol: 'openai_responses', direct_upstream_protocol: 'openai',
    }),
  ]
  await call('configureDirectMock', {
    gatewayStatus: {
      mode: 'observe', enabled: false, port: 18731, circuit_threshold: 3, auto_escape: true,
      default_connection: null, wiring: frontWiring, bridge_active: true, bridge_port: 18731, bridge_agents: ['codex'],
    },
    discovery: [
      makeDiscovery('claude-code', 'Claude Code', 'installed'),
      makeDiscovery('codex', 'Codex', 'installed'),
      makeDiscovery('opencode', 'OpenCode', 'installed'),
    ],
    candidatesByAgent: {
      codex: [makeCandidate('acc-bridge', '单协议桥接', 'custom', { transport: 'bridge', bridge_caller_protocol: 'openai_responses', bridge_upstream_protocol: 'openai', models: ['gpt-5'] })],
      'claude-code': [makeCandidate('acc-bridge', '单协议桥接', 'custom', { transport: 'bridge', bridge_caller_protocol: 'anthropic', bridge_upstream_protocol: 'openai', models: ['gpt-5'] })],
    },
  })
  await call('showAccounts', { accounts: directAccounts })
  const nativeFrontCard = page.locator('[data-account-id="acc-native"]')
  const bridgeFrontCard = page.locator('[data-account-id="acc-bridge"]')
  await nativeFrontCard.getByText('直连: Claude Code', { exact: true }).waitFor()
  await nativeFrontCard.getByRole('button', { name: /直连: Claude Code/ }).first().waitFor()
  await bridgeFrontCard.getByText('单连接: Codex（协议桥接）', { exact: true }).waitFor()
  await bridgeFrontCard.getByRole('button', { name: /单连接: Codex（协议桥接）/ }).first().click()
  const frontDialog = page.getByRole('dialog')
  await frontDialog.getByText('直连到 Agent 工具', { exact: true }).waitFor()
  assert.equal(await frontDialog.getByText('原生离线', { exact: true }).count(), 6)
  assert.equal(await frontDialog.getByText('协议桥接', { exact: true }).count(), 3)
  await frontDialog.getByRole('button', { name: /Claude Code/ }).click()
  await frontDialog.getByText(/单连接路由 · 协议转换（需保持 Jolu 运行） · Anthropic → OpenAI Chat/).waitFor()
  await frontDialog.getByText('若中转支持原生协议，编辑勾选后可离线直连', { exact: true }).waitFor()
  await frontDialog.getByRole('button', { name: '取消', exact: true }).click()
  console.log('PASS CCS-R5.7 账号卡正面直连徽标区分与弹窗 9-CLI 接入方式标注')

  // 9. CCS R5.1: CapsuleIsland GatewaySection excludes native direct and shows DirectBridge live activity when global routing is off
  await call('configureDirectMock', {
    gatewayStatus: {
      mode: 'observe', enabled: false, port: 18731, circuit_threshold: 3, auto_escape: true,
      default_connection: null, bridge_active: true, bridge_port: 18731, bridge_agents: ['codex'],
      wiring: [
        makeWiring('claude-code', {
          wired: true, state: 'wired', wiring_mode: 'direct', is_direct_wired: true,
          is_native_direct: true, is_direct_bridge: false, direct_transport: 'native',
          direct_connection_id: 'acc-native', direct_connection_name: '原生全协议',
        }),
        makeWiring('codex', {
          wired: true, state: 'wired', wiring_mode: 'direct_bridge', is_direct_wired: true,
          is_native_direct: false, is_direct_bridge: true, direct_transport: 'bridge',
          direct_connection_id: 'acc-bridge', direct_connection_name: '单协议桥接',
        }),
      ],
    },
    todayCounts: { at: Date.now(), ok: 2, rejected: 0, failed: 0, partial: false },
  })
  await call('showCapsuleGateway', { open: true })
  await page.getByText('单连接路由 · 桥接中', { exact: true }).waitFor()
  await page.getByText('127.0.0.1:18731', { exact: true }).waitFor()
  const capList = page.locator('.cap-ag-list')
  await capList.getByText('Codex', { exact: true }).waitFor()
  await capList.getByText('单连接路由', { exact: true }).waitFor()
  assert.equal(await capList.getByText('Claude Code', { exact: true }).count(), 0)
  await call('emitEvent', 'gateway-route-start', {
    request_id: 901, ts: Date.now(), agent: 'codex', requested_model: 'gpt-5', source: '单协议桥接', connection_id: 'acc-bridge',
  })
  await capList.getByText('转发中', { exact: true }).waitFor()
  await capList.getByText(/正在用/).waitFor()
  assert.deepEqual(errors, [])
  console.log('PASS CCS-R5.1 胶囊灵动岛剔除原生直连并展示单连接路由实时活动')
} catch (error) {
  console.error("Browser errors", errors)
  console.error(await page?.locator("body").innerText().catch(() => "page unavailable"))
  throw error
} finally {
  const cleanup = await Promise.allSettled([browser?.close(), server?.close()])
  for (const result of cleanup) if (result.status === "rejected") console.error("Test cleanup failed", result.reason)
}
