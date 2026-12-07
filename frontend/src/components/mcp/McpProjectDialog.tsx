import { useEffect, useState } from "react"
import { useI18n } from "@/i18n"
import { mcpApi, type McpProjectEntryDto } from "@/lib/mcpApi"
import { useToast } from "@/components/ui/Toast"
import { Icon } from "@/icons"
import { Button, Dialog, IconButton, Input, StatusPill } from "@/ui"

/**
 * 项目目录管理弹窗（复用 Skills 的项目目录列表，会话自动带出 + 手动添加）。
 */
export function McpProjectDialog({
  open,
  projects,
  onClose,
  onSaved,
}: {
  open: boolean
  projects: readonly McpProjectEntryDto[]
  onClose: () => void
  onSaved: () => void
}) {
  const { t } = useI18n()
  const toast = useToast()
  const [manualPaths, setManualPaths] = useState<string[]>([])
  const [draft, setDraft] = useState("")
  const [saving, setSaving] = useState(false)

  useEffect(() => {
    if (!open) return
    setManualPaths(projects.filter((p) => p.source === "manual").map((p) => p.path))
    setDraft("")
  }, [open, projects])

  const sessionProjects = projects.filter((p) => p.source !== "manual")

  const addPath = (raw: string) => {
    const clean = raw.trim().replace(/\\/g, "/").replace(/\/+$/, "")
    if (!clean) return
    if (manualPaths.some((p) => p.toLowerCase() === clean.toLowerCase())) return
    setManualPaths((prev) => [...prev, clean])
    setDraft("")
  }

  const pick = async () => {
    try {
      const folder = await mcpApi.pickFolder()
      if (folder) addPath(folder)
    } catch (err) {
      toast.danger(t("选择目录失败"), err instanceof Error ? err.message : String(err))
    }
  }

  const save = async () => {
    setSaving(true)
    try {
      await mcpApi.saveProjects(manualPaths)
      toast.success(t("已更新项目目录"), t("与 Skills 页面共享同一份项目目录列表"))
      onSaved()
      onClose()
    } catch (err) {
      toast.danger(t("保存项目目录失败"), err instanceof Error ? err.message : String(err))
    } finally {
      setSaving(false)
    }
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => { if (!next) onClose() }}
      title={t("项目目录管理")}
      description={t("与 Skills 共用项目目录列表：自动带出会话记录里的工作目录，也可手动增删常用项目。")}
      width="md"
      actions={
        <div className="flex w-full items-center justify-end gap-2">
          <Button kind="ghost" size="md" onClick={onClose}>{t("取消")}</Button>
          <Button kind="primary" size="md" icon="check" loading={saving} onClick={() => void save()}>
            {t("保存目录")}
          </Button>
        </div>
      }
    >
      <div className="flex flex-col gap-3.5">
        <div className="flex items-center gap-2">
          <Input
            size="md"
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => { if (e.key === "Enter") addPath(draft) }}
            placeholder={t("输入项目路径，例如 D:/develop/my-app")}
            className="flex-1 bg-jn-surface font-mono text-xs"
          />
          <Button kind="ghost" size="sm" icon="openFolder" onClick={() => void pick()}>{t("选择")}</Button>
          <Button kind="soft" size="sm" icon="add" disabled={!draft.trim()} onClick={() => addPath(draft)}>{t("添加")}</Button>
        </div>

        <section className="flex flex-col gap-2 rounded-[16px] bg-jn-well p-3.5">
          <span className="text-xs font-semibold text-jn-text">{t("手动添加的项目（{count}）", { count: manualPaths.length })}</span>
          {manualPaths.length === 0 ? (
            <span className="text-xs text-jn-text-3">{t("尚未手动添加项目目录。")}</span>
          ) : (
            <div className="flex flex-col gap-1.5">
              {manualPaths.map((p) => (
                <div key={p} className="flex items-center justify-between gap-2 rounded-[10px] bg-jn-surface px-3 py-2">
                  <span className="flex min-w-0 items-center gap-2">
                    <Icon name="folder" size="sm" className="shrink-0 text-jn-info" />
                    <span className="truncate font-mono text-xs text-jn-text">{p}</span>
                  </span>
                  <IconButton
                    kind="ghost"
                    size="sm"
                    icon="close"
                    label={t("移除 {path}", { path: p })}
                    onClick={() => setManualPaths((list) => list.filter((item) => item !== p))}
                  />
                </div>
              ))}
            </div>
          )}
        </section>

        {sessionProjects.length > 0 && (
          <section className="flex flex-col gap-2 rounded-[16px] bg-jn-well p-3.5">
            <span className="text-xs font-semibold text-jn-text">{t("自动带出的项目（{count}）", { count: sessionProjects.length })}</span>
            <div className="flex max-h-[160px] flex-col gap-1.5 overflow-y-auto">
              {sessionProjects.map((p) => (
                <div key={p.path} className="flex items-center justify-between gap-2 rounded-[10px] bg-jn-surface px-3 py-2">
                  <span className="flex min-w-0 items-center gap-2">
                    <Icon name="folder" size="sm" className="shrink-0 text-jn-text-3" />
                    <span className="truncate font-mono text-xs text-jn-text-2">{p.path}</span>
                  </span>
                  <StatusPill tone="neutral">{p.source === "session" ? t("会话记录") : t("已配置")}</StatusPill>
                </div>
              ))}
            </div>
          </section>
        )}
      </div>
    </Dialog>
  )
}
