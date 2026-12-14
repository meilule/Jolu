import React from 'react'
import ReactDOM from 'react-dom/client'
import { useLiveQuery } from '/src/hooks/useLiveQuery.ts'
import { queryCache } from '/src/lib/queryCache.ts'
import { AccountsPanel } from '/src/components/providers/AccountsPanel.tsx'
import { providersApi } from '/src/lib/providersApi.ts'
import { gatewayApi } from '/src/lib/gatewayApi.ts'
import { api } from '/src/lib/api.ts'
import { TipProvider } from '/src/components/ui/Tip.tsx'
import { ToastProvider } from '/src/components/ui/Toast.tsx'
import { TooltipProvider } from '/src/ui/index.ts'
import { MotionProvider } from '/src/motion/index.ts'
import { DirectSwitchStage } from '/src/components/agents/DirectSwitchStage.tsx'
import { AgentDirectory } from '/src/components/agents/AgentList.tsx'
import { DirectConnectDialog } from '/src/components/providers/DirectConnectDialog.tsx'
import { ConnectDialog } from '/src/components/providers/ConnectDialog.tsx'
import { EditDialog } from '/src/components/providers/AccountDialogs.tsx'
import { AgentDetail } from '/src/components/agents/AgentDetail.tsx'
import { emptyTierDraft } from '/src/lib/tierModels.ts'
import { buildAgentRows } from '/src/lib/agentPage.ts'
import { CapsuleIsland } from '/src/components/island/CapsuleIsland.tsx'
import { useGatewayActivity } from '/src/hooks/useGatewayActivity.ts'
import { DEFAULT_ISLAND_LINKAGE } from '/src/lib/api.ts'
import { LiveCountsContext } from '/src/lib/liveCounts.ts'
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
function render(component) {
  root.render(React.createElement(MotionProvider, { reduced: true }, React.createElement(TooltipProvider, null, React.createElement(TipProvider, null, React.createElement(ToastProvider, null, component)))))
}

let invokeCalls = []
let directMockConfig = {
  candidatesByAgent: {},
  appliedByAgent: {},
  preflightByAgent: {},
  previewByAgent: {},
  setDirectResult: '已直连',
  gatewayStatus: null,
  discovery: [],
  routeLog: [],
  todayCounts: null,
  remoteModels: ['gpt-5', 'claude-sonnet-4-6'],
  updateConnectionResult: [],
  wiring: [],
}

window.__joluMockInvoke = async (command, args) => {
  invokeCalls.push({ command, args: args ?? null })
  const agent = args && typeof args.agent === 'string' ? args.agent : ''
  if (command === 'agent_direct_candidates') {
    return directMockConfig.candidatesByAgent[agent] ?? []
  }
  if (command === 'gateway_wiring_applied') {
    return directMockConfig.appliedByAgent[agent] ?? null
  }
  if (command === 'gateway_wiring_preflight') {
    return directMockConfig.preflightByAgent[agent] ?? []
  }
  if (command === 'agent_wiring_preview_direct') {
    return directMockConfig.previewByAgent[agent] ?? { mode: 'wire', files: [] }
  }
  if (command === 'agent_wiring_set_direct') {
    return typeof directMockConfig.setDirectResult === 'function'
      ? directMockConfig.setDirectResult(args)
      : (directMockConfig.setDirectResult ?? '已直连')
  }
  if (command === 'gateway_status') {
    return directMockConfig.gatewayStatus ?? {
      mode: 'observe',
      enabled: false,
      port: 8317,
      circuit_threshold: 3,
      auto_escape: true,
      default_connection: null,
      wiring: directMockConfig.wiring ?? [],
      bridge_active: false,
      bridge_port: null,
      bridge_agents: [],
    }
  }
  if (command === 'agent_discover') {
    return directMockConfig.discovery ?? []
  }
  if (command === 'gateway_route_log') {
    return directMockConfig.routeLog ?? []
  }
  if (command === 'gateway_today_counts') {
    return directMockConfig.todayCounts ?? { at: Date.now(), ok: 0, rejected: 0, failed: 0, partial: false }
  }
  if (command === 'fetch_remote_models') {
    return directMockConfig.remoteModels ?? ['gpt-5', 'claude-sonnet-4-6']
  }
  if (command === 'update_connection') {
    actions.push(['updateConnection', args ?? null])
    return directMockConfig.updateConnectionResult ?? []
  }
  if (command === 'gateway_catalog' || command === 'gateway_group_list' || command === 'gateway_pools' || command === 'gateway_source_usage' || command === 'current_connections' || command === 'gateway_pool' || command === 'gateway_pool_model_configs' || command === 'list_connections') {
    return []
  }
  if (command === 'connection_quota') {
    return { state: 'ok', plan: '合成 Pro', windows: [{ key: '5h', name: '5 小时', used_percent: 25, amount_text: '25 / 100', resets_at: null }], account: null }
  }
  if (command === 'connection_balance') {
    return { state: 'unsupported', reason: 'fixture' }
  }
  throw new Error('unexpected native command ' + command)
}

function DirectStageHarness({ wiring, discovery, model, activeAgent: initialActive, status }) {
  const rows = React.useMemo(() => buildAgentRows(wiring, discovery, model ?? null), [wiring, discovery, model])
  const [activeAgent, setActiveAgent] = React.useState(initialActive)
  const [busy, setBusy] = React.useState(false)
  const run = React.useCallback(async (work) => {
    setBusy(true)
    try {
      await work()
      return true
    } finally {
      setBusy(false)
    }
  }, [])
  return React.createElement(DirectSwitchStage, {
    rows,
    activeAgent,
    onSelectAgent: setActiveAgent,
    status: status ?? { mode: 'observe', enabled: false, port: 8317, circuit_threshold: 3, auto_escape: true, default_connection: null, wiring },
    busy,
    run,
    onUnwire: (agent) => actions.push(['unwire', agent]),
    onOpenProviders: () => actions.push(['openProviders']),
    onSwitchToRelay: () => actions.push(['switchToRelay']),
  })
}

function AgentListHarness({ wiring, discovery, model, initialFilter, routing, port }) {
  const rows = React.useMemo(() => buildAgentRows(wiring, discovery, model ?? null), [wiring, discovery, model])
  const [filter, setFilter] = React.useState(initialFilter ?? 'all')
  const [search, setSearch] = React.useState('')
  const [hidden, setHidden] = React.useState([])
  const [showHidden, setShowHidden] = React.useState(false)
  return React.createElement(AgentDirectory, {
    rows,
    versions: [],
    routesByAgent: null,
    routing: Boolean(routing),
    port: port ?? null,
    selected: null,
    modelsCount: 3,
    tierCount: 4,
    busy: false,
    filter,
    onFilter: setFilter,
    search,
    onSearch: setSearch,
    hidden,
    showHidden,
    onShowHidden: setShowHidden,
    onSelect: (agent) => actions.push(['select', agent]),
    onOpenDirect: (agent) => actions.push(['openDirect', agent ?? null]),
    onToggle: (row) => actions.push(['toggle', row.agent]),
    onRewire: (agent) => actions.push(['rewire', agent]),
    onOpenAdd: () => actions.push(['openAdd']),
  })
}

function AgentDetailHarness({ wiring, discovery, model, agent, routing }) {
  const rows = React.useMemo(() => buildAgentRows(wiring, discovery, model ?? null), [wiring, discovery, model])
  const row = rows.find((r) => r.agent === agent) ?? rows[0] ?? null
  if (!row) return null
  return React.createElement(AgentDetail, {
    row,
    version: null,
    routing: Boolean(routing),
    onOpenDirect: () => actions.push(['openDirect', row.agent]),
    preview: { mode: 'wire', files: [] },
    previewError: null,
    todayRoutes: 0,
    models: ['claude/claude-sonnet-4-5'],
    sourceNotes: {},
    mainModel: '',
    onMainModel: () => {},
    subagent: '',
    onSubagent: () => {},
    draft: emptyTierDraft(),
    onDraft: () => {},
    longContext: '',
    onLongContext: () => {},
    effortLevel: '',
    onEffortLevel: () => {},
    profiles: [],
    hidden: false,
    busy: false,
    onBack: () => actions.push(['back']),
    onWire: () => actions.push(['wire', row.agent]),
    onUnwire: () => actions.push(['unwire', row.agent]),
    onApplyTiers: () => {},
    onAccept: () => {},
    onRewire: () => {},
    onFollowConfig: () => {},
    onProfileApply: () => {},
    onProfileSave: () => {},
    onProfileDelete: () => {},
    onToggleHidden: () => {},
    onOpenModels: () => actions.push(['openModels']),
  })
}

function DirectConnectDialogHarness({ account: acc, wiring, discovery }) {
  return React.createElement(DirectConnectDialog, {
    account: acc,
    wiring: wiring ?? [],
    discovery: discovery ?? [],
    onClose: () => actions.push(['closeDirectDialog']),
    onDone: (msg) => actions.push(['doneDirectDialog', msg]),
  })
}

function ConnectDialogHarness({ platform, connections }) {
  return React.createElement(ConnectDialog, {
    platform: platform ?? 'custom',
    actions: {
      connections: connections ?? [],
      readLocal: async () => ({ added: 0, existing: 0 }),
      add: async (input) => { actions.push(['add', input]) },
    },
    onClose: () => actions.push(['closeConnectDialog']),
    onSaved: () => actions.push(['savedConnectDialog']),
  })
}

function EditDialogHarness({ account: acc, others, directAgents }) {
  return React.createElement(EditDialog, {
    account: acc,
    others: others ?? [],
    directAgents: directAgents ?? [],
    routing: null,
    onBillingOverridesChanged: () => {},
    onClose: () => actions.push(['closeEditDialog']),
    onSave: async (payload) => { actions.push(['editSave', payload]) },
  })
}

function CapsuleGatewayHarness({ open: initialOpen, data }) {
  const [open, setOpen] = React.useState(initialOpen ?? true)
  const gateway = useGatewayActivity(true)
  const islandData = React.useMemo(() => ({
    platform: 'claude',
    logoId: 'claude',
    platformName: 'Claude',
    kind: 'auth',
    connected: true,
    quotas: [{ key: '5h', windowName: '5h', usedPercent: 20, usedText: '20%', remainingText: '80%', resetCountdown: '3h' }],
    ...data,
  }), [data])
  const linkage = React.useMemo(() => ({
    ...DEFAULT_ISLAND_LINKAGE,
    show_route_flow: true,
    multi_tool_stack: true,
  }), [])
  return React.createElement(LiveCountsContext.Provider, { value: null },
    React.createElement('div', { style: { width: 440, padding: 16 } },
      React.createElement(CapsuleIsland, {
        data: islandData,
        open,
        onOpenChange: setOpen,
        gateway: gateway.relay ? gateway : null,
        linkage,
        reduced: true,
      }),
    ),
  )
}

function showAccounts(options) {
  if (options?.accounts) accounts = options.accounts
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
  resetActions: () => { actions.length = 0 },
  configureDirectMock: (config) => {
    directMockConfig = {
      candidatesByAgent: config?.candidatesByAgent ?? {},
      appliedByAgent: config?.appliedByAgent ?? {},
      preflightByAgent: config?.preflightByAgent ?? {},
      previewByAgent: config?.previewByAgent ?? {},
      setDirectResult: config?.setDirectResult ?? '已直连',
      gatewayStatus: config?.gatewayStatus ?? null,
      discovery: config?.discovery ?? [],
      routeLog: config?.routeLog ?? [],
      todayCounts: config?.todayCounts ?? null,
      remoteModels: config?.remoteModels ?? ['gpt-5', 'claude-sonnet-4-6'],
      updateConnectionResult: config?.updateConnectionResult ?? [],
      wiring: config?.wiring ?? [],
    }
  },
  resetInvokeLog: () => { invokeCalls = [] },
  invokeLog: () => invokeCalls,
  emitEvent: (name, payload) => window.__joluEmitEvent?.(name, payload),
  showConnectDialog: (props) => {
    render(React.createElement(ConnectDialogHarness, { key: String(Date.now()) + Math.random(), ...props }))
  },
  showEditDialog: (props) => {
    render(React.createElement(EditDialogHarness, { key: String(Date.now()) + Math.random(), ...props }))
  },
  showCapsuleGateway: (props) => {
    render(React.createElement(CapsuleGatewayHarness, { key: String(Date.now()) + Math.random(), ...props }))
  },
  showDirectStage: (props) => {
    try { localStorage.removeItem('jolu:direct:hidden-dock') } catch {}
    render(React.createElement(DirectStageHarness, { key: String(Date.now()) + Math.random(), ...props }))
  },
  showAgentList: (props) => {
    render(React.createElement(AgentListHarness, { key: String(Date.now()) + Math.random(), ...props }))
  },
  showAgentDetail: (props) => {
    render(React.createElement(AgentDetailHarness, { key: String(Date.now()) + Math.random(), ...props }))
  },
  showDirectConnectDialog: (props) => {
    render(React.createElement(DirectConnectDialogHarness, { key: String(Date.now()) + Math.random(), ...props }))
  },
}
