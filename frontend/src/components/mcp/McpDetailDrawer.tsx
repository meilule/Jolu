import { useEffect, useMemo, useState } from "react"
import { createPortal } from "react-dom"
import { useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import {
  mcpApi,
  type McpAgentMetaDto,
  type McpDiffPlanDto,
  type McpHubMode,
  type McpHubStateDto,
  type McpProjectEntryDto,
  type McpScope,
  type McpServerInputDto,
  type McpServerViewDto,
  type McpToolInfoDto,
  type McpTransport,
} from "@/lib/mcpApi"
import {
  formatArgsInput,
  hasEnvRef,
  looksLikePlaintextSecret,
  mcpAgentDotClass,
  mcpAgentLabel,
  mcpScopeSummary,
  mcpTransportLabel,
  parseArgsInput,
  suggestEnvVarName,
} from "@/lib/mcpManager"
import { convertDraftSecretsToEnvRefs, parseMcpPaste, type ParsedMcpDraft } from "@/lib/mcpPasteParser"
import { useToast } from "@/components/ui/Toast"
import { Icon, type IconName } from "@/icons"
import { DURATION, EASE, Presence, m } from "@/motion"
import { Button, ConfirmDialog, IconButton, Input, StatusPill, Switch, Tabs } from "@/ui"
import { McpScopeToolsTab } from "./McpScopeToolsTab"

interface KvPair {
  id: number
  key: string
  value: string
}

export type DrawerTab = "config" | "scope" | "diff"

function toPairs(record: Record<string, string>): KvPair[] {
  return Object.entries(record).map(([key, value], idx) => ({ id: idx + 1, key, value }))
}

function pairsToRecord(pairs: readonly KvPair[]): Record<string, string> {
  const out: Record<string, string> = {}
  for (const p of pairs) {
    const k = p.key.trim()
    if (k) out[k] = p.value.trim()
  }
  return out
}

function serverIcon(server: McpServerViewDto | null, transport: McpTransport): { name: IconName; tone: string } {
  if (server?.builtin) return { name: "search", tone: "bg-jn-primary-soft text-jn-primary-ink" }
  if (transport === "http" || transport === "sse") return { name: "globe", tone: "bg-jn-info-soft text-jn-info" }
  return { name: "terminal", tone: "bg-jn-well text-jn-text-2" }
}

/**
 * 右侧上层浮层抽屉（M-02 / M-04）：承载新增/编辑 MCP 配置、8 Agent 分发勾选、
 * 手动改动冲突处理，以及同抽屉「改动预览 Diff」页签，不挤压底层列表布局。
 */
export function McpDetailDrawer({
  open,
  initialTab = "config",
  server,
  agents,
  projects,
  hub,
  backupDir,
  onClose,
  onChanged,
}: {
  open: boolean
  initialTab?: DrawerTab
  server: McpServerViewDto | null
  agents: readonly McpAgentMetaDto[]
  projects: readonly McpProjectEntryDto[]
  hub: McpHubStateDto | null
  backupDir: string
  onClose: () => void
  onChanged: () => void
}) {
  const { t } = useI18n()
  const toast = useToast()
  const isNew = server === null
  const isBuiltin = server?.builtin ?? false

  const [tab, setTab] = useState<DrawerTab>(initialTab)
  const [name, setName] = useState("")
  const [transport, setTransport] = useState<McpTransport>("stdio")
  const [command, setCommand] = useState("")
  const [argsText, setArgsText] = useState("")
  const [cwd, setCwd] = useState("")
  const [url, setUrl] = useState("")
  const [note, setNote] = useState("")
  const [enabled, setEnabled] = useState(true)
  const [envPairs, setEnvPairs] = useState<KvPair[]>([])
  const [headerPairs, setHeaderPairs] = useState<KvPair[]>([])
  const [selectedAgents, setSelectedAgents] = useState<Set<string>>(new Set())
  const [scope, setScope] = useState<McpScope>("global")
  const [projectDirs, setProjectDirs] = useState<string[]>([])
  const [hubMode, setHubMode] = useState<McpHubMode>("auto")
  const [disabledTools, setDisabledTools] = useState<string[]>([])
  const [tools, setTools] = useState<McpToolInfoDto[]>([])
  const [nextPairId, setNextPairId] = useState(100)

  const [diffPlan, setDiffPlan] = useState<McpDiffPlanDto | null>(null)
  const [diffLoading, setDiffLoading] = useState(false)
  const [diffError, setDiffError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const [resolving, setResolving] = useState<string | null>(null)
  const [confirmDelete, setConfirmDelete] = useState(false)

  const [pasteOpen, setPasteOpen] = useState(false)
  const [pasteText, setPasteText] = useState("")
  const [pasteError, setPasteError] = useState<string | null>(null)
  const [parsedDrafts, setParsedDrafts] = useState<ParsedMcpDraft[]>([])
  const [activeDraftIdx, setActiveDraftIdx] = useState(0)

  useEffect(() => {
    if (!open) return
    setTab(initialTab)
    setConfirmDelete(false)
    setDiffError(null)
    setPasteOpen(false)
    setPasteText("")
    setPasteError(null)
    setParsedDrafts([])
    setActiveDraftIdx(0)
    if (server) {
      setName(server.name)
      setTransport(server.transport)
      setCommand(server.command)
      setArgsText(formatArgsInput(server.args))
      setCwd(server.cwd)
      setUrl(server.url)
      setNote(server.note)
      setEnabled(server.enabled)
      setEnvPairs(toPairs(server.env))
      setHeaderPairs(toPairs(server.headers))
      setSelectedAgents(new Set(server.targets.filter((t) => t.selected).map((t) => t.agent)))
      setScope(server.scope)
      setProjectDirs([...server.project_dirs])
      setHubMode(server.hub_mode)
      setDisabledTools([...server.disabled_tools])
      setTools([...server.cached_tools])
    } else {
      setName("")
      setTransport("stdio")
      setCommand("npx")
      setArgsText("")
      setCwd("")
      setUrl("")
      setNote("")
      setEnabled(true)
      setEnvPairs([])
      setHeaderPairs([])
      setSelectedAgents(new Set(["claude-code"]))
      setScope("global")
      setProjectDirs([])
      setHubMode("auto")
      setDisabledTools([])
      setTools([])
    }
  }, [open, server, initialTab])

  useEffect(() => {
    if (!open) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !confirmDelete) onClose()
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [open, confirmDelete, onClose])

  const envRecord = useMemo(() => pairsToRecord(envPairs), [envPairs])
  const headerRecord = useMemo(() => pairsToRecord(headerPairs), [headerPairs])
  const parsedArgs = useMemo(() => parseArgsInput(argsText), [argsText])

  const usesEnvRefs = useMemo(() => {
    return (
      Object.values(envRecord).some(hasEnvRef) ||
      Object.values(headerRecord).some(hasEnvRef) ||
      parsedArgs.some(hasEnvRef) ||
      hasEnvRef(url)
    )
  }, [envRecord, headerRecord, parsedArgs, url])

  const plaintextErrors = useMemo(() => {
    const issues: string[] = []
    for (const p of envPairs) {
      if (p.key.trim() && looksLikePlaintextSecret(p.key, p.value)) {
        const envRef = `\${${suggestEnvVarName(p.key)}}`
        issues.push(t("环境变量 {key} 含明文密钥，请改用 {envRef}", { key: p.key.trim(), envRef }))
      }
    }
    for (const p of headerPairs) {
      if (p.key.trim() && looksLikePlaintextSecret(p.key, p.value)) {
        const envRef = `\${${suggestEnvVarName(p.key)}}`
        issues.push(t("请求头 {key} 含明文密钥，请改用 {envRef}", { key: p.key.trim(), envRef }))
      }
    }
    return issues
  }, [envPairs, headerPairs, t])

  const draftInput: McpServerInputDto = useMemo(
    () => ({
      name: name.trim(),
      transport,
      command: command.trim(),
      args: parsedArgs,
      cwd: cwd.trim(),
      env: transport === "stdio" ? envRecord : {},
      url: url.trim(),
      headers: transport === "stdio" ? {} : headerRecord,
      enabled,
      note: note.trim(),
      targets: [...selectedAgents],
      scope,
      project_dirs: scope === "project" ? projectDirs : [],
      hub_mode: hubMode,
      disabled_tools: disabledTools,
    }),
    [name, transport, command, parsedArgs, cwd, envRecord, url, headerRecord, enabled, note, selectedAgents, scope, projectDirs, hubMode, disabledTools],
  )

  const formReady = useMemo(() => {
    if (!draftInput.name || plaintextErrors.length > 0) return false
    if (draftInput.scope === "project" && draftInput.project_dirs.length === 0) return false
    if (isBuiltin) return true
    if (draftInput.transport === "stdio") return draftInput.command.length > 0
    return /^https?:\/\//i.test(draftInput.url)
  }, [draftInput, isBuiltin, plaintextErrors.length])

  useEffect(() => {
    if (!open || !formReady) {
      setDiffPlan(null)
      setDiffError(null)
      return
    }
    let stale = false
    const timer = window.setTimeout(() => {
      setDiffLoading(true)
      mcpApi
        .previewDiff(draftInput)
        .then((plan) => {
          if (!stale) {
            setDiffPlan(plan)
            setDiffError(null)
          }
        })
        .catch((err: unknown) => {
          if (!stale) {
            setDiffPlan(null)
            setDiffError(err instanceof Error ? err.message : String(err))
          }
        })
        .finally(() => {
          if (!stale) setDiffLoading(false)
        })
    }, 180)
    return () => {
      stale = true
      window.clearTimeout(timer)
    }
  }, [open, formReady, draftInput])

  const toggleAgent = (agentId: string) => {
    setSelectedAgents((prev) => {
      const next = new Set(prev)
      if (next.has(agentId)) next.delete(agentId)
      else next.add(agentId)
      return next
    })
  }

  const addPair = (kind: "env" | "header") => {
    const id = nextPairId
    setNextPairId((n) => n + 1)
    if (kind === "env") setEnvPairs((list) => [...list, { id, key: "", value: "" }])
    else setHeaderPairs((list) => [...list, { id, key: "Authorization", value: "Bearer ${MCP_API_KEY}" }])
  }

  const updatePair = (kind: "env" | "header", id: number, field: "key" | "value", value: string) => {
    const setter = kind === "env" ? setEnvPairs : setHeaderPairs
    setter((list) => list.map((p) => (p.id === id ? { ...p, [field]: value } : p)))
  }

  const removePair = (kind: "env" | "header", id: number) => {
    const setter = kind === "env" ? setEnvPairs : setHeaderPairs
    setter((list) => list.filter((p) => p.id !== id))
  }

  const applyParsedDraft = (draft: ParsedMcpDraft) => {
    if (isNew && draft.name) setName(draft.name)
    setTransport(draft.transport)
    if (draft.transport === "stdio") {
      setCommand(draft.command)
      setArgsText(formatArgsInput(draft.args))
      setCwd(draft.cwd)
      setEnvPairs(toPairs(draft.env))
      setUrl("")
      setHeaderPairs([])
    } else {
      setUrl(draft.url)
      setHeaderPairs(toPairs(draft.headers))
      setCommand("")
      setArgsText("")
      setCwd("")
      setEnvPairs([])
    }
    setNextPairId((n) => n + 20)
  }

  const runSmartParse = (raw: string, silentOnFail = false): boolean => {
    const res = parseMcpPaste(raw)
    if (!res.ok) {
      if (!silentOnFail) setPasteError(res.error)
      setParsedDrafts([])
      return false
    }
    setPasteError(null)
    setParsedDrafts(res.drafts)
    setActiveDraftIdx(0)
    const first = res.drafts[0]
    applyParsedDraft(first)
    const label = first.name || (first.transport === "stdio" ? first.command : first.url)
    toast.success(
      res.drafts.length > 1
        ? t("已识别 {count} 个配置，已填入「{label}」", { count: res.drafts.length, label })
        : t("已自动识别并填入「{label}」", { label }),
      first.plaintextKeys.length > 0
        ? t("检测到 {count} 处明文或占位密钥，请转为 {ref} 引用", { count: first.plaintextKeys.length, ref: `\${${t("变量名", undefined, "mcp.ref")}}` })
        : first.transport === "stdio"
          ? t("已拆分启动命令、参数与环境变量")
          : t("已识别为远程 {transport} 配置", { transport: first.transport.toUpperCase() }),
    )
    if (res.drafts.length === 1 && first.plaintextKeys.length === 0) {
      setPasteOpen(false)
    } else {
      setPasteOpen(true)
    }
    return true
  }

  const handleClipboardRecognize = async () => {
    try {
      const text = await navigator.clipboard.readText()
      if (!text.trim()) {
        setPasteOpen(true)
        setPasteError(t("剪贴板为空，请直接在下方粘贴官方 JSON 配置"))
        return
      }
      setPasteText(text)
      if (!runSmartParse(text)) setPasteOpen(true)
    } catch {
      setPasteOpen(true)
      setPasteError(t("未能自动读取剪贴板，请直接按 Ctrl+V 粘贴到下方文本框"))
    }
  }

  const handleSave = async () => {
    if (!formReady) return
    setSaving(true)
    try {
      const res = await mcpApi.save(draftInput)
      const written = res.outcomes.filter((o) => o.status === "add" || o.status === "update" || o.status === "removed").length
      const skippedModified = res.outcomes.filter((o) => o.status === "user_modified").length
      toast.success(
        isNew ? t("已添加 {name}", { name: res.server.name }) : t("已保存 {name}", { name: res.server.name }),
        skippedModified > 0
          ? t("已同步 {written} 处，跳过 {skipped} 处手动修改的配置", { written, skipped: skippedModified })
          : written > 0
            ? t("已备份并同步 {count} 个配置文件", { count: written })
            : t("库内配置已更新"),
      )
      onChanged()
      onClose()
    } catch (err) {
      toast.danger(t("保存失败"), err instanceof Error ? err.message : String(err))
    } finally {
      setSaving(false)
    }
  }

  const handleResolve = async (agentId: string, action: "overwrite" | "release") => {
    if (!server) return
    setResolving(`${agentId}:${action}`)
    try {
      await mcpApi.resolveTarget(server.name, agentId, action)
      toast.success(
        action === "overwrite"
          ? t("已覆盖同步 {agent}", { agent: mcpAgentLabel(agentId) })
          : t("已交还 {agent}", { agent: mcpAgentLabel(agentId) }),
        action === "overwrite" ? t("写入前已自动备份原配置") : t("已停止同步该工具，原配置文件保持不变"),
      )
      onChanged()
    } catch (err) {
      toast.danger(t("处理失败"), err instanceof Error ? err.message : String(err))
    } finally {
      setResolving(null)
    }
  }

  const handleDelete = async () => {
    if (!server || isBuiltin) return
    setSaving(true)
    try {
      await mcpApi.remove(server.name)
      toast.success(t("已移除 {name}", { name: server.name }), t("已撤回 Jolu 写入的条目（手动修改过的配置已保留）"))
      setConfirmDelete(false)
      onChanged()
      onClose()
    } catch (err) {
      toast.danger(t("移除失败"), err instanceof Error ? err.message : String(err))
    } finally {
      setSaving(false)
    }
  }

  const targetByAgent = useMemo(() => {
    const map = new Map<string, McpServerViewDto["targets"][number]>()
    for (const t of server?.targets ?? []) map.set(t.agent, t)
    return map
  }, [server])

  const attentionTargets = useMemo(
    () => (server?.targets ?? []).filter((t) => t.status === "user_modified" || t.status === "foreign_conflict"),
    [server],
  )

  const iconMeta = serverIcon(server, transport)
  const writeCount = diffPlan?.write_count ?? 0
  const changedAgentNames = (diffPlan?.changes ?? []).map((c) => mcpAgentLabel(c.agent))
  const scopeMeta = mcpScopeSummary({ scope, project_dirs: projectDirs })
  const hubEnabled = hub?.enabled ?? false
  const hubAgentIds = useMemo(
    () => new Set((hub?.agents ?? []).filter((a) => a.enabled).map((a) => a.agent)),
    [hub],
  )
  const enabledToolsCount = tools.length > 0
    ? Math.max(0, tools.length - disabledTools.filter((d) => tools.some((t) => t.name === d)).length)
    : 0
  const scopeTabLabel = tools.length > 0 ? t("范围与子工具 ({enabled}/{total})", { enabled: enabledToolsCount, total: tools.length }) : t("范围与子工具")

  const drawerContent = (
    <Presence>
      {open && (
        <div className="fixed inset-0 z-50" role="dialog" aria-modal="true" aria-label={isNew ? t("添加 MCP 工具") : t("配置 {name}", { name: server.name })}>
          <m.div
            key="mcp-scrim"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: DURATION.feedback, ease: EASE.standard }}
            onClick={onClose}
            className="fixed inset-0 bg-jn-inverse/20 backdrop-blur-[1px]"
          />
          <m.aside
            key="mcp-sheet"
            initial={{ opacity: 0, x: 24 }}
            animate={{ opacity: 1, x: 0 }}
            exit={{ opacity: 0, x: 24 }}
            transition={{ duration: DURATION.slide, ease: EASE.standard }}
            className="fixed top-4 right-4 bottom-4 z-10 flex w-[min(540px,calc(100vw-32px))] flex-col overflow-hidden rounded-[24px] border border-jn-line bg-jn-surface shadow-2xl"
          >
            {/* 顶栏 */}
            <header className="flex shrink-0 flex-col gap-3.5 border-b border-jn-line px-[22px] pt-[18px] pb-3.5">
              <div className="flex items-center justify-between gap-3">
                <div className="flex min-w-0 items-center gap-2.5">
                  <span aria-hidden className={cn("grid size-9 shrink-0 place-items-center rounded-[12px]", iconMeta.tone)}>
                    <Icon name={iconMeta.name} size="md" />
                  </span>
                  <div className="flex min-w-0 flex-col gap-0.5">
                    <div className="flex items-center gap-2">
                      <h2 className="truncate text-[16px] font-bold text-jn-text">
                        {isNew ? t("添加 MCP 工具") : server.name}
                      </h2>
                      <StatusPill tone={scopeMeta.isProject ? "info" : transport === "stdio" ? "neutral" : "info"}>
                        {scopeMeta.isProject ? scopeMeta.label : mcpTransportLabel({ builtin: isBuiltin, transport })}
                      </StatusPill>
                    </div>
                    <p className="truncate text-[11.5px] text-jn-text-3">
                      {isNew
                        ? t("一处配置，支持全局 / 项目分发与网关汇聚")
                        : tab === "diff"
                          ? t("即将同步 {count} 个配置文件", { count: writeCount })
                          : server.note || t("MCP 配置条目")}
                    </p>
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-2.5">
                  <Switch checked={enabled} onChange={setEnabled} aria-label={t("启用此 MCP 工具")} />
                  <IconButton kind="ghost" size="sm" icon="close" label={t("关闭抽屉")} onClick={onClose} />
                </div>
              </div>

              <div className="flex items-center">
                <Tabs
                  style="segment"
                  value={tab}
                  onChange={setTab}
                  items={[
                    { key: "config", label: t("连接与分发") },
                    { key: "scope", label: scopeTabLabel },
                    { key: "diff", label: t("改动预览 ({count})", { count: writeCount }) },
                  ]}
                />
              </div>
            </header>

            {/* 主体 */}
            <div className="flex min-h-0 flex-1 flex-col gap-3.5 overflow-y-auto px-[22px] py-4">
              {tab === "config" ? (
                <>
                  {/* 快速粘贴识别官方 JSON / 命令（仅非内置条目显示） */}
                  {!isBuiltin && (
                    <section className="flex flex-col gap-2.5 rounded-[16px] bg-jn-well px-4 py-3">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex min-w-0 items-center gap-2">
                          <Icon name="file" size="sm" className="shrink-0 text-jn-primary-ink" />
                          <div className="flex min-w-0 flex-col">
                            <span className="text-xs font-semibold text-jn-text">{t("粘贴官方 JSON 快速填入")}</span>
                            <span className="truncate text-[11px] text-jn-text-3">{t("支持 mcpServers JSON、单条对象或 claude mcp add 命令")}</span>
                          </div>
                        </div>
                        <div className="flex shrink-0 items-center gap-1.5">
                          <Button kind="soft" size="sm" icon="copy" onClick={() => void handleClipboardRecognize()}>
                            {t("剪贴板识别")}
                          </Button>
                          <Button
                            kind="ghost"
                            size="sm"
                            onClick={() => {
                              setPasteOpen((v) => !v)
                              setPasteError(null)
                            }}
                          >
                            {pasteOpen ? t("收起") : t("粘贴框")}
                          </Button>
                        </div>
                      </div>

                      {pasteOpen && (
                        <div className="flex flex-col gap-2">
                          <textarea
                            rows={4}
                            value={pasteText}
                            onChange={(e) => {
                              setPasteText(e.target.value)
                              if (pasteError) setPasteError(null)
                            }}
                            onPaste={(e) => {
                              const pasted = e.clipboardData.getData("text")
                              if (pasted.trim()) {
                                e.preventDefault()
                                setPasteText(pasted)
                                runSmartParse(pasted)
                              }
                            }}
                            placeholder={t('直接 Ctrl+V 粘贴即可自动识别，例如：\n{"mcpServers":{"context7":{"command":"npx","args":["-y","@upstash/context7-mcp"]}}}')}
                            aria-label={t("粘贴 MCP JSON 配置")}
                            className="w-full resize-none rounded-[12px] border border-jn-line bg-jn-surface p-2.5 font-mono text-[11.5px] leading-relaxed text-jn-text placeholder:text-jn-text-3 focus:border-jn-primary focus:outline-none"
                          />
                          {pasteError && (
                            <span className="text-[11px] text-jn-danger">{pasteError}</span>
                          )}
                          {parsedDrafts.length > 1 && (
                            <div className="flex flex-wrap items-center gap-1.5">
                              <span className="text-[11px] text-jn-text-3">{t("检测到 {count} 条，点击切换：", { count: parsedDrafts.length })}</span>
                              {parsedDrafts.map((d, idx) => (
                                <button
                                  key={`${d.name}-${idx}`}
                                  type="button"
                                  onClick={() => {
                                    setActiveDraftIdx(idx)
                                    applyParsedDraft(d)
                                  }}
                                  className={cn(
                                    "rounded-full px-2.5 py-0.5 font-mono text-[11px] font-semibold transition-colors",
                                    idx === activeDraftIdx
                                      ? "bg-jn-primary text-jn-on-primary"
                                      : "bg-jn-surface text-jn-text-2 hover:text-jn-text",
                                  )}
                                >
                                  {d.name || t("条目 {index}", { index: idx + 1 })}
                                </button>
                              ))}
                            </div>
                          )}
                          <div className="flex items-center justify-between gap-2">
                            {parsedDrafts[activeDraftIdx]?.plaintextKeys.length ? (
                              <Button
                                kind="soft"
                                size="sm"
                                onClick={() => {
                                  const fixed = convertDraftSecretsToEnvRefs(parsedDrafts[activeDraftIdx])
                                  setParsedDrafts((list) => list.map((item, i) => (i === activeDraftIdx ? fixed : item)))
                                  applyParsedDraft(fixed)
                                  if (parsedDrafts.length === 1) setPasteOpen(false)
                                  toast.success(t("已转为环境变量引用"), t("请在系统环境变量中配置对应真实密钥"))
                                }}
                              >
                                {t("一键转为 {ref} 引用", { ref: `\${${t("变量")}}` })}
                              </Button>
                            ) : (
                              <span className="text-[11px] text-jn-text-3">{t("粘贴后自动拆分并填入下方表单")}</span>
                            )}
                            <Button
                              kind="primary"
                              size="sm"
                              disabled={!pasteText.trim()}
                              onClick={() => runSmartParse(pasteText)}
                            >
                              {t("识别并填入")}
                            </Button>
                          </div>
                        </div>
                      )}
                    </section>
                  )}

                  {/* 分组 1：连接配置 */}
                  <section className="flex flex-col gap-3 rounded-[18px] bg-jn-well p-4">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[13px] font-semibold text-jn-text">{t("连接配置")}</span>
                      {!isBuiltin && (
                        <div className="inline-flex items-center gap-0.5 rounded-full bg-jn-surface p-0.5" role="radiogroup" aria-label={t("连接方式", undefined, "mcp.transport")}>
                          {(["stdio", "http", "sse"] as const).map((kind) => {
                            const active = transport === kind
                            return (
                              <button
                                key={kind}
                                type="button"
                                role="radio"
                                aria-checked={active}
                                onClick={() => setTransport(kind)}
                                className={cn(
                                  "rounded-full px-2.5 py-1 text-[11px] font-semibold transition-colors",
                                  active ? "bg-jn-primary-soft text-jn-primary-ink" : "text-jn-text-3 hover:text-jn-text",
                                )}
                              >
                                {kind === "stdio" ? "stdio" : kind.toUpperCase()}
                              </button>
                            )
                          })}
                        </div>
                      )}
                    </div>

                    {isNew && (
                      <div className="flex flex-col gap-1">
                        <label htmlFor="mcp-name-input" className="text-[11.5px] font-medium text-jn-text-2">{t("名称（英文标识）")}</label>
                        <Input
                          id="mcp-name-input"
                          size="md"
                          value={name}
                          onChange={(e) => setName(e.target.value)}
                          onPaste={(e) => {
                            const text = e.clipboardData.getData("text").trim()
                            if (text.startsWith("{") || text.startsWith('"') || text.startsWith("```") || text.startsWith("claude mcp add")) {
                              e.preventDefault()
                              setPasteText(text)
                              runSmartParse(text)
                            }
                          }}
                          placeholder={t("例如 context7、playwright（也可直接粘贴官方 JSON）")}
                          className="bg-jn-surface font-mono text-xs"
                        />
                      </div>
                    )}

                    {isBuiltin ? (
                      <div className="flex flex-col gap-1">
                        <span className="text-[11.5px] font-medium text-jn-text-2">{t("内置启动命令")}</span>
                        <div className="truncate rounded-[12px] border border-jn-line bg-jn-surface px-3 py-2 font-mono text-[11.5px] text-jn-text-2">
                          {command} {argsText}
                        </div>
                      </div>
                    ) : transport === "stdio" ? (
                      <>
                        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                          <div className="flex flex-col gap-1">
                            <label htmlFor="mcp-cmd-input" className="text-[11.5px] font-medium text-jn-text-2">{t("启动命令")}</label>
                            <Input
                              id="mcp-cmd-input"
                              size="md"
                              value={command}
                              onChange={(e) => setCommand(e.target.value)}
                              placeholder="npx / uvx / node"
                              className="bg-jn-surface font-mono text-xs"
                            />
                          </div>
                          <div className="flex flex-col gap-1">
                            <label htmlFor="mcp-args-input" className="text-[11.5px] font-medium text-jn-text-2">{t("启动参数")}</label>
                            <Input
                              id="mcp-args-input"
                              size="md"
                              value={argsText}
                              onChange={(e) => setArgsText(e.target.value)}
                              placeholder="-y @playwright/mcp@latest"
                              className="bg-jn-surface font-mono text-xs"
                            />
                          </div>
                        </div>

                        <KvEditor
                          title={t("环境变量（仅支持引用）")}
                          keyPlaceholder="POSTGRES_URL"
                          valPlaceholder="${LOCAL_PG_URL}"
                          pairs={envPairs}
                          onAdd={() => addPair("env")}
                          onUpdate={(id, f, v) => updatePair("env", id, f, v)}
                          onRemove={(id) => removePair("env", id)}
                        />
                      </>
                    ) : (
                      <>
                        <div className="flex flex-col gap-1">
                          <label htmlFor="mcp-url-input" className="text-[11.5px] font-medium text-jn-text-2">{t("服务地址")}</label>
                          <Input
                            id="mcp-url-input"
                            size="md"
                            value={url}
                            onChange={(e) => setUrl(e.target.value)}
                            placeholder="https://mcp.context7.com/mcp"
                            className="bg-jn-surface font-mono text-xs"
                          />
                        </div>

                        <KvEditor
                          title={t("请求头（环境变量引用）")}
                          keyPlaceholder="Authorization"
                          valPlaceholder="Bearer ${CONTEXT7_API_KEY}"
                          pairs={headerPairs}
                          onAdd={() => addPair("header")}
                          onUpdate={(id, f, v) => updatePair("header", id, f, v)}
                          onRemove={(id) => removePair("header", id)}
                        />
                      </>
                    )}

                    <div className="flex flex-col gap-1">
                      <label htmlFor="mcp-note-input" className="text-[11.5px] font-medium text-jn-text-2">{t("用途说明（可选）")}</label>
                      <Input
                        id="mcp-note-input"
                        size="md"
                        value={note}
                        onChange={(e) => setNote(e.target.value)}
                        placeholder={t("简短说明此工具的用途")}
                        className="bg-jn-surface text-xs"
                      />
                    </div>

                    {plaintextErrors.length > 0 ? (
                      <div role="alert" className="flex flex-col gap-1 rounded-[12px] bg-jn-warning-soft px-3 py-2 text-[11.5px] text-jn-warning">
                        {plaintextErrors.map((msg) => <span key={msg}>{msg}</span>)}
                      </div>
                    ) : (
                      <p className="text-[11px] text-jn-text-3">{t("凭证仅保存 {ref} 引用，禁止写入明文密钥。", { ref: `\${${t("变量名", undefined, "mcp.ref")}}` })}</p>
                    )}
                  </section>

                  {/* 冲突处理卡片（仅当存在手动改动或外部同名时出现） */}
                  {attentionTargets.length > 0 && (
                    <section className="flex flex-col gap-2 rounded-[18px] bg-jn-warning-soft/70 p-3.5">
                      <div className="flex items-center gap-1.5 text-xs font-semibold text-jn-warning">
                        <Icon name="warning" size="sm" />
                        <span>{t("有 {count} 处本机配置需你确认", { count: attentionTargets.length })}</span>
                      </div>
                      {attentionTargets.map((tgt) => (
                        <div key={tgt.agent} className="flex flex-wrap items-center justify-between gap-2 rounded-[12px] bg-jn-surface px-3 py-2">
                          <div className="flex min-w-0 flex-col">
                            <span className="text-xs font-semibold text-jn-text">
                              {mcpAgentLabel(tgt.agent)} · {tgt.status === "user_modified" ? t("有手动改动") : t("外部同名条目")}
                            </span>
                            <span className="truncate font-mono text-[11px] text-jn-text-3">{tgt.path}</span>
                          </div>
                          <div className="flex items-center gap-1.5">
                            <Button
                              size="sm"
                              kind="ghost"
                              loading={resolving === `${tgt.agent}:release`}
                              disabled={resolving !== null}
                              onClick={() => void handleResolve(tgt.agent, "release")}
                            >
                              {t("交还用户")}
                            </Button>
                            <Button
                              size="sm"
                              kind="soft"
                              loading={resolving === `${tgt.agent}:overwrite`}
                              disabled={resolving !== null}
                              onClick={() => void handleResolve(tgt.agent, "overwrite")}
                            >
                              {t("覆盖同步")}
                            </Button>
                          </div>
                        </div>
                      ))}
                    </section>
                  )}

                  {/* 分组 2：分发到 Agent（两列轻触感卡片） */}
                  <section className="flex flex-col gap-2.5 rounded-[18px] bg-jn-well p-4">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[13px] font-semibold text-jn-text">{t("分发到 Agent")}</span>
                      <span className="text-[11.5px] font-medium text-jn-text-3">
                        {t("已选 {selected} / {total} · {scope}", {
                          selected: selectedAgents.size,
                          total: agents.length,
                          scope: scopeMeta.isProject ? scopeMeta.label : t("全局生效"),
                        })}
                      </span>
                    </div>
                    <div className="grid grid-cols-2 gap-2">
                      {agents.map((agent) => {
                        const checked = selectedAgents.has(agent.id)
                        const viaHub = hubEnabled && hubMode === "auto" && hubAgentIds.has(agent.id)
                        // 没有项目级 MCP 文件的 Agent（WorkBuddy、与 Qoder 共用文件的 Qoder CN）在项目范围不可选
                        const projectBlocked = scope === "project" && !agent.supports_project
                        const envBlocked = !projectBlocked && !viaHub && usesEnvRefs && !agent.supports_env_refs
                        const sseBlocked = !projectBlocked && !viaHub && transport === "sse" && !agent.supports_sse
                        const blocked = projectBlocked || envBlocked || sseBlocked
                        const blockedLabel = projectBlocked ? t("不支持项目") : envBlocked ? t("不支持变量") : t("不支持 SSE")
                        const blockedReason = projectBlocked
                          ? (agent.project_note ?? t("该 Agent 没有项目级 MCP 配置文件"))
                          : envBlocked
                            ? t("不支持环境变量引用，为防写入明文已禁用")
                            : t("不支持 SSE 传输")
                        const liveTarget = targetByAgent.get(agent.id)
                        const hasIssue = !viaHub && (liveTarget?.status === "user_modified" || liveTarget?.status === "foreign_conflict")
                        return (
                          <button
                            key={agent.id}
                            type="button"
                            disabled={blocked}
                            onClick={() => toggleAgent(agent.id)}
                            title={blocked ? blockedReason : agent.config_path}
                            className={cn(
                              "flex h-[42px] items-center justify-between gap-2 rounded-[12px] px-3 text-left transition-colors",
                              blocked
                                ? "cursor-not-allowed bg-jn-stage text-jn-text-3"
                                : "bg-jn-surface hover:bg-jn-surface/85",
                            )}
                          >
                            <span className="flex min-w-0 items-center gap-2">
                              <span
                                aria-hidden
                                className={cn("size-2 shrink-0 rounded-full", blocked ? "bg-jn-track" : mcpAgentDotClass(agent.id))}
                              />
                              <span className={cn("truncate text-[12.5px]", blocked ? "font-medium text-jn-text-3" : checked ? "font-semibold text-jn-text" : "font-medium text-jn-text-2")}>
                                {agent.label}
                              </span>
                            </span>
                            {blocked ? (
                              <span className="shrink-0 text-[10.5px] font-medium text-jn-text-3">
                                {blockedLabel}
                              </span>
                            ) : hasIssue ? (
                              <span className="shrink-0 text-[10.5px] font-semibold text-jn-warning">{t("待确认")}</span>
                            ) : checked ? (
                              <span className="grid size-[18px] shrink-0 place-items-center rounded-full bg-jn-primary text-jn-on-primary">
                                <Icon name="check" size="xs" />
                              </span>
                            ) : (
                              <span className="size-[18px] shrink-0 rounded-full border-[1.5px] border-jn-line" />
                            )}
                          </button>
                        )
                      })}
                    </div>
                  </section>

                  {/* 分组 3：单行改动摘要入口 */}
                  <button
                    type="button"
                    disabled={!formReady}
                    onClick={() => setTab("diff")}
                    className="flex items-center justify-between gap-2 rounded-[16px] bg-jn-well px-4 py-3 text-left transition-colors hover:bg-jn-primary-wash/60 disabled:opacity-60"
                  >
                    <span className="flex min-w-0 items-center gap-2">
                      <Icon name="shield" size="sm" className="shrink-0 text-jn-primary-ink" />
                      <span className="truncate text-xs font-medium text-jn-text-2">
                        {diffLoading
                          ? t("正在计算写入改动…")
                          : writeCount > 0
                            ? changedAgentNames.length > 2
                              ? t("将更新 {agents} 等 {count} 个（写入前自动备份）", { agents: changedAgentNames.slice(0, 2).join(t("、")), count: writeCount })
                              : t("将更新 {agents}（写入前自动备份）", { agents: changedAgentNames.join(t("、")) })
                            : hubEnabled && hubMode === "auto"
                              ? t("汇聚模式热更新生效，无需重写配置文件")
                              : t("当前无配置文件改动")}
                      </span>
                    </span>
                    <span className="shrink-0 text-xs font-semibold text-jn-primary-ink">{t("查看 Diff ›")}</span>
                  </button>
                </>
              ) : tab === "scope" ? (
                <McpScopeToolsTab
                  serverName={name.trim()}
                  isNew={isNew}
                  hubEnabled={hubEnabled}
                  scope={scope}
                  onScopeChange={(next) => {
                    setScope(next)
                    if (next === "project" && projectDirs.length === 0 && projects.length > 0) {
                      setProjectDirs([projects[0].path])
                    }
                  }}
                  projectDirs={projectDirs}
                  onProjectDirsChange={setProjectDirs}
                  knownProjects={projects}
                  hubMode={hubMode}
                  onHubModeChange={setHubMode}
                  tools={tools}
                  onToolsChange={setTools}
                  disabledTools={disabledTools}
                  onDisabledToolsChange={setDisabledTools}
                  runtimeError={server?.runtime_error ?? null}
                  onReload={onChanged}
                />
              ) : (
                /* 页签 2：改动预览 Diff（M-04） */
                <>
                  <div className="flex items-center gap-2 rounded-[14px] bg-jn-primary-soft px-3.5 py-2.5 text-xs font-semibold text-jn-primary-ink">
                    <Icon name="shield" size="sm" className="shrink-0" />
                    <span className="min-w-0 truncate">{t("写入前自动备份至 {dir}，可随时还原", { dir: backupDir })}</span>
                  </div>

                  {diffError && (
                    <div role="alert" className="rounded-[14px] bg-jn-danger-soft px-3.5 py-2.5 text-xs text-jn-danger">
                      {diffError}
                    </div>
                  )}

                  {!diffLoading && diffPlan && diffPlan.changes.length === 0 && (
                    <div className="rounded-[16px] bg-jn-well p-4 text-xs text-jn-text-3">
                      {t("本次保存不会改写任何本机 Agent 配置文件（仅更新库内信息或所有目标均已一致）。")}
                    </div>
                  )}

                  {diffPlan?.changes.map((item) => (
                    <section key={item.agent} className="flex flex-col gap-2.5 rounded-[18px] bg-jn-well p-4">
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex min-w-0 items-center gap-2">
                          <span aria-hidden className={cn("size-2 shrink-0 rounded-full", mcpAgentDotClass(item.agent))} />
                          <span className="text-[12.5px] font-semibold text-jn-text">{mcpAgentLabel(item.agent)}</span>
                          <span className="truncate font-mono text-[11px] text-jn-text-3">{item.diff?.path}</span>
                        </div>
                        <StatusPill tone={item.action === "remove" ? "warning" : "success"}>
                          {item.action === "add" ? t("新增") : item.action === "remove" ? t("移除") : item.agent === "codex" ? t("TOML 同步") : t("更新")}
                        </StatusPill>
                      </div>
                      <pre className="flex flex-col gap-0.5 overflow-x-auto rounded-[12px] bg-jn-stage p-2.5 font-mono text-[11px] leading-[1.6]">
                        {(item.diff?.lines ?? []).map((line, i) => (
                          <code
                            key={i}
                            className={cn(
                              "block rounded px-2 py-0.5 whitespace-pre",
                              line.op === "+" && "bg-jn-primary-wash font-semibold text-jn-primary-ink",
                              line.op === "-" && "bg-jn-danger-soft text-jn-danger",
                              line.op === " " && "text-jn-text-3",
                              line.op === "…" && "italic text-jn-text-3",
                            )}
                          >
                            {line.op === "…" ? `… ${line.text}` : `${line.op} ${line.text}`}
                          </code>
                        ))}
                      </pre>
                    </section>
                  ))}

                  {diffPlan && diffPlan.skipped.length > 0 && (
                    <section className="flex flex-col gap-1.5 rounded-[16px] bg-jn-well px-4 py-3 text-[11.5px]">
                      {diffPlan.skipped.map((s) => (
                        <div key={s.agent} className="flex items-center justify-between gap-2">
                          <span className={s.action === "unchanged" ? "text-jn-text-3" : "font-medium text-jn-text-2"}>
                            {mcpAgentLabel(s.agent)} · {s.reason ?? s.action}
                          </span>
                        </div>
                      ))}
                    </section>
                  )}
                </>
              )}
            </div>

            {/* 底部固定栏 */}
            <footer className="flex h-[62px] shrink-0 items-center justify-between gap-3 border-t border-jn-line px-[22px]">
              {!isNew && !isBuiltin ? (
                <button
                  type="button"
                  onClick={() => setConfirmDelete(true)}
                  className="inline-flex items-center gap-1.5 rounded-lg px-2 py-1 text-xs font-medium text-jn-text-3 transition-colors hover:bg-jn-danger-soft hover:text-jn-danger"
                >
                  <Icon name="delete" size="sm" />
                  <span>{t("从库移除")}</span>
                </button>
              ) : (
                <span className="text-xs text-jn-text-3">
                  {tab === "diff" ? t("实际改写 {count} 个文件", { count: writeCount }) : isBuiltin ? t("内置工具 · 仅可停用") : t("仅写入全局配置")}
                </span>
              )}

              <div className="flex items-center gap-2">
                {tab === "diff" ? (
                  <Button kind="ghost" size="md" onClick={() => setTab("config")}>{t("返回配置")}</Button>
                ) : (
                  <Button kind="ghost" size="md" onClick={onClose}>{t("取消")}</Button>
                )}
                <Button
                  kind="primary"
                  size="md"
                  icon="check"
                  loading={saving}
                  disabled={!formReady || saving}
                  onClick={() => void handleSave()}
                >
                  {tab === "diff" ? t("确认并写入") : t("保存并同步")}
                </Button>
              </div>
            </footer>
          </m.aside>
        </div>
      )}
    </Presence>
  )

  return (
    <>
      {typeof document !== "undefined" ? createPortal(drawerContent, document.body) : null}
      <ConfirmDialog
        open={confirmDelete}
        onOpenChange={setConfirmDelete}
        title={t("移除 MCP 工具「{name}」？", { name: server?.name ?? "" })}
        description={t("将从已同步的 Agent 配置中撤回由 Jolu 写入的条目；你在外部手动修改过的配置会被原样保留，写入前会自动备份。")}
        confirmText={t("确认移除")}
        cancelText={t("取消")}
        kind="danger"
        loading={saving}
        onConfirm={() => void handleDelete()}
      />
    </>
  )
}

function KvEditor({
  title,
  keyPlaceholder,
  valPlaceholder,
  pairs,
  onAdd,
  onUpdate,
  onRemove,
}: {
  title: string
  keyPlaceholder: string
  valPlaceholder: string
  pairs: readonly KvPair[]
  onAdd: () => void
  onUpdate: (id: number, field: "key" | "value", value: string) => void
  onRemove: (id: number) => void
}) {
  const { t } = useI18n()
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-center justify-between">
        <span className="text-[11.5px] font-medium text-jn-text-2">{title}</span>
        <button type="button" onClick={onAdd} className="text-[11.5px] font-semibold text-jn-primary-ink hover:underline">
          {t("+ 添加")}
        </button>
      </div>
      {pairs.map((pair) => {
        const bad = Boolean(pair.key.trim() && looksLikePlaintextSecret(pair.key, pair.value))
        const validRef = hasEnvRef(pair.value) && !bad
        return (
          <div key={pair.id} className="flex items-center gap-2">
            <Input
              size="md"
              value={pair.key}
              onChange={(e) => onUpdate(pair.id, "key", e.target.value)}
              placeholder={keyPlaceholder}
              className="w-[140px] shrink-0 bg-jn-surface font-mono text-[11.5px]"
            />
            <div className="relative flex-1">
              <Input
                size="md"
                value={pair.value}
                onChange={(e) => onUpdate(pair.id, "value", e.target.value)}
                placeholder={valPlaceholder}
                className={cn("bg-jn-surface pr-8 font-mono text-[11.5px]", bad && "border-jn-warning")}
              />
              {validRef && (
                <span className="pointer-events-none absolute top-1/2 right-2.5 -translate-y-1/2 text-jn-primary">
                  <Icon name="success" size="sm" />
                </span>
              )}
              {bad && (
                <button
                  type="button"
                  title={t("一键改为环境变量引用")}
                  onClick={() => {
                    const varName = suggestEnvVarName(pair.key)
                    const nextVal = pair.key.trim().toLowerCase() === "authorization" ? `Bearer \${${varName}}` : `\${${varName}}`
                    onUpdate(pair.id, "value", nextVal)
                  }}
                  className="absolute top-1/2 right-2 -translate-y-1/2 rounded bg-jn-warning-soft px-1.5 py-0.5 text-[10px] font-semibold text-jn-warning"
                >
                  {t("转引用")}
                </button>
              )}
            </div>
            <IconButton kind="ghost" size="sm" icon="close" label={t("删除此项")} onClick={() => onRemove(pair.id)} />
          </div>
        )
      })}
    </div>
  )
}
