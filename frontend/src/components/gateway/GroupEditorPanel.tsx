import { useMemo, useState } from "react"
import { gatewayApi, type ClientKeySummaryDto, type VendorPoolDto, type WiringStatusDto } from "@/lib/gatewayApi"
import { agentLabel } from "@/lib/gatewayPage"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { useToast } from "@/components/ui/Toast"
import { Icon } from "@/icons"
import { TactileButton } from "@/motion"
import { Button, Checkbox, ConfirmDialog, Count, Dialog, IconButton, Input, Select, Switch } from "@/ui"
import { cn } from "@/lib/utils"
import {
  MEMBER_EFFORTS, SIMPLE_GROUP_MODES, autoGroupSlug, hasRoutingMember, intentConfig, intentError, isLightMember,
  memberParts, routingMemberId, routingSlugError, setMemberEffort, setMemberTier, toggleRoutingMember,
  toSimpleGroupMode, type RoutingGroupDto, type RoutingMember, type SimpleGroupMode,
} from "./routingGroups"

interface CandidateOption {
  slug: string
  model: string
  id: string
  platform: string
  vendorName: string
  summary: string
}

function buildCandidates(pools: readonly VendorPoolDto[]): CandidateOption[] {
  const out: CandidateOption[] = []
  for (const pool of pools) {
    const channelText = pool.kind === "api"
      ? `${pool.channels.length} 把 Key`
      : `${pool.channels.length} 个订阅`
    for (const m of pool.models) {
      if (!m.enabled) continue
      out.push({
        slug: pool.pool_slug,
        model: m.model,
        id: `${pool.pool_slug}/${m.model}`,
        platform: pool.platform,
        vendorName: pool.vendor_name,
        summary: `${pool.vendor_name} · ${channelText}`,
      })
    }
  }
  return out
}

/**
 * S-03 2 级全屏页：新建 / 编辑模型组合（3 步大白话版），含 S-05 ① 添加组合模型弹窗。
 */
export function GroupEditorPanel({
  initial,
  existingSlugs,
  pools,
  wiring = [],
  clientKeys = [],
  busy,
  run,
  onBack,
  onSaved,
}: {
  initial: RoutingGroupDto | null
  existingSlugs: readonly string[]
  pools: readonly VendorPoolDto[]
  wiring?: readonly WiringStatusDto[]
  clientKeys?: readonly ClientKeySummaryDto[]
  busy: boolean
  run: (work: () => Promise<unknown>, ok?: string, throwOnFailure?: boolean) => Promise<boolean>
  onBack: () => void
  onSaved: () => void
}) {
  const toast = useToast()
  const isNew = initial === null
  const [name, setName] = useState(initial?.name ?? "")
  const [customSlug, setCustomSlug] = useState<string | null>(initial?.slug ?? null)
  const [editingSlug, setEditingSlug] = useState(false)
  const [mode, setMode] = useState<SimpleGroupMode>(() => toSimpleGroupMode(initial?.strategy ?? "order"))
  const [members, setMembers] = useState<RoutingMember[]>(() => initial?.members ?? [])
  const [classifier, setClassifier] = useState(() => initial?.intent?.classifier ?? "")
  const [hideMembers, setHideMembers] = useState(() => Boolean(initial?.hide_members))
  const [pickerOpen, setPickerOpen] = useState(false)
  const [confirmDelete, setConfirmDelete] = useState(false)

  const candidates = useMemo(() => buildCandidates(pools), [pools])
  const candidateMap = useMemo(() => new Map(candidates.map((c) => [c.id, c])), [candidates])

  const generatedSlug = useMemo(
    () => autoGroupSlug(name, existingSlugs.filter((s) => s !== initial?.slug)),
    [name, existingSlugs, initial?.slug],
  )
  const effectiveSlug = isNew ? (customSlug !== null ? customSlug.trim() : generatedSlug) : (initial?.slug ?? "")
  const slugErr = isNew ? routingSlugError(effectiveSlug) : null

  const defaultClassifier = classifier || candidates[candidates.length - 1]?.id || candidates[0]?.id || ""
  const activeClassifier = mode === "intent" ? defaultClassifier : ""
  const intentErr = mode === "intent"
    ? intentError(members, activeClassifier, initial?.intent?.timeout_ms ? String(initial.intent.timeout_ms) : "")
    : null

  const sharedEffort = useMemo(() => {
    if (members.length === 0) return ""
    const first = memberParts(members[0].model).effort ?? ""
    return members.every((m) => (memberParts(m.model).effort ?? "") === first) ? first : ""
  }, [members])

  const applyUniformEffort = (effort: string) => {
    const nextEffort = effort || null
    setMembers((prev) => prev.reduce((acc, item) => setMemberEffort(acc, item, nextEffort), prev))
  }

  const moveMember = (index: number, delta: -1 | 1) => {
    const target = index + delta
    if (target < 0 || target >= members.length) return
    const next = [...members]
    const [picked] = next.splice(index, 1)
    next.splice(target, 0, picked)
    setMembers(next)
  }

  const removeMember = (index: number) => {
    setMembers((prev) => prev.filter((_, i) => i !== index))
  }

  const switchMode = (next: SimpleGroupMode) => {
    setMode(next)
    if (next === "intent" && members.length >= 2 && !members.some(isLightMember)) {
      // 切到「按难易自动省钱」时，若尚未标轻量，默认把末尾成员标为轻量，省去报错阻断
      setMembers((prev) => prev.map((m, idx) => (idx === prev.length - 1 ? { ...m, tier: "light" } : m)))
    }
  }

  const usedBy = useMemo(() => {
    if (!effectiveSlug) return []
    const target = `group/${effectiveSlug}`
    const list: { name: string; role: string }[] = []
    for (const w of wiring) {
      if (w.wired && (w.current_model === target || w.current_resolved === target)) {
        list.push({ name: agentLabel(w.agent), role: "默认模型" })
      }
    }
    for (const k of clientKeys) {
      if (k.models?.includes(target)) {
        list.push({ name: `客户端 Key · ${k.name}`, role: "白名单" })
      }
    }
    return list
  }, [effectiveSlug, wiring, clientKeys])

  const canSave = !busy
    && name.trim().length > 0
    && effectiveSlug.length > 0
    && !slugErr
    && members.length > 0
    && !intentErr

  const handleSave = async () => {
    if (!canSave) return
    const strategy = mode === "intent"
      ? "intent"
      : mode === "pace"
        ? (initial && ["pace", "smart", "usage"].includes(initial.strategy) ? initial.strategy : "pace")
        : "order"
    const intentPayload = strategy === "intent"
      ? intentConfig(activeClassifier, initial?.intent?.timeout_ms ? String(initial.intent.timeout_ms) : "")
      : undefined
    const ok = isNew
      ? await run(
          () => gatewayApi.groupCreate(effectiveSlug, name.trim(), strategy, members, intentPayload, hideMembers),
          `已创建模型组合「${name.trim()}」`,
        )
      : await run(
          () => gatewayApi.groupUpdate(effectiveSlug, {
            name: name.trim(),
            strategy,
            members,
            intent: intentPayload,
            hideMembers,
          }),
          `已保存模型组合「${name.trim()}」`,
        )
    if (ok) onSaved()
  }

  const copyGroupId = () => {
    const id = `group/${effectiveSlug || "combo"}`
    void navigator.clipboard.writeText(id)
      .then(() => toast.success("已复制调用名", id))
      .catch(() => toast.danger("复制失败", "请手动复制"))
  }

  return (
    <div className="flex min-w-0 flex-col gap-3.5" data-group-editor>
      {/* 2 级顶栏（S-03） */}
      <div className="flex flex-wrap items-center gap-3">
        <TactileButton
          variant="button"
          type="button"
          onClick={onBack}
          className="jn-interactive inline-flex h-8.5 shrink-0 items-center gap-1.5 rounded-full border border-jn-line bg-jn-surface pr-3.5 pl-2.5 text-[12.5px] font-semibold text-jn-text-2 shadow-jn-surface hover:bg-jn-well hover:text-jn-text"
        >
          <Icon name="arrowLeft" size="sm" />
          返回模型池
        </TactileButton>
        <span className="flex size-[38px] shrink-0 items-center justify-center rounded-[12px] bg-jn-primary-soft text-jn-primary-ink">
          <Icon name="layers" size="md" />
        </span>
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="truncate text-[18px] font-bold text-jn-text">
            {isNew ? "新建模型组合" : `编辑模型组合 · ${initial.name}`}
          </span>
          <span className="truncate text-[11.5px] text-jn-text-3">
            把不同厂商的模型绑成一个入口，Agent 里直接选它就能自动兜底或省钱
          </span>
        </div>
        <span className="min-w-0 flex-1" />
        {!isNew && (
          <Button kind="danger" size="sm" icon="delete" disabled={busy} onClick={() => setConfirmDelete(true)}>
            删除组合
          </Button>
        )}
        <Button kind="primary" size="sm" icon="check" loading={busy} disabled={!canSave} onClick={() => void handleSave()}>
          保存组合
        </Button>
      </div>

      {/* 双栏主体 */}
      <div className="@container">
        <div className="grid grid-cols-1 items-start gap-3.5 @[860px]:grid-cols-[minmax(0,1fr)_296px]">
          {/* 左 3 步主栏 */}
          <div className="flex min-w-0 flex-col gap-3">
            {/* 第 1 步 · 组合名称 */}
            <section className="flex flex-col gap-2.5 rounded-jn-card border border-jn-line bg-jn-surface p-[18px] shadow-jn-surface">
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-[13.5px] font-bold text-jn-text">1 · 组合名称</span>
                <span className="min-w-0 flex-1" />
                <span className="font-mono text-[11.5px] text-jn-text-3">
                  Agent 调用名：<code className="font-semibold text-jn-primary-ink">group/{effectiveSlug || "combo"}</code>
                </span>
                {isNew && (
                  <button
                    type="button"
                    onClick={() => {
                      setEditingSlug((v) => !v)
                      if (customSlug === null) setCustomSlug(generatedSlug)
                    }}
                    className="text-[11.5px] font-semibold text-jn-primary-ink hover:underline"
                  >
                    {editingSlug ? "收起调用名" : "改调用名"}
                  </button>
                )}
                <IconButton icon="copy" label="复制调用名" size="sm" kind="ghost" onClick={copyGroupId} />
              </div>
              <Input
                size="lg"
                value={name}
                disabled={busy}
                onChange={(e) => setName(e.target.value)}
                placeholder="例如：日常主力、省钱问答、编程兜底"
                aria-label="组合名称"
              />
              {isNew && editingSlug && (
                <div className="flex flex-col gap-1 pt-0.5">
                  <Input
                    size="md"
                    value={customSlug ?? ""}
                    disabled={busy}
                    onChange={(e) => setCustomSlug(e.target.value.toLowerCase())}
                    placeholder="小写字母、数字或连字符，如 coding"
                    aria-label="自定义调用 ID"
                  />
                  {slugErr && <span className="text-[11.5px] text-jn-danger">{slugErr}</span>}
                </div>
              )}
            </section>

            {/* 第 2 步 · 切换方式 */}
            <section className="flex flex-col gap-3 rounded-jn-card border border-jn-line bg-jn-surface p-[18px] shadow-jn-surface">
              <span className="text-[13.5px] font-bold text-jn-text">2 · 怎么使用里面的模型？</span>
              <div role="radiogroup" aria-label="模型切换方式" className="grid grid-cols-1 gap-2.5 @[620px]:grid-cols-3">
                {SIMPLE_GROUP_MODES.map((item) => {
                  const active = mode === item.key
                  return (
                    <TactileButton
                      key={item.key}
                      variant="tile"
                      type="button"
                      role="radio"
                      aria-checked={active}
                      disabled={busy}
                      onClick={() => switchMode(item.key)}
                      className={cn(
                        "jn-interactive flex flex-col items-start gap-1.5 rounded-[16px] border p-3.5 text-left whitespace-normal",
                        active
                          ? "border-jn-primary bg-jn-primary-wash"
                          : "border-jn-line bg-jn-well hover:bg-jn-track/60",
                      )}
                    >
                      <span className="flex w-full items-center gap-1.5">
                        <Icon
                          name={active ? "success" : "unchecked"}
                          size="sm"
                          className={active ? "text-jn-primary" : "text-jn-text-3"}
                        />
                        <span className={cn("text-[13px] font-bold", active ? "text-jn-primary-ink" : "text-jn-text")}>
                          {item.title}
                        </span>
                      </span>
                      <span className="text-[11.5px] leading-relaxed text-jn-text-2">{item.description}</span>
                    </TactileButton>
                  )
                })}
              </div>

              {mode === "intent" && (
                <div className="flex flex-wrap items-center gap-2.5 rounded-[12px] bg-jn-well px-3 py-2.5">
                  <Icon name="spark" size="sm" className="shrink-0 text-jn-primary" />
                  <span className="text-[12px] font-medium text-jn-text-2">用来判断问题难易的轻量模型：</span>
                  <div className="w-[240px] max-w-full">
                    <Select
                      width="full"
                      label="判断难易的轻量模型"
                      value={activeClassifier || null}
                      disabled={busy}
                      onChange={setClassifier}
                      placeholder="选择一个模型"
                      options={candidates.map((c) => ({ value: c.id, label: c.id, hint: c.vendorName }))}
                    />
                  </div>
                  <span className="ml-auto text-[11px] text-jn-text-3">判断超时自动走主力模型，不卡对话</span>
                </div>
              )}
            </section>

            {/* 第 3 步 · 成员模型与顺序 */}
            <section className="flex flex-col gap-2.5 rounded-jn-card border border-jn-line bg-jn-surface p-[18px] shadow-jn-surface">
              <div className="flex items-center gap-2">
                <span className="text-[13.5px] font-bold text-jn-text">3 · 包含的模型与先后顺序</span>
                <Count tone="primary">{members.length}</Count>
                <span className="min-w-0 flex-1" />
                <Button kind="soft" size="sm" icon="add" disabled={busy} onClick={() => setPickerOpen(true)}>
                  添加模型
                </Button>
              </div>

              {members.length === 0 ? (
                <div className="flex flex-col items-center gap-2 rounded-[14px] border border-dashed border-jn-line py-7 text-center">
                  <span className="text-[12.5px] text-jn-text-2">还没有选择模型</span>
                  <span className="text-[11.5px] text-jn-text-3">点击右上角「添加模型」，从已开启的厂商模型里勾选即可。</span>
                  <Button kind="soft" size="sm" icon="add" disabled={busy} onClick={() => setPickerOpen(true)}>
                    选择模型
                  </Button>
                </div>
              ) : (
                <div className="flex flex-col gap-1">
                  {members.map((member, index) => {
                    const base = memberParts(member.model).base
                    const fullId = `${member.slug}/${base}`
                    const meta = candidateMap.get(fullId)
                    const light = isLightMember(member)
                    return (
                      <div
                        key={`${fullId}-${index}`}
                        className={cn(
                          "flex min-h-[48px] items-center gap-2.5 rounded-[13px] px-3 py-1.5",
                          index % 2 === 0 && "bg-jn-well",
                        )}
                      >
                        <span className="w-6 shrink-0 font-mono text-[12px] font-bold tabular-nums text-jn-text-3">
                          {String(index + 1).padStart(2, "0")}
                        </span>
                        <span className="grid size-6 shrink-0 place-items-center rounded-[8px] bg-jn-surface">
                          <PlatformLogo platform={meta?.platform ?? member.slug} size={15} />
                        </span>
                        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                          <code className="truncate font-mono text-[12.5px] font-semibold text-jn-text" title={routingMemberId(member)}>
                            {routingMemberId(member)}
                          </code>
                          <span className="truncate text-[11px] text-jn-text-3">
                            {meta?.summary ?? `来源 ${member.slug}`}
                          </span>
                        </span>
                        {mode === "intent" && (
                          <button
                            type="button"
                            disabled={busy}
                            onClick={() => setMembers((prev) => setMemberTier(prev, member, !light))}
                            className={cn(
                              "jn-interactive flex h-7 shrink-0 items-center gap-1 rounded-full border px-2.5 text-[11.5px] font-semibold",
                              light
                                ? "border-jn-line bg-jn-surface text-jn-text-2"
                                : "border-jn-primary-soft bg-jn-primary-wash text-jn-primary-ink",
                            )}
                            title="点击切换主力 / 轻量角色"
                          >
                            {light ? "轻量" : "主力"}
                            <Icon name="expand" size="xs" />
                          </button>
                        )}
                        <div className="flex shrink-0 items-center gap-0.5">
                          <IconButton
                            icon="collapse"
                            label="上移"
                            size="sm"
                            kind="ghost"
                            disabled={busy || index === 0}
                            onClick={() => moveMember(index, -1)}
                          />
                          <IconButton
                            icon="expand"
                            label="下移"
                            size="sm"
                            kind="ghost"
                            disabled={busy || index === members.length - 1}
                            onClick={() => moveMember(index, 1)}
                          />
                          <IconButton
                            icon="close"
                            label={`移除 ${fullId}`}
                            size="sm"
                            kind="ghost"
                            disabled={busy}
                            onClick={() => removeMember(index)}
                          />
                        </div>
                      </div>
                    )
                  })}
                </div>
              )}

              {intentErr && <p className="text-[11.5px] text-jn-warning">{intentErr}</p>}
            </section>
          </div>

          {/* 右侧选项栏 */}
          <aside className="flex min-w-0 flex-col gap-3">
            <section className="flex flex-col gap-3 rounded-jn-card border border-jn-line bg-jn-surface p-4 shadow-jn-surface">
              <span className="text-[13.5px] font-bold text-jn-text">更多选项（可选）</span>

              <div className="flex flex-col gap-1.5">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[12.5px] font-semibold text-jn-text">菜单里只显示这个组合</span>
                  <Switch
                    size="sm"
                    checked={hideMembers}
                    disabled={busy}
                    label="菜单里只显示这个组合"
                    onChange={setHideMembers}
                  />
                </div>
                <p className="text-[11.5px] leading-relaxed text-jn-text-3">
                  开启后，在 Agent 的模型列表里收起上面已包含的单独模型，让列表更干净；直接按原名调用仍照常可用。
                </p>
              </div>

              <div className="flex flex-col gap-1.5 border-t border-jn-line pt-2.5">
                <span className="text-[12.5px] font-semibold text-jn-text">默认思考强度</span>
                <Select
                  width="full"
                  label="默认思考强度"
                  value={sharedEffort}
                  disabled={busy || members.length === 0}
                  onChange={applyUniformEffort}
                  options={[
                    { value: "", label: "跟随 Agent 请求（默认）" },
                    ...MEMBER_EFFORTS.map((e) => ({ value: e, label: e })),
                  ]}
                />
              </div>
            </section>

            <section className="flex flex-col gap-2 rounded-jn-card border border-jn-line bg-jn-surface p-4 shadow-jn-surface">
              <span className="text-[13.5px] font-bold text-jn-text">正在使用此组合</span>
              {usedBy.length === 0 ? (
                <p className="text-[11.5px] leading-relaxed text-jn-text-3">
                  保存后前往「Agent」页，在默认模型下拉里选择 <code className="font-mono text-jn-text">group/{effectiveSlug || "combo"}</code> 即可生效。
                </p>
              ) : (
                <div className="flex flex-col gap-1.5">
                  {usedBy.map((item) => (
                    <div key={`${item.name}-${item.role}`} className="flex items-center justify-between gap-2 rounded-[10px] bg-jn-well px-2.5 py-2 text-[12px]">
                      <span className="truncate font-semibold text-jn-text">{item.name}</span>
                      <span className="shrink-0 text-[11px] text-jn-text-3">{item.role}</span>
                    </div>
                  ))}
                </div>
              )}
            </section>
          </aside>
        </div>
      </div>

      {/* S-05 ① 选择加入组合的模型弹窗 */}
      <GroupMemberPickerDialog
        open={pickerOpen}
        groupName={name.trim() || "新组合"}
        candidates={candidates}
        pools={pools}
        members={members}
        showRole={mode === "intent"}
        disabled={busy}
        onChange={setMembers}
        onClose={() => setPickerOpen(false)}
      />

      {!isNew && initial && (
        <ConfirmDialog
          open={confirmDelete}
          onOpenChange={setConfirmDelete}
          title={`删除组合「${initial.name}」？`}
          description={`删除后 Agent 无法再调用 group/${initial.slug}；组合内原有的厂商模型不受影响。`}
          confirmText="删除组合"
          kind="danger"
          loading={busy}
          onConfirm={() => {
            setConfirmDelete(false)
            void run(() => gatewayApi.groupDelete(initial.slug), `已删除组合「${initial.name}」`).then((ok) => {
              if (ok) onSaved()
            })
          }}
        />
      )}
    </div>
  )
}

function GroupMemberPickerDialog({
  open,
  groupName,
  candidates,
  pools,
  members,
  showRole,
  disabled,
  onChange,
  onClose,
}: {
  open: boolean
  groupName: string
  candidates: readonly CandidateOption[]
  pools: readonly VendorPoolDto[]
  members: RoutingMember[]
  showRole: boolean
  disabled: boolean
  onChange: (next: RoutingMember[]) => void
  onClose: () => void
}) {
  const [search, setSearch] = useState("")
  const [vendor, setVendor] = useState<string>("all")
  const q = search.trim().toLowerCase()

  const filtered = useMemo(() => {
    return candidates.filter((item) => {
      if (vendor !== "all" && item.slug !== vendor) return false
      if (!q) return true
      return item.id.toLowerCase().includes(q) || item.vendorName.toLowerCase().includes(q)
    })
  }, [candidates, vendor, q])

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => { if (!next) onClose() }}
      width="md"
      placement="top"
      title={`选择加入「${groupName}」的模型`}
      description={showRole ? "按难易省钱模式下，勾选后可在右侧切换「主力」或「轻量」。" : "同厂商多账号已自动合并成 1 条干净模型，勾选即可加入组合。"}
      footerStart={`已选 ${members.length} 个模型`}
      actions={
        <>
          <Button kind="ghost" size="md" onClick={onClose}>取消</Button>
          <Button kind="primary" size="md" icon="check" onClick={onClose}>完成</Button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        <Input
          size="md"
          icon="search"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder="搜索模型或厂商"
          aria-label="搜索候选模型"
        />
        <div className="flex flex-wrap items-center gap-1.5">
          {[
            { slug: "all", label: "全部" },
            ...pools.filter((p) => p.models.some((m) => m.enabled)).map((p) => ({ slug: p.pool_slug, label: p.vendor_name })),
          ].map((chip) => {
            const active = vendor === chip.slug
            return (
              <button
                key={chip.slug}
                type="button"
                onClick={() => setVendor(chip.slug)}
                className={cn(
                  "jn-interactive h-7 rounded-full px-3 text-[11.5px] font-semibold",
                  active ? "bg-jn-primary-soft text-jn-primary-ink" : "bg-jn-well text-jn-text-2 hover:text-jn-text",
                )}
              >
                {chip.label}
              </button>
            )
          })}
        </div>

        <div className="jn-scroll flex h-[320px] flex-col gap-1.5 overflow-y-auto pr-0.5 [scrollbar-gutter:stable]">
          {filtered.length === 0 ? (
            <p className="py-8 text-center text-xs text-jn-text-3">
              {candidates.length === 0 ? "还没有已开启的厂商模型，请先在模型池里勾选开启模型。" : "没有匹配的模型。"}
            </p>
          ) : (
            filtered.map((item) => {
              const target: RoutingMember = { slug: item.slug, model: item.model }
              const checked = hasRoutingMember(members, target)
              const existing = members.find((m) => m.slug === item.slug && memberParts(m.model).base === item.model)
              const light = existing ? isLightMember(existing) : false
              return (
                <div
                  key={item.id}
                  onClick={() => { if (!disabled) onChange(toggleRoutingMember(members, target)) }}
                  className={cn(
                    "jn-interactive flex min-h-[52px] cursor-pointer items-center gap-2.5 rounded-[14px] border px-3 py-2",
                    checked
                      ? "border-jn-primary-soft bg-jn-primary-wash"
                      : "border-transparent bg-jn-well hover:bg-jn-track/60",
                  )}
                >
                  <span onClick={(e) => e.stopPropagation()}>
                    <Checkbox
                      checked={checked}
                      disabled={disabled}
                      aria-label={`选择 ${item.id}`}
                      onChange={() => onChange(toggleRoutingMember(members, target))}
                    />
                  </span>
                  <span className="grid size-6 shrink-0 place-items-center rounded-[7px] bg-jn-surface">
                    <PlatformLogo platform={item.platform} size={14} />
                  </span>
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <code className="truncate font-mono text-[12px] font-semibold text-jn-text">{item.id}</code>
                    <span className="truncate text-[11px] text-jn-text-3">{item.summary}</span>
                  </span>
                  {checked && showRole && (
                    <button
                      type="button"
                      disabled={disabled}
                      onClick={(e) => {
                        e.stopPropagation()
                        onChange(setMemberTier(members, target, !light))
                      }}
                      className={cn(
                        "jn-interactive flex h-6.5 shrink-0 items-center gap-1 rounded-full border border-jn-line bg-jn-surface px-2.5 text-[11px] font-semibold",
                        light ? "text-jn-text-2" : "text-jn-primary-ink",
                      )}
                    >
                      {light ? "轻量" : "主力"}
                      <Icon name="expand" size="xs" />
                    </button>
                  )}
                </div>
              )
            })
          )}
        </div>
      </div>
    </Dialog>
  )
}
