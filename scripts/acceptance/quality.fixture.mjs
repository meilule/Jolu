import React from '/node_modules/.vite/deps/react.js'
import ReactDOM from '/node_modules/.vite/deps/react-dom_client.js'
import { useLiveQuery } from '/src/hooks/useLiveQuery.ts'
import { queryCache } from '/src/lib/queryCache.ts'
import { AccountsPanel } from '/src/components/providers/AccountsPanel.tsx'
import { providersApi } from '/src/lib/providersApi.ts'
import { gatewayApi } from '/src/lib/gatewayApi.ts'
import { api } from '/src/lib/api.ts'
import { TipProvider } from '/src/components/ui/Tip.tsx'
import { ToastProvider } from '/src/components/ui/Toast.tsx'
import '/src/index.css'

const requests = []
let queryState
function Query(props) {
  queryState = useLiveQuery(props.queryKey, () => new Promise((resolve, reject) => requests.push({key: props.queryKey, resolve, reject})), () => 'demo', props.enabled, 0, props.scope)
  return React.createElement('pre', {id: 'query-state'}, JSON.stringify(queryState))
}
const account = (id, platform) => ({id, platformId: platform, kind: 'auth', name: '合成账号 ' + id, baseName: '合成账号 ' + id, label: 'Pro', masked: '', status: 'ok', lastSyncText: '', baseUrl: null, model: null, effort: null, context1m: null, protocol: null, serve_enabled: false})
let accounts = [account('alpha', 'claude'), account('beta', 'codex')]
const actions = []
api.getSettings = async () => ({refresh_minutes: 5, island_clones: [], island_connection_id: null, language: 'zh-CN'})
providersApi.currentConnections = async () => []
providersApi.connectionQuota = async () => ({state: 'ok', plan: '合成 Pro', windows: [{key: '5h', name: '5 小时', used_percent: 25, amount_text: '25 / 100', resets_at: null}], account: null})
providersApi.connectionBalance = async () => ({state: 'unsupported', reason: 'fixture'})
gatewayApi.catalog = async () => []
gatewayApi.pool = async () => []
gatewayApi.poolModelConfigs = async () => []
const root = ReactDOM.createRoot(document.getElementById('root'))
function render(component) { root.render(React.createElement(TipProvider, null, React.createElement(ToastProvider, null, component))) }
function showAccounts() {
  const conn = {connections: accounts, loading: false, error: null,
    refresh: async () => {}, reload: async () => {},
    rename: async (id, name) => { actions.push(['rename', id, name]); accounts = accounts.map(a => a.id === id ? {...a, name, baseName: name} : a); showAccounts() },
    update: async (id, ...args) => { actions.push(['update', id, ...args]) },
    remove: async id => { actions.push(['remove', id]); accounts = accounts.filter(a => a.id !== id); showAccounts() },
    replaceKey: async () => {}, setPaused: async () => {}, enable: async () => {}, readLocal: async () => {}, add: async () => {}, promote: async () => {},
  }
  render(React.createElement(AccountsPanel, {conn, onConnect: () => {}}))
}
window.fixture = {
  showQuery: (queryKey, scope, enabled = true) => render(React.createElement(Query, {queryKey, scope, enabled})),
  state: () => { const {data, loading, error, refreshing, isPlaceholderData} = queryState; return {data, loading, error, refreshing, isPlaceholderData} },
  count: () => requests.length,
  resolve: (index, value) => requests[index].resolve(value),
  reject: (index, reason) => requests[index].reject(new Error(reason)),
  refresh: () => queryState.refresh(),
  seed: (key, value) => queryCache.set(key, value),
  unmount: () => render(null),
  showAccounts,
  actions: () => actions,
}
