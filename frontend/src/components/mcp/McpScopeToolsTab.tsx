import { useMemo, useState } from "react"
import { useI18n } from "@/i18n"
import { cn } from "@/lib/utils"
import {
  mcpApi,
  type McpHubMode,
  type McpProjectEntryDto,
  type McpScope,
  type McpToolInfoDto,
} from "@/lib/mcpApi"
import { useToast } from "@/components/ui/Toast"
import { Icon } from "@/icons"
import { Button, Input, Switch } from "@/ui"

/**
 * 右侧抽屉「范围与子工具」页签（M-06）：
 * - 上半区：全局 / 多项目作用域（复用 Skills 目录）+ 跟随网关汇聚 / 保持直连例外；
 * - 下半区：拉取真实子工具列表、搜索筛选、全启/全关、逐条屏蔽开关、重启进程与探测失败重试态。
 */
export function McpScopeToolsTab({
  serverName,
  isNew,
  hubEnabled,
  scope,
  onScopeChange,
  projectDirs,
  onProjectDirsChange,
  knownProjects,
  hubMode,
  onHubModeChange,
  tools,
  onToolsChange,
  disabledTools,
  onDisabledToolsChange,
  runtimeError,
  onReload,
}: {
  serverName: string
  isNew: boolean
  hubEnabled: boolean
  scope: McpScope
  onScopeChange: (next: McpScope) => void
  projectDirs: string[]
  onProjectDirsChange: (next: string[]) => void
  knownProjects: readonly McpProjectEntryDto[]
  hubMode: McpHubMode
  onHubModeChange: (next: McpHubMode) => void
  tools: McpToolInfoDto[]
  onToolsChange: (next: McpToolInfoDto[]) => void
  disabledTools: string[]
  onDisabledToolsChange: (next: string[]) => void
  runtimeError: string | null
  onReload: () => void
}) {
  const { t } = useI18n()
  const toast = useToast()
  const [toolQuery, setToolQuery] = useState("")
  const [probing, setProbing] = useState(false)
  const [restarting, setRestarting] = useState(false)
  const [probeError, setProbeError] = useState<string | null>(null)
  const [showPicker, setShowPicker] = useState(false)

  const disabledSet = useMemo(() => new Set(disabledTools), [disabledTools])

  const filteredTools = useMemo(() => {
    const q = toolQuery.trim().toLowerCase()
    if (!q) return tools
    return tools.filter(
      (t) => t.name.toLowerCase().includes(q) || t.description.toLowerCase().includes(q),
    )
  }, [tools, toolQuery])

  const availableProjects = useMemo(
    () =>
      knownProjects.filter(
        (p) => !projectDirs.some((d) => d.toLowerCase() === p.path.toLowerCase()),
      ),
    [knownProjects, projectDirs],
  )

  const addProject = (dir: string) => {
    const clean = dir.trim().replace(/\\/g, "/").replace(/\/+$/, "")
    if (!clean) return
    if (projectDirs.some((d) => d.toLowerCase() === clean.toLowerCase())) return
    onProjectDirsChange([...projectDirs, clean])
    setShowPicker(false)
  }

  const removeProject = (dir: string) => {
    onProjectDirsChange(projectDirs.filter((d) => d !== dir))
  }

  const pickProjectFolder = async () => {
    try {
      const folder = await mcpApi.pickFolder()
      if (folder) addProject(folder)
    } catch (err) {
      toast.danger(t("选择项目目录失败"), err instanceof Error ? err.message : String(err))
    }
  }

  const toggleTool = (toolName: string, enabled: boolean) => {
    const next = new Set(disabledTools)
    if (enabled) next.delete(toolName)
    else next.add(toolName)
    onDisabledToolsChange([...next].sort())
  }

  const setAllTools = (enabled: boolean) => {
    if (enabled) onDisabledToolsChange([])
    else onDisabledToolsChange(tools.map((t) => t.name).sort())
  }

  const handleProbe = async () => {
    if (isNew || !serverName.trim()) {
      toast.info(t("请先保存此 MCP 条目后再拉取子工具列表"))
      return
    }
    setProbing(true)
    setProbeError(null)
    try {
      const res = await mcpApi.probeTools(serverName)
      onToolsChange(res.tools)
      toast.success(t("已检测到 {count} 个子工具", { count: res.tools.length }), t("可按需关闭危险或冗余子工具"))
      onReload()
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      setProbeError(msg)
      toast.danger(t("拉取工具列表失败"), msg)
    } finally {
      setProbing(false)
    }
  }

  const handleRestart = async () => {
    if (isNew || !serverName.trim()) return
    setRestarting(true)
    try {
      await mcpApi.restartProcess(serverName)
      toast.success(t("已重启 {name}", { name: serverName }), t("共享进程已释放，下次调用时自动拉起"))
      onReload()
    } catch (err) {
      toast.danger(t("重启失败"), err instanceof Error ? err.message : String(err))
    } finally {
      setRestarting(false)
    }
  }

  const enabledCount = Math.max(0, tools.length - disabledTools.filter((d) => tools.some((t) => t.name === d)).length)
  const effectiveError = probeError ?? runtimeError

  return (
    <>
      {/* 区块 1：生效范围与接入方式 */}
      <section className="flex flex-col gap-3 rounded-[18px] bg-jn-well p-4">
        <div className="flex items-center justify-between gap-2">
          <span className="text-[12.5px] font-semibold text-jn-text">{t("生效范围")}</span>
          <div className="inline-flex items-center gap-0.5 rounded-full bg-jn-surface p-0.5" role="radiogroup" aria-label={t("生效范围")}>
            {([["global", t("全局")], ["project", t("指定项目")]] as const).map(([val, label]) => {
              const active = scope === val
              return (
                <button
                  key={val}
                  type="button"
                  role="radio"
                  aria-checked={active}
                  onClick={() => onScopeChange(val)}
                  className={cn(
                    "rounded-full px-3 py-1 text-[11.5px] transition-colors",
                    active ? "bg-jn-primary-soft font-bold text-jn-primary-ink" : "font-medium text-jn-text-3 hover:text-jn-text",
                  )}
                >
                  {label}
                </button>
              )
            })}
          </div>
        </div>

        {scope === "project" && (
          <div className="flex flex-col gap-2">
            <div className="flex flex-wrap items-center gap-1.5">
              {projectDirs.map((dir) => (
                <span
                  key={dir}
                  className="inline-flex h-[30px] max-w-full items-center gap-1.5 rounded-[10px] border border-jn-line bg-jn-surface px-2.5 text-[11px] font-medium text-jn-text"
                >
                  <Icon name="folder" size="xs" className="shrink-0 text-jn-info" />
                  <span className="truncate font-mono">{dir}</span>
                  <button
                    type="button"
                    aria-label={t("移除项目 {dir}", { dir })}
                    onClick={() => removeProject(dir)}
                    className="grid size-4 shrink-0 place-items-center rounded text-jn-text-3 hover:bg-jn-well hover:text-jn-text"
                  >
                    <Icon name="close" size="xs" />
                  </button>
                </span>
              ))}
              <button
                type="button"
                onClick={() => (availableProjects.length > 0 ? setShowPicker((v) => !v) : void pickProjectFolder())}
                className="inline-flex h-[30px] items-center gap-1 rounded-[10px] border border-jn-line bg-jn-surface px-2.5 text-[11px] font-semibold text-jn-primary-ink hover:bg-jn-primary-wash/50"
              >
                <Icon name="add" size="xs" />
                <span>{t("添加项目")}</span>
              </button>
            </div>

            {showPicker && (
              <div className="flex flex-col gap-1 rounded-[12px] border border-jn-line bg-jn-surface p-2">
                {availableProjects.map((p) => (
                  <button
                    key={p.path}
                    type="button"
                    onClick={() => addProject(p.path)}
                    className="flex items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs hover:bg-jn-well"
                  >
                    <span className="truncate font-mono text-jn-text">{p.path}</span>
                    <span className="shrink-0 text-[10.5px] text-jn-text-3">
                      {p.source === "session" ? t("会话记录") : t("Skills 目录")}
                    </span>
                  </button>
                ))}
                <button
                  type="button"
                  onClick={() => void pickProjectFolder()}
                  className="flex items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-left text-xs font-semibold text-jn-primary-ink hover:bg-jn-well"
                >
                  <Icon name="openFolder" size="xs" />
                  <span>{t("浏览选择其他文件夹…")}</span>
                </button>
              </div>
            )}

            <p className="text-[10.5px] text-jn-text-3">
              {t("支持同时绑定多个项目（复用 Skills 目录）；Claude Code / Qoder 项目级配置首次需在工具内批准。")}
            </p>
          </div>
        )}

        <span className="h-px w-full bg-jn-line" />

        <div className="flex items-center justify-between gap-2">
          <span className="text-[12.5px] font-semibold text-jn-text">{t("接入方式")}</span>
          <div className="inline-flex items-center gap-0.5 rounded-full bg-jn-surface p-0.5" role="radiogroup" aria-label={t("接入方式")}>
            {([["auto", t("跟随网关汇聚")], ["direct", t("保持直连例外")]] as const).map(([val, label]) => {
              const active = hubMode === val
              return (
                <button
                  key={val}
                  type="button"
                  role="radio"
                  aria-checked={active}
                  onClick={() => onHubModeChange(val)}
                  className={cn(
                    "rounded-full px-2.5 py-1 text-[11.5px] transition-colors",
                    active ? "bg-jn-primary-soft font-bold text-jn-primary-ink" : "font-medium text-jn-text-3 hover:text-jn-text",
                  )}
                >
                  {label}
                </button>
              )
            })}
          </div>
        </div>
        <p className="text-[11px] text-jn-text-3">
          {hubMode === "auto" && hubEnabled
            ? t("多 Agent 共用 1 个共享进程，下方子工具开关对所有汇聚接入的 Agent 即时热更新生效。")
            : t("直连模式写入各工具原配置（适合依赖工作目录的 MCP）；原生单工具屏蔽支持 Codex、Gemini CLI、OpenCode、Qwen Code、Kimi Code、Pi、Antigravity，其余需开启汇聚生效。")}
        </p>
      </section>

      {/* 区块 2：子工具可视化开关 */}
      <section className="flex flex-col gap-2.5 rounded-[18px] bg-jn-well p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <span className="text-[13px] font-semibold text-jn-text">{t("子工具开关")}</span>
            <span className="text-[11.5px] font-medium text-jn-text-3">
              {tools.length > 0
                ? disabledTools.length > 0
                  ? t("已启用 {enabled} / {total} · 屏蔽 {blocked} 项", { enabled: enabledCount, total: tools.length, blocked: disabledTools.length })
                  : t("已启用 {enabled} / {total}", { enabled: enabledCount, total: tools.length })
                : t("尚未拉取工具列表")}
            </span>
          </div>
          <div className="flex items-center gap-2.5">
            {!isNew && (
              <button
                type="button"
                disabled={restarting}
                onClick={() => void handleRestart()}
                className="inline-flex items-center gap-1 text-[11px] font-medium text-jn-text-2 hover:text-jn-text disabled:opacity-50"
              >
                <Icon name="retry" size="xs" />
                <span>{restarting ? t("重启中…") : t("重启进程")}</span>
              </button>
            )}
            <button
              type="button"
              disabled={probing || isNew}
              onClick={() => void handleProbe()}
              className="inline-flex items-center gap-1 text-[11.5px] font-semibold text-jn-primary-ink hover:underline disabled:opacity-50"
            >
              <Icon name="refresh" size="xs" className={probing ? "animate-spin" : undefined} />
              <span>{probing ? t("检测中…") : t("拉取工具列表")}</span>
            </button>
          </div>
        </div>

        {effectiveError && (
          <div role="alert" className="flex items-center justify-between gap-2 rounded-[12px] bg-jn-danger-soft px-3 py-2 text-[11.5px] text-jn-danger">
            <span className="min-w-0 truncate" title={effectiveError}>{effectiveError}</span>
            <Button size="sm" kind="danger" loading={probing} onClick={() => void handleProbe()}>{t("重试")}</Button>
          </div>
        )}

        {tools.length > 0 ? (
          <>
            <div className="flex items-center gap-2">
              <div className="relative flex-1">
                <Input
                  size="md"
                  icon="search"
                  value={toolQuery}
                  onChange={(e) => setToolQuery(e.target.value)}
                  placeholder={t("筛选 {count} 个子工具名称或用途…", { count: tools.length })}
                  aria-label={t("筛选子工具")}
                  className="h-8 bg-jn-surface text-[11.5px]"
                />
              </div>
              <button
                type="button"
                onClick={() => setAllTools(true)}
                className="shrink-0 text-[11px] font-semibold text-jn-text-2 hover:text-jn-text"
              >
                {t("全启")}
              </button>
              <button
                type="button"
                onClick={() => setAllTools(false)}
                className="shrink-0 text-[11px] font-medium text-jn-text-3 hover:text-jn-text"
              >
                {t("全关")}
              </button>
            </div>

            <div className="flex max-h-[280px] flex-col gap-1.5 overflow-y-auto pr-0.5" data-mcp-tool-list>
              {filteredTools.map((tool) => {
                const enabled = !disabledSet.has(tool.name)
                return (
                  <div
                    key={tool.name}
                    className={cn(
                      "flex min-h-[48px] items-center justify-between gap-3 rounded-[12px] px-3 py-2 transition-colors",
                      enabled ? "bg-jn-surface" : "bg-jn-stage/85",
                    )}
                  >
                    <div className="flex min-w-0 flex-col gap-0.5">
                      <div className="flex items-center gap-1.5">
                        <span className={cn("truncate font-mono text-xs font-semibold", enabled ? "text-jn-text" : "text-jn-text-3")}>
                          {tool.name}
                        </span>
                        {!enabled && (
                          <span className="rounded-full bg-jn-well px-1.5 py-0.5 text-[10px] font-semibold text-jn-text-3">
                            {t("已屏蔽")}
                          </span>
                        )}
                      </div>
                      {tool.description && (
                        <span className="truncate text-[11px] text-jn-text-3">{tool.description}</span>
                      )}
                    </div>
                    <Switch
                      checked={enabled}
                      aria-label={t("启用子工具 {name}", { name: tool.name })}
                      onChange={(next) => toggleTool(tool.name, next)}
                    />
                  </div>
                )
              })}
            </div>
          </>
        ) : (
          <div className="flex flex-col items-start gap-2 rounded-[12px] bg-jn-surface px-3.5 py-3.5 text-xs text-jn-text-3">
            <span>{isNew ? t("请先保存此 MCP，再点击右上角「拉取工具列表」检测可用子工具。") : t("点击右上角「拉取工具列表」，即可列出并按需屏蔽危险或冗余子工具。")}</span>
          </div>
        )}

        <p className="text-[11px] text-jn-text-3">
          {t("关闭的子工具自动从 tools/list 隐藏并拦截调用；直连模式同步写入支持原生禁用字段的 Agent。")}
        </p>
      </section>
    </>
  )
}
