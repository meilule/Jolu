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
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {unregisterListener: () => {}}
    window.__TAURI_INTERNALS__ = {invoke: async command => {
      if (command.startsWith('plugin:event|')) return 1
      throw new Error('unexpected native command ' + command)
    }, transformCallback: () => 1, unregisterCallback: () => {}}
  })
  await page.route('**/__quality', route => route.fulfill({contentType: 'text/html', body: '<div id="root"></div><script type="module">import RefreshRuntime from "/@react-refresh"; RefreshRuntime.injectIntoGlobalHook(window); window.$RefreshReg$=()=>{}; window.$RefreshSig$=()=>type=>type; window.__vite_plugin_react_preamble_installed__=true; await import("/__quality_fixture.mjs");</script>'}))
  await page.goto(base + '/__quality')
  await page.waitForFunction(() => !!window.fixture)
  const call = (method, ...args) => page.evaluate(([method, args]) => window.fixture[method](...args), [method, args])
  const count = n => page.waitForFunction(n => window.fixture.count() === n, n)
  const state = expected => page.waitForFunction(expected => Object.entries(expected).every(([key, value]) => window.fixture.state()[key] === value), expected)
  const settle = async (method, ...args) => { await call(method, ...args); await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))) }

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
  await settle('resolve', 8, 'disabled late'); await state({data: null, loading: false})
  await call('showQuery', 'platform-other', 'account2/platform2/search1'); await count(10)
  await state({data: null, error: null, isPlaceholderData: false})
  await settle('resolve', 9, 'platform two'); await state({data: 'platform two'})
  await call('seed', 'cached', 'cached value'); await call('showQuery', 'cached'); await count(11)
  await state({data: 'cached value'})
  await call('unmount'); await settle('reject', 10, 'unmounted late')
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
} catch (error) {
  console.error("Browser errors", errors)
  console.error(await page?.locator("body").innerText().catch(() => "page unavailable"))
  throw error
} finally {
  const cleanup = await Promise.allSettled([browser?.close(), server?.close()])
  for (const result of cleanup) if (result.status === "rejected") console.error("Test cleanup failed", result.reason)
}
