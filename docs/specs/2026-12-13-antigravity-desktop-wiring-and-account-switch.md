# Antigravity 桌面端接入与官方多账号切号方案

- **初稿日期**：2026-12-13
- **修订日期**：2026-12-14（已对齐前置改造后的最新架构：`agents/wiring/`、Direct / DirectBridge 双轨、`agents/desktop.rs`、`gateway/adapter/antigravity.rs`、`gateway/model_name.rs`、`auth/local_active.rs`）
- **状态**：已对齐最新架构，可直接按功能分期实施
- **决策**：以下两项功能**相互独立**、边界清晰，可先后独立落地：
  - **功能 A（一期：模型路由 Relay + 直连 Direct / DirectBridge）**：Antigravity 桌面端接入 Jolu 供应商模型（支持模型路由多源切换、单供应商原生直连与跨协议桥接，免 Google 登录，一键断开还原）
  - **功能 B（独立排期）**：Antigravity 官方多账号切号（基于系统凭据库在多个 Google 账号间切换，保留官方直连与实验功能）

---

## 1. 背景与 Jolu 最新现状（截至 2026-12-14）

- **接线架构已迁移升级**：
  - 本机所有 Agent 接线已迁至 `backend/src/agents/wiring/`（`specs.rs`、`antigravity.rs`、`direct.rs`、`direct_bridge.rs`、`direct_extra.rs`、`store.rs`）；原 `backend/src/gateway/wiring/` 仅保留 WSL 接线（`wsl.rs`）。
  - `AgentSpec` 已升级为 **Relay（模型路由） + Direct / DirectBridge（直连单一供应商）** 双轨体系（`direct: Option<DirectSpec>`，前端 `frontend/src/lib/agentPage.ts` 支持 `relay | direct | direct_bridge` 三态）。
- **已有可复用基础**：
  - `backend/src/agents/wiring/antigravity.rs` + `specs.rs`（`id: "antigravity"`）：仅覆盖 **Antigravity CLI（`agy`）**（`settings.json` + `jolu-agy.cmd`）。
  - `backend/src/agents/desktop.rs`：统一的 Windows 卸载注册表 + `winget` 桌面端版本检测框架，可直接用于识别 Antigravity 桌面端版本（区分 `< 2.30` 与 `>= 2.30` 配置文件路径）。
  - `backend/src/gateway/model_name.rs`：已实现 `strip_markers_and_effort` 与 `apply_inline_effort`，Chat 协议下已支持把 `<id>:<effort>` 内联档位自动写入 `reasoning_effort`。
  - `backend/src/auth/local_active.rs`：已建立本机生效凭证状态机（`matched` / `unregistered` / `gateway_wired` / `external_proxy`）。
  - `backend/src/gateway/adapter/antigravity.rs`：已合入 `agy acp --sandbox` 常驻桥，将本机 Google 账号额度作为网关模型来源（**与本方案存在回环与切号联动约束，见 §2.4**）。
- **缺口**：Antigravity 桌面客户端（2.15+ / 2.30+）尚未接入 Jolu 的 Relay 与 Direct / DirectBridge，目前仅做只读用量采集与会话读取。
- **本机核实**：Windows 本机存在 `%USERPROFILE%\.gemini\config\config.json`（含 `plugins`、`sidecars` 等配置）以及桌面端进程 `%LOCALAPPDATA%\Programs\antigravity\Antigravity.exe`。

---

## 2. 社区参考调研与关键踩坑清单

基于对 `yetone/magpie`（`internal/agent/antigravity.go`、`internal/gateway/antigravity_models.go`、`internal/provider/agy_switch.go`、`agy_acp.go`、`agy_keyring_windows.go`）与 `farion1231/cc-switch`（`docs/agy-integration-zh.md`、`docs/agy-route-stack-design-zh.md`、`src-tauri/src/services/agy_account/`）源码与实测文档的调研：

### 2.1 官方接入机制：Enterprise Gateway

Antigravity 桌面端（2.15 起）支持 Google 官方 **Enterprise Gateway** 配置。配置文件路径按版本区分：
- **2.30 及以上**：`~/.gemini/config/config.json`（Windows 为 `%USERPROFILE%\.gemini\config\config.json`）
- **2.29 及以前**：`~/.antigravity/settings.json`

Relay / DirectBridge 模式配置示例（OpenAI 协议 + 动态目录）：

```json
{
  "gateway": {
    "enabled": true,
    "url": "http://127.0.0.1:<port>",
    "apiKey": "<jolu-agent-token>",
    "wireProtocol": "openai"
  },
  "models": {
    "defaultModelId": "<model-id>",
    "listSource": "http://127.0.0.1:<port>/v1/models?format=antigravity"
  }
}
```

Native Direct 模式配置示例（直连单一上游 API Key，不经模型路由）：

```json
{
  "gateway": {
    "enabled": true,
    "url": "https://api.example.com",
    "apiKey": "<upstream-api-key>",
    "wireProtocol": "openai"
  },
  "models": {
    "defaultModelId": "<model-id>",
    "list": [
      {
        "modelId": "<model-id>",
        "displayName": "<display-name>",
        "maxTokens": 128000,
        "maxOutputTokens": 16384,
        "supportsThinking": true
      }
    ]
  }
}
```

> 若 Native Direct 选择 `genai` 协议，则 `wireProtocol: "genai"`，地址去尾 `/v1beta`（默认 `https://generativelanguage.googleapis.com`），并补充 `"customHeaders": { "x-goog-api-key": "<upstream-api-key>" }`（Antigravity 默认只发 `Authorization: Bearer`，部分 Gemini 兼容上游需要 `x-goog-api-key` 兜底）。

### 2.2 magpie 与 CCS 路线对比及 Jolu 取舍

| 维度 | magpie | CC Switch（CCS） | Jolu 最新取舍 |
|---|---|---|---|
| **Relay 模型路由** | 固定 `wireProtocol: "openai"` + `models.listSource` 指向 `/v1/models?format=antigravity` | 支持 `genai` / `openai`，不做跨协议转换 | **采纳 magpie 路线**：Jolu 已有全协议转换网关，Relay 固定 `openai` + 动态目录，全池模型统一接入 |
| **Direct 直连单供应商** | 无独立直连 | 直连支持 `genai` / `openai`（`openai` 必须内联 `models.list` 与上下文校验） | **纳入 Jolu 既有 Direct / DirectBridge 体系**：`openai` / `gemini` 走原生直连，其余协议走 `DirectBridge` 桥接 |
| **思考强度（Effort）** | `<名> (Low/Medium/High/XHigh/Max)` + `<id>:<level>`，触发桌面端「Thinking effort」子菜单 | 代理层 `@effort-<档位>` 变体，剥离后改写 `reasoning_effort` / `thinkingLevel`（删 `thinkingBudget`） | **直接复用 Jolu 既有 `gateway/model_name.rs` 的 `:effort` 机制**，目录层按桌面端分组命名输出 |
| **登录互斥与切号** | 提示互斥；官方模型经本地 `agy` 桥接 | 遵守协议红线，官方不进网关；支持官方多账号系统凭据切号 | **功能 A 与功能 B 解耦**，并针对 Jolu 已有的 `agy acp` 反代桥增加防死循环保护 |

### 2.3 已实测的桌面端关键踩坑清单

1. **版本路径差异**：2.30+ 只读 `~/.gemini/config/config.json`，2.29- 只读 `~/.antigravity/settings.json`；写错文件会被忽略并退回要求 Google 登录。接线时主写 `config.json`，若旧版 `settings.json` 存在或 `agents/desktop.rs` 检测到版本 `< 2.30` 则同步处理。
2. **`gateway.url` 尾路径规则（极易踩坑）**：Antigravity 会自己拼 `/v1/chat/completions`（`openai`）或 `/v1beta/models/...`（`genai`）。因此 `gateway.url` **必须去掉末尾的 `/v1` 或 `/v1beta`**（注意与 `direct_extra::normalize_direct_base` 默认给 OpenAI 补 `/v1` 的行为相反，必须单独规范化！）。
3. **仅启动时读取**：桌面端只在启动时读取一次 `config.json` 和模型清单；接入、切换直连源、断开、增删模型后均需**重启桌面端**生效。
4. **32 条目硬上限**：桌面端 language server 最多接受 **32** 个网关模型条目，超出直接跳过（`exceeded the maximum placeholder limit (32)`）。展开多档思考强度时必须裁剪，优先保障当前 `defaultModelId` 及其全部档位。
5. **上下文与输出上限硬校验**：
   - OpenAI 协议读标准 `/v1/models` 只看 ID，不认 `context_window`；
   - 非 `gemini` / `gpt` / `claude` 子串命名的模型如果不提供 `maxTokens` 会直接报 `maxMessageTokens must be positive`；
   - **必须满足 `maxTokens >= maxOutputTokens * 2`**（否则同样报 `maxMessageTokens must be positive`）；
   - 通过 `models.listSource`（Relay / DirectBridge）或内联 `models.list`（OpenAI Native Direct）下发完整且合法的 `maxTokens` / `maxOutputTokens`（未知时给安全兜底值如 `128000 / 16384`）。
6. **禁止字段**：模型条目中**不得写入 `supportedMimeTypes`**，否则整份网关配置会失效并报 `authentication required`。
7. **高优先级覆盖**：系统级 `admin_settings.json`（Windows：`%ProgramData%\Antigravity\admin_settings.json`；macOS：`/Library/Application Support/Antigravity/admin_settings.json`；Linux：`/etc/antigravity/admin_settings.json`）及环境变量 `AGY_LLM_GATEWAY_*` 会逐字段压过 `config.json`，状态检查需明确告警。
8. **WSL 模式限制**：桌面端连 WSL 时读发行版内的 `~/.gemini/config/config.json`，且拒绝非 `127.0.0.1` 的明文 `http://`（报 `uses plain http to a non-loopback host` 并退回登录）。一期聚焦本机，WSL 后续复用 `gateway/wiring/wsl.rs` 扩展。
9. **与 `agy` CLI 联动**：新版 `agy` CLI 也会读取 `~/.gemini/config/config.json` 的 `gateway` 字段；桌面端开启网关后，直接运行 `agy` 会一并走该网关，断开后一起恢复。

### 2.4 与 Jolu 现有 `agy acp` 订阅反代桥的冲突防护（新增重点）

Jolu 已内置 `backend/src/gateway/adapter/antigravity.rs`，通过常驻 `agy acp --sandbox` 子进程将本机 Google 登录额度作为网关上游来源。它与本方案存在两处强耦合，必须显式防护：

1. **回环死循环防护（功能 A 必须处理）**：
   - `agy acp --sandbox` 本身也是 `agy` 进程，会读取 `~/.gemini/config/config.json` 中的 `gateway`。
   - 如果桌面端已接入 Jolu 网关（写了 `config.json`）**同时**用户又在模型池启用了 `antigravity` 订阅源，则 `agy acp` 启动时会失去 Google 登录或把请求重新打回 Jolu 网关，造成**自调用死循环 / 鉴权失败**。
   - **防护策略**：
     - 实施前先真机实测 `agy acp --sandbox` 是否可通过 `AGY_LLM_GATEWAY_ENABLED=false` 或独立隔离配置目录（如 `--gemini_dir`）绕开 `config.json` 的网关设置；
     - 若 `agy` 不支持环境变量关闭或隔离目录不生效，则：① 在 `GET /v1/models?format=antigravity` 与桌面端路由中**自动排除 `platform == "antigravity"` 的订阅上游**防回环；② 在接线前/界面上检测并明确提示“桌面端接入网关期间，基于本机登录的 Antigravity 订阅来源不可用”。
2. **切号前停桥（功能 B 必须处理）**：
   - 执行官方多账号切号写回系统凭据库前，除检查本机活跃会话外，**必须先优雅停止 `gateway/adapter/antigravity.rs` 的 `BRIDGE` 常驻进程**，防止旧进程继续使用旧号或把旧 token 回写覆盖。

---

## 3. 功能 A（一期）：Antigravity 桌面端接入（Relay + Direct / DirectBridge）

### 3.1 Agent 注册与安装探测

- **Agent ID**：`antigravity-desktop`（与现有 CLI 项 `antigravity` 清晰分离）。
- **注册落点**：
  - `backend/src/agents/wiring/antigravity_desktop.rs`（新建：Relay 接线/还原、配置快照、`admin_settings.json` / `AGY_LLM_GATEWAY_*` 冲突检查、Direct 读写辅助）
  - `backend/src/agents/wiring/specs.rs`（注册 `AgentSpec`，`id: "antigravity-desktop"`，`direct: Some(DirectSpec { flavor: DirectFlavor::AntigravityDesktop, supports_api: true, supports_auth: false, additive: false })`，`ua: &["antigravity/hub"]`）
  - `backend/src/agents/desktop.rs` & `backend/src/agents/discovery.rs`（增加 Antigravity 桌面端探测：Windows 注册表 / `%LOCALAPPDATA%\Programs\antigravity\Antigravity.exe`、macOS `/Applications/Antigravity.app`、特征文件 `~/.gemini/antigravity/agyhub_summaries_proto.pb` / `~/.gemini/config/config.json`，解析版本号用于 `< 2.30` 兼容判定）
  - `backend/src/auth/local_active.rs`（补充读取 `config.json` 的 `gateway`，接入 Jolu 时准确回报 `antigravity` 的 `state = "gateway_wired"`；直连第三方 API Key 时按脱敏指纹匹配已存连接）
  - `frontend/src/lib/agentPage.ts`（`AGENT_PLATFORM` 补充 `"antigravity-desktop": "antigravity"`，复用会话、Skills、用量统计与官方 Logo）

### 3.2 模式 1：Relay（模型路由模式）

1. **配置写入与安全快照（`agents/wiring/antigravity_desktop.rs`）**
   - 主文件：`~/.gemini/config/config.json`（若检测到旧版 `< 2.30` 或 `~/.antigravity/settings.json` 已存在则同步处理）。
   - 写入字段：
     - `gateway`: `{ "enabled": true, "url": "<jolu-gateway-base>", "apiKey": "<jolu-agent-token>", "wireProtocol": "openai" }`（`url` 不带 `/v1`）
     - `models.listSource`: `<jolu-gateway-base>/v1/models?format=antigravity`
     - `models.defaultModelId`: 当前选中模型 ID（若该模型在目录中展开了多档思考强度，则写对应 `<id>:<default_level>`）
     - 删除 `models.list`（避免覆盖或截断 `listSource` 元数据）
     - **绝不触碰** `plugins`、`sidecars`、`userSettings` 等其他顶层键。
   - **快照与还原**：首次接入时按既有机密快照机制保存原有 `gateway`、`models.defaultModelId`、`models.list`、`models.listSource`（及可能存在的 `caCertPath`）；断开时逐项恢复，若 `models` 变为空对象则清理之，避免残留空块。
   - **归属与令牌**：`token_match: TokenMatch::Exact`，令牌 `jolu-antigravity-desktop.<实例>`，配合 `ua: &["antigravity/hub"]` 实现网关精准归因。

2. **网关专属模型清单端点：`GET /v1/models?format=antigravity`**
   - 位置：升级 `backend/src/gateway/server.rs` 的 `models()` 处理器，接收 `Query<ModelsQuery>`（识别 `format=antigravity`），并在独立辅助模块中组装目录。
   - 返回格式：
     ```json
     {
       "list": [
         {
           "modelId": "<id> 或 <id>:<level>",
           "displayName": "<显示名> 或 <显示名> (Low|Medium|High|XHigh|Max)",
           "maxTokens": 200000,
           "maxOutputTokens": 16384,
           "supportsImages": true,
           "supportsThinking": true
         }
       ]
     }
     ```
   - **元数据补齐与硬约束**：
     - 从 `models_dev` 缓存读取各模型上下文窗口、输出上限、图像与思考能力；
     - 未查到时补安全默认值（如 `maxTokens = 128000, maxOutputTokens = 16384`），始终保证 `maxTokens >= maxOutputTokens * 2`；
     - 严禁输出 `supportedMimeTypes`；
     - 按 §2.4 规则处理 `antigravity` 订阅源防回环。
   - **32 条目裁剪算法**（参照 magpie `antigravityFit`）：
     - 优先保障当前 `models.defaultModelId` 对应的基础模型及其全部可用思考档位（≥2 档才展开，命名为 `<主干> (Low|Medium|High|XHigh|Max)`，ID 为 `<id>:<level>`）；
     - 其余模型按目录顺序先各占 1 槽位，有余量再依次展开多档思考强度；严格控制 `len(list) <= 32`。

3. **思考强度参数转换（复用现有能力）**
   - Antigravity 桌面端选中 `<id>:<level>` 后，在 `POST /v1/chat/completions` 的 `model` 字段发送该 ID。
   - 直接复用 `backend/src/gateway/model_name.rs` 现有的 `strip_markers_and_effort` + `apply_inline_effort`（自动剥离 `:<level>` 并将 `reasoning_effort` 注入请求体）。
   - **需专项核对一处**：在 Chat → Gemini 上游转换（`gateway/adapter/gemini_chat.rs` / `gemini.rs`）路径中，确认发送 `thinkingConfig.thinkingLevel` 时同步移除可能冲突的 `thinkingBudget`（防止部分 Gemini 中转报 `only set one of thinking budget and thinking level`）。

### 3.3 模式 2：Direct / DirectBridge（直连单一供应商）

接入前置改造已建立的 `DirectFlavor` / `DirectBridge` 双轨架构：

1. **协议真值表（`agents/wiring/direct_bridge.rs` & `gateway/direct_bridge/mod.rs`）**
   - `DirectFlavor::AntigravityDesktop`
   - `native_protocols(DirectFlavor::AntigravityDesktop)` = **`&["openai", "gemini"]`**
   - `caller_protocol(DirectFlavor::AntigravityDesktop)` = **`"openai"`**（`gateway/direct_bridge/mod.rs::caller_protocol_for_agent` 增加 `"antigravity-desktop" => Some(CallerProtocol::Chat)`）
   - 订阅约束：沿用 `EXCLUDED_PLATFORMS`（含 `"antigravity"`、`"croli"` 等 6 家客户端专属订阅永不进入直连候选）；`DirectSpec.supports_auth = false`（一期直连仅支持 API Key 连接）。

2. **Native Direct（上游支持 OpenAI 或 Gemini 协议，完全不经 Jolu 网关）**
   - **当命中 `openai` 协议**：
     - `gateway.url`：剥离末尾 `/v1`（若为空且为官方 OpenAI 平台取 `https://api.openai.com`）；
     - `gateway.apiKey`：上游 API Key（仅落盘用户目标配置文件，绝不写入 `agent_wiring` 表或 `applied_json`，仅存指纹 `token_fingerprint`）；
     - `gateway.wireProtocol`: `"openai"`；
     - `models.defaultModelId`：所选主模型 ID；
     - `models.list`：内联写入该连接的模型清单（经 `build_direct_models` 组装，最多 32 条，补齐 `displayName`、`maxTokens`、`maxOutputTokens`、`supportsThinking`，强制校验 `maxTokens >= maxOutputTokens * 2`，删除 `models.listSource`，禁写 `supportedMimeTypes`）。
   - **当命中 `gemini` 协议**：
     - `gateway.url`：剥离末尾 `/v1beta`（为空且为官方 Gemini 平台取 `https://generativelanguage.googleapis.com`）；
     - `gateway.apiKey`：上游 API Key；
     - `gateway.wireProtocol`: `"genai"`；
     - `gateway.customHeaders`: `{ "x-goog-api-key": "<upstream-api-key>" }`；
     - `models.defaultModelId`：所选主模型 ID；若连接配置了明确模型清单则写入 `models.list`（同样校验 `maxTokens >= maxOutputTokens * 2`，删 `models.listSource`），未填模型列表时可省略 `models.list` 由桌面端向 `/v1beta/models` 发现。

3. **DirectBridge（上游为 Anthropic / OpenAI Responses 等非原生协议，经 Jolu 单连接桥接）**
   - 在 `gateway/direct_bridge/mod.rs` 为 `/direct/{agent}/v1/models` 补充 `?format=antigravity` 支持（仅输出当前绑定单一连接的模型清单，同样遵守 32 条目与 `maxTokens >= maxOutputTokens * 2` 规则）。
   - 写入 `config.json`：
     - `gateway.url`: `http://127.0.0.1:<port>/direct/antigravity-desktop`（不带 `/v1`）
     - `gateway.apiKey`: DirectBridge 专用会话令牌
     - `gateway.wireProtocol`: `"openai"`
     - `models.listSource`: `http://127.0.0.1:<port>/direct/antigravity-desktop/v1/models?format=antigravity`
     - `models.defaultModelId`: 所选主模型 ID（清理 `models.list`）。
   - 优势：即使模型路由（Relay）关闭，只要 Bridge-Only 路由器启动即可独立工作，且复用隐私脱敏、用量记账、思考强度内联转换，严格隔离 Relay 熔断。

4. **直连与路由互切及断开还原**
   - 与现有 `agents/wiring/direct.rs` 保持同一状态机：
     - `Relay ↔ Direct / DirectBridge` 互切时保留**最初接线前的原始快照**，不丢失用户原本配置；
     - 任一模式下断开，均原子还原原始快照并恢复原 Google 登录态；
     - 供应商页修改了直连连接的 Key / Base URL 时，触发既有的 `credential_outdated` 漂移检测与一键同步。

### 3.4 前端与交互要点

- 复用前置改造后的 `AgentList.tsx` / `AgentDetail.tsx` / `agentPage.ts`（同时展示「模型路由」与「直连供应商」切换，遵守 `jolu-new.pen` 规范与前端四条门禁 + 中英文 i18n 门禁）。
- 在详情页与接入后提示条清晰展示：
  1. 需**重启 Antigravity 桌面端**生效（接入、换直连源、断开均需重启）；
  2. 接入期间桌面端免 Google 登录，Google 账号实验功能（`/boost`、`/teamwork`、`/plugin` 等）与自带额度模型暂停；断开并重启后**自动恢复原 Google 登录态，无需重新登录**；
  3. 同步告知同机 `agy` CLI 也会读取同一份 `config.json`；若检测到 `admin_settings.json` / `AGY_LLM_GATEWAY_URL` 覆盖或模型池启用的 `antigravity` 订阅源冲突，直接展示诊断告警。

---

## 4. 功能 B（独立排期）：Antigravity 官方多账号切号

> 与功能 A 完全解耦，用于用户在**官方直连模式**下快速轮换多个 Google 账号额度，无需每次退出重登。

### 4.1 底层原理

- Antigravity 桌面端与 `agy` CLI 共享系统凭据库（Windows 凭据管理器 `CRED_TYPE_GENERIC` / macOS Keychain / Linux Secret Service）中的**同一份** Google 登录 JSON（含 `token` / `refresh_token` / `id_token` / 邮箱等）。
- Jolu 本地将每个账号的原始凭据 JSON 加密保存（复用 Jolu 既有 DPAPI / `auth/local_key.rs` + `infra/keychain.rs`，绝不进云同步）。
- 切号流程：
  1. 检测活跃保护（会话 `-wal` 活跃窗 + 优雅停掉 `gateway/adapter/antigravity.rs` 的 `BRIDGE` 与空闲 `agy acp` 进程）；
  2. 读取当前系统凭据并回存更新到对应账号副本（未收录则先写入 stash 防止误丢）；
  3. 将目标账号凭据写回系统凭据库并回读校验，失败自动回滚；
  4. 刷新 `auth/local_active.rs` 缓存，提示（或引导）重启桌面端。

### 4.2 安全与合规红线

1. **不伪造客户端 OAuth**：收录新账号委托本机官方 `agy` / `agy acp --login` 或显式收录当前已登录系统凭据，Jolu 不硬编码 Google OAuth client secret、不冒充官方客户端直接调 Google 刷新接口。
2. **只删副本不动登录**：在 Jolu 中删除已收录账号时仅删本地副本，绝不清空系统凭据库。
3. **与功能 A 互不冲突**：若当前处于功能 A（Relay 或 Direct 网关模式），切号仅更新系统凭据库并提示断开网关切回官方直连后生效。

---

## 5. 登录态与边界总览

| 问题 | 结论 |
|---|---|
| 开启网关（Relay 或 Direct）后是否还需要 Google 登录？ | **不需要**。`gateway.enabled: true` 生效后桌面端走 `auth_method=gateway`，直接跳过登录。 |
| 断开恢复后是否要重新登录 Google？ | **正常不需要**。接入和断开只改 `config.json`，不碰系统凭据管理器里的 `refresh_token`；断开并重启桌面端后自动续期恢复原登录态（仅当用户主动撤销授权或长期失效时才需重登）。 |
| 能否同时用第三方网关 + `/boost` 等官方实验命令？ | **不能**。Google 官方规定 Enterprise Gateway 与 Google 登录严格互斥，开网关期间实验命令与官方内置模型暂停，断开重启后恢复。 |
| 为什么配置了网关还弹窗要登录？ | 排查四点：① 2.30+ 未写 `~/.gemini/config/config.json`；② WSL 下给了非 `127.0.0.1` 的明文 `http://`；③ 写了 `supportedMimeTypes` 导致配置失效；④ `admin_settings.json` 或 `AGY_LLM_GATEWAY_*` 环境变量覆盖。 |

---

## 6. 功能 A 实施拆解与验收清单

### 6.1 模块落点与拆分

1. **后端 · 桌面端探测与接线核心**：
   - `backend/src/agents/desktop.rs` / `discovery.rs`：新增 Antigravity 桌面端探测与版本识别。
   - `backend/src/agents/wiring/antigravity_desktop.rs`：Relay 接线 / 还原、双路径（`config.json` + 旧版 `settings.json`）处理、`admin_settings.json` 与环境变量冲突检查、`gateway.url` 去尾 `/v1` / `/v1beta` 规范化、内联 `models.list` 生成与 `maxTokens >= maxOutputTokens * 2` 校验。
   - `backend/src/agents/wiring/specs.rs`：注册 `antigravity-desktop` 的 `AgentSpec` 与 `DirectSpec`。
2. **后端 · Direct / DirectBridge 集成**：
   - `backend/src/agents/wiring/direct_bridge.rs`、`direct_extra.rs`、`direct.rs`：接入 `DirectFlavor::AntigravityDesktop`（`native_protocols = ["openai", "gemini"]`，`caller_protocol = "openai"`）的写盘计划、状态核对、漂移检测与断开还原。
   - `backend/src/gateway/direct_bridge/mod.rs`：映射 `"antigravity-desktop" => CallerProtocol::Chat`，并支持 `/direct/antigravity-desktop/v1/models?format=antigravity`。
   - `backend/src/auth/local_active.rs`：识别 `config.json` 的网关接线与直连状态。
3. **后端 · 网关动态目录与回环防护**：
   - `backend/src/gateway/server.rs`（及辅助模块）：`GET /v1/models?format=antigravity`（元数据补齐、32 条目裁剪、思考强度分组、排除回环）。
   - `backend/src/gateway/adapter/antigravity.rs`：确认/补齐 `agy acp --sandbox` 隔离或防回环保护。
   - `backend/src/gateway/adapter/gemini_chat.rs` / `gemini.rs`：核对发送 `thinkingLevel` 时移除冲突 `thinkingBudget`。
4. **前端 · Agent 页集成与双语提示**：
   - `frontend/src/lib/agentPage.ts`、`frontend/src/components/agents/`、`frontend/src/i18n/locales/en/agents.ts`：注册 `antigravity-desktop` 展示名称、平台映射、Relay / Direct 提示文案与重启 / 冲突提示。

### 6.2 验收标准

- **单元测试**：
  - `config.json` 读写与快照还原（严格保留 `plugins`/`sidecars`/`userSettings`，断开清干净空 `models` 对象）；
  - `admin_settings.json` 与 `AGY_LLM_GATEWAY_URL` 覆盖告警；
  - `GET /v1/models?format=antigravity` 与 `/direct/antigravity-desktop/v1/models?format=antigravity`：32 条目裁剪、默认模型优先展开、`maxTokens >= maxOutputTokens * 2`、不含 `supportedMimeTypes`；
  - Native Direct（OpenAI 去尾 `/v1` + 内联 `models.list`；Gemini 去尾 `/v1beta` + `x-goog-api-key`）与 DirectBridge（Anthropic/Responses 跨协议桥接）的写入、漂移检测与还原；
  - `Relay ↔ Direct ↔ Unwired` 往返快照不丢失；
  - `<id>:<level>` effort 转发（含 Gemini 去掉冲突 `thinkingBudget`）与 `antigravity` 订阅源防回环。
- **沙箱 / 真机验收**：
  - 备份本机 `~/.gemini/config/config.json` → ① 测试 Relay 接入并重启桌面端：验证免 Google 登录、拉取 Jolu 模型列表、带思考强度子菜单完成真实对话（含工具调用）并准确入账；② 测试 Native Direct（OpenAI & Gemini）和 DirectBridge（Anthropic）直连并验证对话可用；③ 一键断开并重启桌面端：确认 `config.json` 逐项还原且原 Google 登录自动恢复、无需重新登录。
- **质量门禁**：
  - `cargo test --manifest-path backend\Cargo.toml --lib`
  - `node scripts/dev/check-backend-architecture.mjs`
  - `node scripts/dev/check-frontend-architecture.mjs`
  - `node scripts/dev/check-i18n.mjs`
  - `pnpm --dir frontend typecheck`
