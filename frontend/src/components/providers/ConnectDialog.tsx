import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { SelectField } from "@/components/ui/SelectField"
import { Icon } from "@/icons"
import { isTauri } from "@/lib/api"
import {
  API_PROTOCOLS,
  OPENCODE_SERVICES,
  canEnterManualModel,
  choiceSkipsRemoteFetch,
  findBaseUrlChoice,
  modelFetchErrorText,
  presetModelsFor,
  protocolBaseUrlHint,
  providerEntry,
  quotaSupportFor,
  type ProviderId
} from "@/lib/providerCatalog"
import { cn } from "@/lib/utils"
import { Collapse } from "@/motion"
import {
  Button,
  Checkbox,
  ConfirmDialog,
  Tabs,
  Tag,
  Dialog as UiDialog
} from "@/ui"
import {
  Field,
  ModelPicker,
  PlatformSwitcher,
  ProtocolUrlsField,
  SubscriptionSection,
  SupportedProtocolsField,
  TextInput
} from "./ConnectionFields"
import { QuotaExtrasDraftSection } from "./QuotaExtrasSection"
import { useConnectionDraft, type ConnectActions } from "./useConnectionDraft"
export { ModelPicker } from "./ConnectionFields"
export type { ConnectActions } from "./useConnectionDraft"

export function ConnectDialog({ platform: initialPlatform, actions, onClose, onSaved }: {
  platform: ProviderId
  actions: ConnectActions
  onClose: () => void
  onSaved?: () => void
}) {
  const {
    t,
    provider,
    entry,
    platform,
    service,
    setService,
    mode,
    setMode,
    name,
    setName,
    error,
    setError,
    saving,
    savingRef,
    detecting,
    setDetection,
    loginRequest,
    browser,
    actualDetection,
    baseUrl,
    setBaseUrl,
    secret,
    setSecret,
    secretVisible,
    setSecretVisible,
    models,
    model,
    setModel,
    protocol,
    setProtocol,
    supportedProtocols,
    setSupportedProtocols,
    protocolUrls,
    setProtocolUrls,
    fetching,
    modelRequest,
    pendingPlatform,
    setPendingPlatform,
    manualModel,
    setManualModel,
    modelError,
    askVerify,
    setAskVerify,
    verifying,
    verifyResult,
    confirmDiscard,
    setConfirmDiscard,
    autoServe,
    setAutoServe,
    extrasDraft,
    setExtrasDraft,
    resetVerification,
    custom,
    presetApi,
    siblings,
    tabs,
    reason,
    hasDraft,
    switchPlatform,
    detect,
    invalidateModels,
    cancelFetch,
    fetchModels,
    verifyModel,
    nameError,
    urlError,
    canSave,
    canPool,
    peerCount,
    save,
  } = useConnectionDraft({ platform: initialPlatform, actions, onClose, onSaved })
  return (
    <UiDialog
      open
      onOpenChange={(open) => {
        if (open || savingRef.current) return
        if (hasDraft) setConfirmDiscard(true)
        else onClose()
      }}
      preventClose={saving}
      width="lg"
      panelClassName="h-[min(660px,calc(100dvh-100px))]"
      title={custom ? t("新建自定义供应商连接") : mode === "subscription" ? t("新建订阅连接") : t("新建 API Key 连接")}
      description={
        mode === "subscription"
          ? t("读取官方客户端的当前登录，或在浏览器授权页切换账号；验证通过后即可保存。")
          : t("填写地址与密钥后获取模型，再从列表选择；保存时后端会验证。")
      }
      subheader={
        <fieldset disabled={saving} className="flex min-w-0 flex-col gap-3 border-0 p-0">
          <div className="flex h-10 items-center gap-2.5">
            <span className="grid size-8 place-items-center rounded-[10px] bg-jn-well"><PlatformLogo platform={provider} size={20} /></span>
            <span className="text-sm font-semibold text-jn-text">{t(entry.name)}</span>
            <span className="flex-1" />
            {!tabs && !custom && <Tag>{mode === "subscription" ? t("当前仅订阅") : t("当前仅 API Key")}</Tag>}
            <PlatformSwitcher
              current={provider}
              onPick={(next) => {
                if (savingRef.current) return
                if (next === provider) return
                if (hasDraft) setPendingPlatform(next)
                else switchPlatform(next)
              }}
            />
          </div>
          <Collapse open={Boolean(pendingPlatform)}>
            {pendingPlatform && (
              <div role="alert" className="flex items-center gap-3 rounded-[14px] border border-jn-line bg-jn-well px-4 py-2.5 text-xs text-jn-text">
                <span className="min-w-0 flex-1">{t("更换为 {name} 会清空已填写的内容与检测结果。", { name: t(providerEntry(pendingPlatform).name) })}</span>
                <Button size="sm" kind="ghost" disabled={saving} onClick={() => setPendingPlatform(null)}>{t("继续填写")}</Button>
                <Button size="sm" kind="soft" disabled={saving} onClick={() => switchPlatform(pendingPlatform)}>{t("更换平台")}</Button>
              </div>
            )}
          </Collapse>
          {(siblings.length > 1 || tabs) && (
            <div className="flex flex-wrap items-center gap-2.5">
              {siblings.length > 1 && (
                <Tabs
                  style="segment"
                  value={provider}
                  onChange={(next) => {
                    if (savingRef.current || next === provider) return
                    if (hasDraft) setPendingPlatform(next)
                    else switchPlatform(next)
                  }}
                  items={siblings.map((sibling) => ({ key: sibling.id, label: sibling.label }))}
                />
              )}
              {tabs && (
                <Tabs
                  style="segment"
                  value={mode}
                  onChange={(value) => {
                    if (!savingRef.current && value !== mode) {
                      invalidateModels()
                      setMode(value)
                      setError(null)
                    }
                  }}
                  items={[
                    { key: "subscription", label: t("订阅") },
                    { key: "apiKey", label: "API Key" },
                  ]}
                />
              )}
            </div>
          )}
          {!tabs && reason && <p className="text-xs text-jn-text-3">{reason}</p>}
        </fieldset>
      }
      actions={
        <>
          <Button kind="ghost" size="md" disabled={saving} onClick={() => (hasDraft ? setConfirmDiscard(true) : onClose())}>{t("取消")}</Button>
          <Button kind="primary" size="md" icon="check" loading={saving} disabled={!canSave} onClick={() => void save()}>
            {saving ? (mode === "apiKey" ? t("正在验证") : t("正在保存")) : t("保存连接")}
          </Button>
        </>
      }
    >
      <fieldset disabled={saving} className="flex min-w-0 flex-col gap-3.5 border-0 p-0">

            {mode === "subscription" ? (
              <Field label={t("账号")} hint={actualDetection?.found ? t("账号来自本机登录或官方授权，保存时自动识别。") : t("读取本地登录或完成浏览器授权后显示账号。")}>
                {(id) => <TextInput id={id} value={actualDetection?.account ?? ""} onChange={() => {}} readOnly placeholder={actualDetection?.found ? t("未获取账号标识") : t("尚未获取账号")} />}
              </Field>
            ) : (
              <Field label={custom ? t("名称 *") : t("连接名称 *")} hint={t("用于区分多个账号或服务，不影响供应商配置。")} error={name && nameError ? nameError : null}>
                {(id) => <TextInput id={id} value={name} onChange={setName} placeholder={custom ? t("例如：公司内部网关") : t("例如：工作 API")} />}
              </Field>
            )}

            {platform==="opencode" && <label className="text-xs text-jn-text">{t("模型服务")}<SelectField width="full" label={t("模型服务")} className="mt-2 h-10" value={service} options={OPENCODE_SERVICES.map(s=>({value:s.id,label:t(s.label)}))} onValueChange={value=>{const selected=OPENCODE_SERVICES.find(s=>s.id===value)!;setService(selected.id);setMode(selected.mode);setBaseUrl(selected.baseUrl);setSecret("");setDetection(null);invalidateModels()}} /></label>}
            {mode === "subscription" ? (
              <>
              <SubscriptionSection
                platform={platform}
                providerName={t(entry.name)}
                detecting={detecting || browser.pending}
                detection={actualDetection}
                onDetect={() => void detect()}
                browserPending={browser.pending}
                browserMessage={browser.message}
                browserLoginUrl={browser.loginUrl}
                browserSupported={browser.supported}
                browserReady={!!browser.detection?.found}
                onBrowser={() => { if (savingRef.current) return; ++loginRequest.current; setDetection(null); setError(null); void browser.start() }}
                tabs={tabs}
              />
              </>
            ) : (
              <>
                {(custom || platform === "mimo" || platform === "minimax" || platform === "codearts" || platform === "ollama") && (
                  <SupportedProtocolsField
                    primary={protocol}
                    selected={supportedProtocols}
                    protocols={custom ? API_PROTOCOLS : ["openai", "anthropic"]}
                    showAllPreset={custom}
                    onChange={(nextSelected, nextPrimary) => {
                      const protoChanged = nextPrimary !== protocol
                      setSupportedProtocols(nextSelected)
                      setProtocol(nextPrimary)
                      if (protoChanged) invalidateModels()
                    }}
                  />
                )}
                {entry.baseUrlChoices && (
                  <label className="text-xs text-jn-text">
                    {t("服务套餐与协议")}
                    <SelectField
                      width="full"
                      label={t("服务套餐与协议")}
                      placeholder={t("自定义地址")}
                      className="mt-2 h-10"
                      value={findBaseUrlChoice(entry, baseUrl)?.value ?? ""}
                      options={entry.baseUrlChoices.map((c) => ({ value: c.value, label: t(c.label) }))}
                      onValueChange={(value) => {
                        const choice = entry.baseUrlChoices!.find((c) => c.value === value)!
                        setBaseUrl(choice.value)
                        setProtocol(choice.protocol)
                        setSupportedProtocols([choice.protocol])
                        setManualModel(false)
                        invalidateModels(choice.value)
                      }}
                    />
                  </label>
                )}
                {(() => {
                  const qs = quotaSupportFor(entry, baseUrl)
                  if (!qs) return null
                  const isConsoleOnly = qs === "console-only"
                  const text =
                    qs === "key-plan"
                      ? t("已内置套餐额度查询：保存此 API Key 后即可在账号管理与灵动岛查看实时额度窗口。")
                      : qs === "extras-aksk"
                        ? t("套餐通过此 API Key 推理；可在下方「套餐额度凭据（选填）」一并填入只读 IAM/CAM 密钥以实时查询套餐窗口。")
                        : qs === "extras-session"
                          ? t("套餐通过此 API Key 推理；可在下方「套餐额度凭据（选填）」绑定 StepFun 官网会话以实时查询 5h / 周 / 积分额度。")
                          : qs === "console-only"
                            ? t("该套餐通过专属地址 + API Key 直接推理（已预载官方套餐模型）；厂商官方暂未开放编程套餐余量查询接口，余量需在其云控制台查看。")
                            : t("支持凭此 API Key 自动查询官方钱包余额。")
                  return (
                    <div
                      className={cn(
                        "flex items-start gap-2 rounded-[10px] px-3 py-2 text-[11.5px] leading-relaxed",
                        isConsoleOnly ? "bg-jn-well text-jn-text-2" : "bg-jn-primary-wash/80 text-jn-primary-ink",
                      )}
                    >
                      <Icon name="shield" size="xs" className={cn("mt-0.5 shrink-0", isConsoleOnly ? "text-jn-text-3" : "text-jn-primary")} />
                      <span>{text}</span>
                    </div>
                  )
                })()}
                <Field label="Base URL *" hint={entry.baseUrl?.locked ? t("该服务限定官方地址，不开放编辑。") : undefined} error={urlError}>
                  {(id) => (
                    <TextInput
                      id={id}
                      value={baseUrl}
                      readOnly={platform==="opencode"?service!=="openai-compatible":entry.baseUrl?.locked}
                      onChange={(value) => { setBaseUrl(value); invalidateModels(value) }}
                      placeholder={t("请输入完整地址，例如 {hint}", { hint: custom ? protocolBaseUrlHint(protocol) : "https://api.example.com/v1" })}
                      mono
                    />
                  )}
                </Field>
                {custom && (
                  <ProtocolUrlsField
                    protocols={supportedProtocols}
                    urls={protocolUrls}
                    onChange={(next) => { setProtocolUrls(next); invalidateModels() }}
                  />
                )}
                <Field label="API Key *" hint={t("默认隐藏；点击眼睛临时显示。")}>
                  {(id) => (
                    <TextInput
                      id={id}
                      value={secret}
                      onChange={(value) => { setSecret(value); invalidateModels() }}
                      // 离开输入区后恢复遮罩（画板 29）
                      onBlur={() => setSecretVisible(false)}
                      type={secretVisible ? "text" : "password"}
                      placeholder={t("粘贴 API Key")}
                      mono
                      trailing={
                        <button
                          type="button"
                          aria-label={secretVisible ? t("隐藏 API Key") : t("显示 API Key")}
                          onMouseDown={(event) => event.preventDefault()}
                          onClick={() => setSecretVisible((value) => !value)}
                          className="grid size-6 place-items-center rounded text-jn-text-3 hover:text-jn-text"
                        >
                          {secretVisible ? <Icon name="eye" aria-hidden className="size-4" /> : <Icon name="eyeOff" aria-hidden className="size-4" />}
                        </button>
                      }
                    />
                  )}
                </Field>
                <div className="flex flex-col gap-2">
                  {custom && manualModel && modelError && !fetching && (
                    <div role="alert" className="flex items-center gap-2.5 rounded-lg bg-jn-danger-soft px-2.5 py-2 text-[12px] text-jn-danger">
                      <Icon name="danger" aria-hidden className="size-3.5 shrink-0" />
                      <span className="min-w-0 flex-1 break-all">{modelFetchErrorText(modelError)}</span>
                    </div>
                  )}
                  <span className="text-xs font-medium text-jn-text">{manualModel ? t("模型 ID *") : t("默认模型 *")}</span>
                  <div className="flex gap-2">
                    {manualModel ? (
                      <div className="min-w-0 flex-1">
                        <TextInput id="manual-model" value={model} disabled={fetching || verifying} onChange={(value) => { modelRequest.current++; resetVerification(); setModel(value) }} placeholder={t("输入服务支持的完整模型 ID")} mono />
                      </div>
                    ) : (
                      <ModelPicker models={models} value={model} onChange={setModel} />
                    )}
                    {fetching ? (
                      <Button kind="ghost" size="md" onClick={cancelFetch}>{t("取消获取")}</Button>
                    ) : (
                      <Button
                        kind="soft"
                        size="md"
                        icon="refresh"
                        disabled={verifying || !baseUrl.trim() || Boolean(urlError) || !secret.trim() || !isTauri}
                        onClick={() => void fetchModels()}
                      >
                        {custom ? (models.length ? t("重新获取") : t("获取模型")) : models.length || modelError ? t("重新获取") : t("获取模型")}
                      </Button>
                    )}
                    {platform === "zcode" && manualModel && (
                      <Button kind="ghost" size="md" icon="success" loading={verifying} disabled={fetching || verifying || !model.trim() || !secret.trim() || !isTauri} onClick={() => setAskVerify(true)}>
                        {verifying ? t("正在验证") : t("验证模型")}
                      </Button>
                    )}
                  </div>
                  {platform === "zcode" && manualModel && (
                    <>
                      {askVerify && (
                        <div role="alertdialog" aria-label={t("验证模型")} className="flex items-center gap-3 rounded-[14px] border border-jn-line bg-jn-well px-4 py-2.5 text-xs text-jn-text">
                          <span className="min-w-0 flex-1">{t("验证会向服务发送一次最小请求，可能产生少量 API 用量。")}</span>
                          <Button size="sm" kind="ghost" onClick={() => setAskVerify(false)}>{t("取消")}</Button>
                          <Button size="sm" kind="soft" disabled={fetching || verifying} onClick={() => void verifyModel()}>{t("继续验证")}</Button>
                        </div>
                      )}
                      <span role={verifyResult?.ok === false ? "alert" : "status"} className={cn("flex items-center gap-1.5 text-[12px]", verifyResult ? verifyResult.ok ? "text-jn-primary-ink" : "text-jn-danger" : "text-jn-text-3")}>
                        {verifyResult?.ok && <Icon name="success" aria-hidden className="size-3.5 shrink-0" />}
                        {verifying ? t("正在验证模型，请等待服务返回…") : verifyResult?.message ?? t("未验证 · 验证模型通过后才能保存连接。")}
                      </span>
                    </>
                  )}
                  {fetching ? (
                    <span role="status" className="flex items-center gap-1.5 text-[12px] text-jn-text-3">
                      <Icon name="loading" aria-hidden className="size-3 animate-spin" />{t("正在获取可用模型…等待接口返回，请勿重复提交。")}
                    </span>
                  ) : modelError && !(custom && manualModel) ? (
                    <div role="alert" className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[12px]">
                      <span className="text-jn-danger">{t("获取失败：{error}", { error: modelError })}</span>
                      {!manualModel && canEnterManualModel(platform, modelError) && (
                        <button type="button" onClick={() => { setManualModel(true); setModel("") }} className="font-medium text-jn-primary-ink hover:underline">
                          {t("手动填写模型")}
                        </button>
                      )}
                    </div>
                  ) : (
                    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[12px] text-jn-text-3">
                      <span>
                        {presetApi
                          ? manualModel
                            ? t("手填模型后即可保存，作为接口可达的依据；可切换回列表或点击「获取模型」。")
                            : choiceSkipsRemoteFetch(entry, baseUrl)
                              ? t("该套餐端点无独立模型枚举接口，已预载官方套餐模型；如需自定义接入点（如 ep-…）可手填。")
                              : presetModelsFor(entry, baseUrl).length > 0
                                ? t("已预载官方套餐模型，可直接选择；也可填密钥后点「获取模型」刷新或手动填写。")
                                : t("填写地址与密钥后点击「获取模型」，再从下拉框选择；模型接口不可用时改为手填模型 ID。")
                          : manualModel ? platform === "zcode" ? t("模型接口不支持枚举时手动填写；验证当前模型后再保存。") : t("模型接口不支持枚举时手动填写；保存时会验证地址与密钥。") : t("填写地址与密钥后点击「获取模型」，再从下拉框选择；修改后需重新获取。")}
                      </span>
                      {presetApi && !manualModel && models.length > 0 && (
                        <button type="button" onClick={() => setManualModel(true)} className="font-medium text-jn-primary-ink hover:underline">
                          {t("手动填写模型")}
                        </button>
                      )}
                      {presetApi && manualModel && models.length > 0 && (
                        <button type="button" onClick={() => { setManualModel(false); setModel((cur) => (models.includes(cur) ? cur : "")) }} className="font-medium text-jn-primary-ink hover:underline">
                          {t("从预设列表选择")}
                        </button>
                      )}
                    </div>
                  )}
                </div>
                <QuotaExtrasDraftSection
                  baseUrl={baseUrl}
                  draft={extrasDraft}
                  onChange={setExtrasDraft}
                />
              </>
            )}
          {canPool && (
            <div
              onClick={() => { if (!saving) setAutoServe((v) => !v) }}
              className="jn-interactive flex cursor-pointer items-center gap-2.5 rounded-[12px] bg-jn-primary-wash px-3 py-2.5"
            >
              <span onClick={(e) => e.stopPropagation()}>
                <Checkbox
                  checked={autoServe}
                  disabled={saving}
                  aria-label={t("保存后加入模型池")}
                  onChange={setAutoServe}
                />
              </span>
              <span className="min-w-0 flex-1 text-[12px] font-semibold text-jn-primary-ink">
                {peerCount > 0
                  ? t("保存后加入模型池（与现有 {count} 个 {name} 账号/Key 自动合并轮替）", { count: peerCount, name: t(entry.name) })
                  : t("保存后自动加入模型池（同厂商多账号自动合并轮替）")}
              </span>
            </div>
          )}
          {(error || browser.error) && <p role="alert" className="text-xs text-jn-danger">{error || browser.error}</p>}
      </fieldset>
      <ConfirmDialog
        open={confirmDiscard}
        onOpenChange={setConfirmDiscard}
        title={t("放弃未保存的更改？")}
        description={t("已填写的内容不会保存。")}
        cancelText={t("继续编辑")}
        confirmText={t("放弃更改")}
        loading={saving}
        onConfirm={onClose}
      />
    </UiDialog>
  )
}
