import { useState, type ChangeEvent } from "react"
import type { CustomAgentDto, CustomAgentInputDto, WiringPreviewDto } from "@/lib/gatewayApi"
import { CUSTOM_AGENT_PRESETS, CUSTOM_EXAMPLES, type CustomAgentPreset } from "@/lib/agentPage"
import { Icon } from "@/icons"
import { Collapse } from "@/motion"
import { Button, Dialog, FormField, IconButton, Input, Select, StatusPill, Switch, Tabs } from "@/ui"
import { SelectField } from "@/components/ui/SelectField"
import { AgentBadge } from "./AgentBadge"
import type { AgentSwitchOption } from "./agentScene"
import { DiffView } from "./DiffView"
import { useI18n } from "@/i18n"

/**
 * 通用接入的自定义工具详情（适配 S-07 右侧悬浮上层弹窗：固定顶栏 + 滚动主体 + 固定底栏）。
 */
export function CustomAgentPanel({ agent, models, routing, preview, previewError, busy, model, onModel, onBack, onWire, onUnwire, onRemove, switchOptions, onSwitchAgent }: {
  agent: CustomAgentDto
  models: string[]
  routing: boolean
  preview: WiringPreviewDto | null
  previewError: string | null
  busy: boolean
  model: string
  onModel: (model: string) => void
  onBack: () => void
  onWire: () => void
  onUnwire: () => void
  onRemove: () => void
  switchOptions?: readonly AgentSwitchOption[]
  onSwitchAgent?: (agent: string) => void
}) {
  const { t } = useI18n()
  const managed = agent.wired || Boolean(agent.drift)
  const files = preview?.files ?? []
  const keys = [
    { label: t("地址"), key: agent.base_url_key, value: t("http://127.0.0.1:端口{suffix}", { suffix: agent.base_suffix ?? "" }) },
    { label: t("令牌"), key: agent.auth_key, value: t("jolu-custom-{slug}.…（Jolu 生成的接线令牌）", { slug: agent.slug }) },
    ...(agent.model_key ? [{ label: t("模型"), key: agent.model_key, value: t("你在下面选的模型") }] : []),
  ]
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <header className="flex shrink-0 flex-col gap-3 border-b border-jn-line bg-jn-surface px-5 pt-[18px] pb-3.5">
        <div className="flex items-center gap-2.5">
          <AgentBadge agent={agent.id} name={agent.name} size={40} />
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            <div className="flex min-w-0 flex-wrap items-center gap-1.5">
              <span className="truncate text-[16.5px] leading-6 font-bold text-jn-text">{agent.name}</span>
              <StatusPill tone={managed ? (agent.drift ? "danger" : "success") : "neutral"}>
                {managed ? (agent.drift ? t("配置异常") : t("已接入")) : t("未接入")}
              </StatusPill>
            </div>
            <span className="truncate font-mono text-[11px] text-jn-text-3">{agent.format.toUpperCase()} · {agent.config_path}</span>
          </div>
          {agent.wired && <Switch checked disabled={busy} label={t("断开 {name}", { name: agent.name })} onChange={() => onUnwire()} />}
          <IconButton icon="close" label={t("关闭详情")} kind="surface" size="sm" onClick={onBack} />
        </div>
        {switchOptions && switchOptions.length > 1 && onSwitchAgent && (
          <div className="flex items-center justify-between gap-2">
            <span className="text-[11.5px] font-medium text-jn-text-3">{t("通用接入 · 自定义工具")}</span>
            <SelectField
              label={t("切换工具")}
              variant="toolbar"
              width="xs"
              menuWidth={228}
              searchable={switchOptions.length > 6}
              value={agent.id}
              triggerLabel={t("切换工具")}
              onValueChange={(next) => { if (next !== agent.id) onSwitchAgent(next) }}
              options={switchOptions.map((item) => ({
                value: item.id,
                label: item.name,
                description: item.status,
              }))}
              className="h-8 border border-jn-line bg-jn-well px-2.5 text-[11.5px] font-semibold text-jn-text-2"
            />
          </div>
        )}
      </header>

      <div className="flex min-h-0 flex-1 flex-col gap-3.5 overflow-y-auto bg-jn-stage px-5 py-4 [&>*]:shrink-0">
        {agent.drift && (
          <div className="flex items-center gap-2.5 rounded-[16px] bg-jn-danger-soft px-3.5 py-[11px]">
            <Icon name="warning" size="sm" className="shrink-0 text-jn-danger" />
            <span className="min-w-0 flex-1 text-[12px] font-medium text-jn-text">
              {agent.drift === "removed"
                ? t("配置文件被删除了，这个工具的请求不再经过模型路由。")
                : t("配置里的地址已被改成别的值，这个工具的请求不再经过模型路由。")}
            </span>
            <Button kind="ghost" size="sm" disabled={busy} onClick={onWire}>{t("重新接入")}</Button>
            <Button kind="ghost" size="sm" disabled={busy} onClick={onUnwire}>{t("放弃管理")}</Button>
          </div>
        )}

        {!managed && (
          <section className="flex flex-col gap-2.5 rounded-jn-card border border-jn-line bg-jn-surface p-4 shadow-jn-surface">
            <span className="text-[14px] font-bold text-jn-text">{t("接入 {name}", { name: agent.name })}</span>
            <div className="flex flex-wrap items-center gap-2.5">
              {agent.model_key && (
                <div className="w-[240px]">
                  <Select width="full" label={t("写入的模型")} value={model || null} disabled={busy} onChange={onModel}
                    placeholder={t("不写模型（保留工具自己的）")}
                    options={models.map((entry) => ({ value: entry, label: entry }))} />
                </div>
              )}
              <Button kind="primary" icon="connect" disabled={busy || !agent.installed} onClick={onWire}>{t("接入 {name}", { name: agent.name })}</Button>
            </div>
            {!routing && <span className="text-[11.5px] text-jn-text-3">{t("模型路由现在没开，点「接入」会先开启模型路由，再写入配置。")}</span>}
          </section>
        )}

        <div className="flex flex-col gap-2.5 rounded-jn-card border border-jn-line bg-jn-surface p-4 shadow-jn-surface">
          <span className="text-[13px] font-bold text-jn-text">{managed ? t("Jolu 写了这些键") : t("接入会做什么")}</span>
          {keys.map((item) => (
            <div key={item.key} className="flex items-center gap-2.5">
              <span className="flex size-[26px] shrink-0 items-center justify-center rounded-[7px] bg-jn-primary-soft">
                <Icon name="file" size="sm" className="text-jn-primary-ink" />
              </span>
              <span className="min-w-0 flex-1 break-all text-[12px] text-jn-text"><code className="font-mono">{item.key}</code> ← {item.value}</span>
            </div>
          ))}
          <div className="flex items-center gap-2.5">
            <span className="flex size-[26px] shrink-0 items-center justify-center rounded-[7px] bg-jn-primary-soft">
              <Icon name="shield" size="sm" className="text-jn-primary-ink" />
            </span>
            <span className="text-[12px] text-jn-text">{t("这三个键的原值先存快照；文件里的其它内容不动，写前备份到应用数据目录")}</span>
          </div>
          <div className="flex items-center gap-2.5">
            <span className="flex size-[26px] shrink-0 items-center justify-center rounded-[7px] bg-jn-primary-soft">
              <Icon name="undo" size="sm" className="text-jn-primary-ink" />
            </span>
            <span className="text-[12px] text-jn-text">{t("断开时只还原仍是 Jolu 写下的值的键；接入后你自己改过的不会被还原")}</span>
          </div>
        </div>

        {previewError && <p className="text-[12px] text-jn-danger">{t("预览读取失败：{error}", { error: previewError })}</p>}
        {files.map((file) => <DiffView key={file.path} file={file} caption={preview?.mode === "wired" ? t("断开时还原成左侧（-）的样子") : file.existed ? t("写入预览 · 还没有改动") : t("写入预览 · 会新建这个文件")} />)}
      </div>

      <footer className="flex h-[58px] shrink-0 items-center gap-2.5 border-t border-jn-line bg-jn-surface px-5">
        {managed ? (
          <Button kind="danger" size="sm" icon="undo" disabled={busy} onClick={onUnwire}>{t("断开并还原")}</Button>
        ) : (
          <Button kind="danger" size="sm" icon="delete" disabled={busy} onClick={onRemove}>{t("删除这个工具")}</Button>
        )}
        <span className="min-w-0 flex-1" />
        <Button kind="primary" size="sm" onClick={onBack}>{t("完成", undefined, "action")}</Button>
      </footer>
    </div>
  )
}

/**
 * 添加自定义工具的表单（P1-1，画板未画，标「待确认」）。
 *
 * 用 R1-C 的 `Dialog` + `FormField` + `Input`：旧 `Modal` 与 `Button` 来自模型路由的
 * 旧弹窗外壳，令牌是 `jolu-*` 的，新页面不再依赖它们。
 */
export function CustomAgentDialog({ busy, onClose, onSave }: { busy: boolean; onClose: () => void; onSave: (input: CustomAgentInputDto) => Promise<boolean> }) {
  const { t } = useI18n()
  const [format, setFormat] = useState<"json" | "toml" | "env">("json")
  const [form, setForm] = useState({ name: "", config_path: "", base_url_key: "", auth_key: "", model_key: "", base_suffix: "/v1" })
  const [preset, setPreset] = useState<CustomAgentPreset | null>(null)
  const example = CUSTOM_EXAMPLES[format]
  /** 选一个工具预设：格式与三个键一次填好，用户只需核对（未验证的会提示核对） */
  const applyPreset = (next: CustomAgentPreset | null) => {
    setPreset(next)
    if (!next) return
    setFormat(next.format)
    setForm({
      name: next.name,
      config_path: next.configPath,
      base_url_key: next.baseKey,
      auth_key: next.authKey,
      model_key: next.modelKey,
      base_suffix: next.suffix,
    })
  }
  const set = (key: keyof typeof form) => (event: ChangeEvent<HTMLInputElement>) => setForm((current) => ({ ...current, [key]: event.target.value }))
  const ready = Boolean(form.name.trim() && form.config_path.trim() && form.base_url_key.trim() && form.auth_key.trim())
  const field = (key: keyof typeof form, label: string, placeholder: string, hint?: string) => (
    <FormField label={label} required={key === "name" || key === "config_path" || key === "base_url_key" || key === "auth_key"} hint={hint}>
      <Input spellCheck={false} autoComplete="off" aria-label={label} value={form[key]} onChange={set(key)} placeholder={placeholder} className="font-mono" />
    </FormField>
  )
  return (
    <Dialog
      open
      onOpenChange={(open) => { if (!open && !busy) onClose() }}
      title={t("添加自定义工具")}
      width="md"
      placement="top"
      actions={
        <>
          <Button kind="ghost" disabled={busy} onClick={onClose}>{t("取消")}</Button>
          <Button kind="primary" loading={busy} disabled={busy || !ready} onClick={() => void onSave({
            name: form.name.trim(), config_path: form.config_path.trim(), format,
            base_url_key: form.base_url_key.trim(), auth_key: form.auth_key.trim(),
            model_key: form.model_key.trim() || null, base_suffix: form.base_suffix.trim() || null,
          }).then((ok) => { if (ok) onClose() })}>{t("添加")}</Button>
        </>
      }
    >
      <FormField label={t("从已支持的工具开始")}>
        <Select width="full" label={t("从已支持的工具开始")} value={preset?.id ?? ""}
          onChange={(value) => applyPreset(CUSTOM_AGENT_PRESETS.find((item) => item.id === value) ?? null)}
          placeholder={t("自己填（不套用预设）")}
          options={[{ value: "", label: t("自己填（不套用预设）") }, ...CUSTOM_AGENT_PRESETS.map((item) => ({ value: item.id, label: item.verified ? item.name : t("{name} · 键名待核对", { name: item.name }), hint: item.configPath }))]} />
      </FormField>
      <Collapse open={Boolean(preset && !preset.verified)}>
        {preset && !preset.verified && (
          <span className="flex items-start gap-1.5 text-[11px] text-jn-warning">
            <Icon name="warning" size="xs" className="mt-px shrink-0" />
            {t("这个工具的键名是按常见格式推测的，接入前请对照它的官方文档核对；键名不对会写坏配置（Jolu 会先备份）。")}
          </span>
        )}
      </Collapse>
      {field("name", t("名称"), t("例如 Crush"))}
      <FormField label={t("配置文件格式")} required>
        <Tabs style="segment" value={format} onChange={setFormat}
          items={[{ key: "json", label: "JSON" }, { key: "toml", label: "TOML" }, { key: "env", label: "env" }]} />
      </FormField>
      {field("config_path", t("配置文件路径"), example.path, t("绝对路径，或以 ~ 开头"))}
      {field("base_url_key", t("地址键"), example.base, format === "env" ? t("变量名") : t("用点分隔的路径；中间缺的层级会自动建"))}
      {field("auth_key", t("令牌键"), example.auth)}
      {field("model_key", t("模型键"), example.model, t("可不填：不填就不改工具自己的模型"))}
      {field("base_suffix", t("地址后缀"), example.suffix, t("OpenAI 兼容的工具通常要 /v1；Anthropic 兼容的留空"))}
    </Dialog>
  )
}
