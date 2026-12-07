// 浏览器授权「复制授权链接」：真实连接弹窗 + 合成 IPC，不打开真实授权页、不读取真实凭证。
// 用法：先 `pnpm dev`，再 `node scripts/acceptance/browser-auth-copy-link.cjs`（JOLU_COMPONENT_URL 可覆盖地址）。
const assert = require('node:assert/strict'), path = require('node:path'), fs = require('node:fs')
const {chromium} = require(require.resolve('playwright-core', {paths:[path.resolve(__dirname,'../../output/acceptance/node')]}))
const origin = process.env.JOLU_COMPONENT_URL || 'http://localhost:5173'
assert.ok(['localhost','127.0.0.1'].includes(new URL(origin).hostname))
const LINK = 'https://www.workbuddy.cn/login?state=synthetic-state'
;(async()=>{
 const browser=await chromium.launch({channel:'msedge',headless:true})
 try{
  const context=await browser.newContext({viewport:{width:1280,height:900}})
  await context.grantPermissions(['clipboard-read','clipboard-write'],{origin})
  const page=await context.newPage(), errors=[]
  page.on('pageerror',e=>errors.push(e.message))
  await page.addInitScript(link=>{
   const f={rows:[],calls:[],callbacks:{},listeners:{},status:{state:'waiting',detection:null,message:'没能自动打开浏览器，请复制授权链接到浏览器打开',login_url:link},settings:{default_page:'checkin',last_page:'checkin',list_density:'comfortable',reduce_motion:true,island_clones:[],island_visible:true,theme:'light'}}
   window.fixture=f
   window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener(){}}
   window.__TAURI_INTERNALS__={metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},transformCallback:cb=>{const id=Object.keys(f.callbacks).length+1;f.callbacks[id]=cb;return id},unregisterCallback(){},async invoke(command,args){
    f.calls.push({command,...args})
    if(command==='plugin:event|listen'){f.listeners[args.handler]={event:args.event,handler:args.handler};return args.handler}
    if(command==='plugin:event|unlisten')return
    if(command==='get_settings')return f.settings
    if(command==='take_main_intent')return null
    if(command==='take_app_notices')return []
    if(command==='main_panel_ready'||command==='remember_page'||command==='cancel_browser_authorization')return
    if(command==='plugin:window|is_visible')return true
    if(command==='plugin:window|is_minimized'||command==='plugin:window|is_maximized')return false
    if(command==='list_connections')return f.rows
    if(command==='current_connections')return []
    if(command==='daily_checkin_overview')return {accounts:[],records:[]}
    if(command==='start_browser_authorization')return 'attempt-1'
    if(command==='browser_authorization_status')return f.status
    throw Error('unexpected '+command)
   }}
  },LINK)
  await page.route('**/src/hooks/useSettings.ts*',r=>r.fulfill({contentType:'application/javascript',body:'export function useSettings(){return {settings:window.fixture.settings,ready:true}}'}))
  await page.route('**/copy-link-check',r=>r.fulfill({contentType:'text/html',body:`<!doctype html><html lang="zh-CN"><meta charset="utf-8"><link rel="icon" href="data:,"><div id="root"></div><script type="module">import R from '/@react-refresh';R.injectIntoGlobalHook(window);window.$RefreshReg$=()=>{};window.$RefreshSig$=()=>t=>t;window.__vite_plugin_react_preamble_installed__=true;await import('/copy-link-fixture');</script></html>`}))
  await page.route('**/copy-link-fixture',r=>r.fulfill({contentType:'application/javascript',body:`import React from '/node_modules/.vite/deps/react.js';import ReactDOM from '/node_modules/.vite/deps/react-dom_client.js';import {MainPanelWindow} from '/src/views/MainPanelWindow.tsx';import '/src/index.css';ReactDOM.createRoot(document.getElementById('root')).render(React.createElement('div',{style:{height:'100vh'}},React.createElement(MainPanelWindow,{embedded:true,initialPage:'checkin'})));`}))
  await page.goto(origin+'/copy-link-check')
  const dialog=page.getByRole('dialog')
  await page.getByRole('button',{name:'添加账号',exact:true}).first().click()
  await dialog.getByRole('heading',{name:'添加账号',exact:true}).waitFor({timeout:5000})
  await dialog.getByRole('button',{name:/^WorkBuddy 国内/}).first().click()
  await dialog.getByRole('button',{name:'浏览器授权',exact:true}).waitFor({timeout:5000})
  const copyButton=dialog.getByRole('button',{name:'复制授权链接',exact:true})
  assert.equal(await copyButton.count(),0,'发起授权前不显示复制按钮')
  await dialog.getByRole('button',{name:'浏览器授权',exact:true}).click()
  await copyButton.waitFor({timeout:5000})
  await dialog.getByText('浏览器没有弹出？',{exact:true}).waitFor()
  await dialog.getByText('没能自动打开浏览器，请复制授权链接到浏览器打开',{exact:true}).waitFor()
  const out=path.resolve(__dirname,'../../output/acceptance/browser-auth-copy-link');fs.mkdirSync(out,{recursive:true})
  await dialog.screenshot({path:path.join(out,'waiting-light.png')})
  await page.evaluate(()=>document.documentElement.classList.add('dark'))
  await dialog.screenshot({path:path.join(out,'waiting-dark.png')})
  await page.evaluate(()=>document.documentElement.classList.remove('dark'))
  await copyButton.click()
  await dialog.getByRole('button',{name:'已复制',exact:true}).waitFor()
  assert.equal(await page.evaluate(()=>navigator.clipboard.readText()),LINK,'剪贴板是官方授权链接')
  await page.locator('[data-toast-id]').filter({has:page.getByText('已复制',{exact:true})}).waitFor()
  await dialog.screenshot({path:path.join(out,'copied-light.png')})
  await dialog.getByRole('button',{name:'复制授权链接',exact:true}).waitFor({timeout:4000})
  // 授权完成后按钮随等待卡片消失
  await page.evaluate(()=>{window.fixture.status={state:'ready',detection:{found:true,account:'verified@example.test',plan:null,sources:['浏览器授权 · 已验证账号身份'],masked:'已验证',message:null},message:null,login_url:null}})
  await dialog.getByText('verified@example.test',{exact:true}).waitFor({timeout:5000})
  assert.equal(await dialog.getByRole('button',{name:/复制授权链接|已复制/}).count(),0,'授权结束后不再显示复制按钮')
  assert.deepEqual(errors,[])
  console.log('browser-auth-copy-link: ok')
 }finally{await browser.close()}
})().catch(error=>{console.error(error);process.exit(1)})
