# Antigravity 桌面端接入与官方多账号切号方案（保留稿）

- **日期**：2026-12-13
- **状态**：方案保留（等待前置改造完成后再实施；不提前改动业务代码）
- **决策**：以下两项功能**相互独立**、边界清晰，可按需先后独立落地：
  - **功能 A**：Antigravity 桌面端接入 Jolu 模型路由（第三方供应商模型，免 Google 登录，一键断开恢复）
  - **功能 B**：Antigravity 官方多账号切号（基于系统凭据库在多个 Google 账号间切换，保留官方直连与实验功能）

---

## 1. 背景与 Jolu 现状

- **现有实现**：Jolu 已在 `backend/src/gateway/wiring/antigravity.rs` 和 `specs.rs`（`id: "antigravity"`）实现 **Antigravity CLI（`agy`）** 的专用接线，方式是修改 `~/.gemini/antigravity-cli/settings.json` 并生成 `jolu-agy.cmd` 注入 `GOOGLE_GEMINI_BASE_URL` / `GEMINI_API_KEY`。
- **缺口**：Antigravity 桌面客户端（2.15+ / 2.30+）尚未接入 Jolu 模型路由，目前仅做只读用量采集与会话读取。
- **本机核实**：Windows 本机存在 `%USERPROFILE%\.gemini\config\config.json`（含 `plugins`、`sidecars` 等配置）以及桌面端进程 `%LOCALAPPDATA%\Programs\antigravity\Antigravity.exe`。

---

## 2. 社区参考调研（magpie 与 CC Switch）

基于 2026-12-13 对 `yetone/magpie`（`internal/agent/antigravity.go`、`internal/gateway/antigravity_models.go`、`internal/provider/agy_switch.go`、`agy_acp.go`、`agy_keyring_windows.go`）与 `farion1231/cc-switch`（`docs/agy-integration-zh.md`、`docs/agy-route-stack-design-zh.md`、`src-tauri/src/services/agy_account/`）源码与实测文档的调研，核心机制如下：

### 2.1 官方接入机制：Enterprise Gateway

Antigravity 桌面端（2.15 起）支持 Google 官方 **Enterprise Gateway** 配置。配置文件路径按版本区分：
- **2.30 及以上**：`~/.gemini/config/config.json`（Windows 为 `%USERPROFILE%\.gemini\config\config.json`）
- **2.29 及以前**：`~/.antigravity/settings.json`

配置结构：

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

### 2.2 magpie 与 CCS 路线对比

| 维度 | magpie | CC Switch（CCS） | Jolu 推荐取舍 |
|---|---|---|---|
| **网关协议** | 固定 `wireProtocol: "openai"`，由全协议转换网关承接全部上游 | 支持 `genai` / `openai` 二选一，不做跨协议转换，聚合限同协议 | **采纳 magpie 路线**：Jolu 已有全协议网关，固定 `openai` 即可让所有供应商模型接入桌面端 |
| **模型目录** | 写 `models.listSource` 指向 `/v1/models?format=antigravity`，动态下发元数据 | `genai` 由代理回答 `/v1beta/models`；`openai` 把 `models.list` 写死在 `config.json` | **采纳 `models.listSource` 动态目录**，并保留 `models.list` 清理/备份逻辑 |
| **思考强度** | 将多档位模型按 `<主干> (<Low/Medium/High/XHigh/Max>)` 命名并附 `<id>:<level>`，触发桌面端「Thinking effort」子菜单 | 代理层发布 `@effort-<档位>` 变体并按 `<主干> (<档位>)` 命名，转发时剥离标记并改写强度 | **采纳桌面端命名分组规则**，复用 Jolu 现有的 effort 解析能力 |
| **登录互斥处理** | 提示互斥；若要同时保留官方模型，额外通过本地 `agy-tui`/`agy-cli` 插件桥接回网关 | 严格遵守协议红线，官方订阅不进网关；用「官方卡/第三方卡」切换并支持官方多账号切号 | **功能 A 与功能 B 独立解耦**：不强行把官方订阅塞进网关，按需切换 |

### 2.3 已实测的桌面端关键踩坑清单

1. **版本路径差异**：2.30+ 只读 `~/.gemini/config/config.json`，2.29- 只读 `~/.antigravity/settings.json`；写错文件会直接被忽略并弹窗要求 Google 登录。接线时建议兼容同步写入（或至少以 `config.json` 为主、兼容旧版路径）。
2. **仅启动时读取**：桌面端只在启动时读取一次 `config.json` 和模型清单；接入、断开、增删模型后均需**重启桌面端**生效。
3. **32 条目硬上限**：桌面端 language server 最多接受 **32** 个网关模型条目，超出会被跳过（`exceeded the maximum placeholder limit (32)`）。展开多档思考强度时必须裁剪，优先保障当前默认模型及其全部档位。
4. **OpenAI 发现缺失元数据**：桌面端读标准 `/v1/models` 只看 ID，未知模型家族默认给 200K 上下文；且 CCS 实测非 `gemini` / `gpt` / `claude` 子串命名的模型如果不提供 `maxTokens` 会直接报 `maxMessageTokens must be positive`。通过 `models.listSource` 下发完整 `maxTokens` / `maxOutputTokens` / `displayName` / `supportsThinking` 可根治；并需保证 `maxTokens >= maxOutputTokens * 2`。
5. **禁止字段**：模型条目中不得写入 `supportedMimeTypes`，否则整份网关配置会失效并报 `authentication required`。
6. **高优先级覆盖**：系统级 `admin_settings.json`（Windows：`%ProgramData%\Antigravity\admin_settings.json`；macOS：`/Library/Application Support/Antigravity/admin_settings.json`；Linux：`/etc/antigravity/admin_settings.json`）及环境变量 `AGY_LLM_GATEWAY_*` 会逐字段压过 `config.json`，接线检查需给出明确诊断提示。
7. **WSL 模式限制**：桌面端连 WSL 时，其 language server 跑在发行版内，读发行版自己的 `~/.gemini/config/config.json`，且拒绝非 `127.0.0.1` 的明文 `http://`（报 `uses plain http to a non-loopback host` 并退回登录）。首期可先支持本机，WSL 纳入后续扩展或复用 Jolu 既有 WSL 接线机制。
8. **与 `agy` CLI 联动**：新版 `agy` CLI 也会读取 `~/.gemini/config/config.json` 的 `gateway` 字段；桌面端开启网关后，直接运行 `agy` 会一并走该网关，断开后一起恢复。

---

## 3. 功能 A（独立）：Antigravity 桌面端接入 Jolu 模型路由

### 3.1 目标与用户体验

- 在 Jolu 的 Agent / 模型路由中新增独立的 **Antigravity 桌面端** 项（建议 ID：`antigravity-desktop` 或按前置改造后的 Agent 命名规范统一确定，与现有 CLI 项 `antigravity` 区分）。
- 用户选择一个 Jolu 模型或路由分组开启接入 → 重启 Antigravity 桌面端 → 免 Google 登录，直接使用 Jolu 全部供应商模型，并正常记录用量与思考强度。
- 一键断开并重启桌面端 → 还原原始配置，无缝回到原有的 Google 登录状态。

### 3.2 后端设计要点

1. **接线模块（`backend/src/gateway/wiring/antigravity_desktop.rs`）**
   - **目标文件**：主写 `~/.gemini/config/config.json`；若旧版 `~/.antigravity/settings.json` 存在或桌面端低于 2.30 时同步处理。
   - **安装检测**：检测桌面端可执行程序（如 Windows `%LOCALAPPDATA%\Programs\antigravity\Antigravity.exe`、macOS `/Applications/Antigravity.app`）或特征数据文件 `~/.gemini/antigravity/agyhub_summaries_proto.pb` / `~/.gemini/config/config.json`。
   - **写入内容**：
     - `gateway`: `{ "enabled": true, "url": "<jolu-gateway-base>", "apiKey": "<jolu-agent-token>", "wireProtocol": "openai" }`
     - `models.listSource`: `<jolu-gateway-base>/v1/models?format=antigravity`
     - `models.defaultModelId`: 当前选中的模型 ID（含对应默认思考档位后缀）
     - 删除 `models.list`（避免覆盖或截断 `listSource` 的元数据）
     - **绝不触碰** `plugins`、`sidecars`、`userSettings` 等其他顶层键。
   - **快照与还原**：首次接入时快照原有顶层 `gateway`、`models.defaultModelId`、`models.list`、`models.listSource` 的存在性与原始 JSON；断开时逐项恢复，若 `models` 变空对象则顺手清理。
   - **冲突检查**：检测系统 `admin_settings.json` 中的 `gateway.url` 或环境变量 `AGY_LLM_GATEWAY_URL`，存在覆盖风险时在状态栏/提示中明确告警。
   - **归属与 UA**：`User-Agent` 形如 `antigravity/hub/<version>`，同时通过专用 `apiKey`（`jolu-antigravity-desktop.<实例>`）在网关精确归因到桌面端。

2. **网关专属模型清单端点：`GET /v1/models?format=antigravity`**
   - 鉴权方式：沿用网关 Bearer Token（`Authorization: Bearer <apiKey>`）。
   - 返回结构：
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
   - **32 条目裁剪算法**（参照 magpie `antigravityFit`）：
     - 保证当前 `defaultModelId` 对应的基础模型及其全部可用思考档位优先进入列表；
     - 其余模型按目录顺序先占 1 槽位，剩余槽位再为支持 ≥2 档思考强度的模型展开多档位；
     - 严格满足 `len(list) <= 32`，且单条满足 `maxTokens >= maxOutputTokens * 2`（若未知上下文，给安全兜底值而非省略导致非三大家族模型报 `maxMessageTokens must be positive`），不输出 `supportedMimeTypes`。

3. **思考强度参数转换**
   - 桌面端选中 `<id>:<level>` 后，在 `/v1/chat/completions` 请求体 `model` 字段发送该 ID。
   - 网关入口剥离 `:<level>` 还原上游模型 ID，并将 `<level>`（`low` / `medium` / `high` / `xhigh` / `max`）注入 Jolu 现有的 effort 透传与记录链路（`member_effort` / `reasoning_effort` / `thinkingLevel`，上游为 Gemini 时注意移除冲突的 `thinkingBudget`）。

### 3.3 前端与交互要点

- 在 Agent 列表中展示 **Antigravity 桌面端**，沿用现有接线卡片与详情结构（严格遵守 `jolu-new.pen` 规范与前端四条架构门禁）。
- 接入/切换模型后显示清晰提示（中英文 i18n 齐全）：
  1. 需重启 Antigravity 桌面端生效；
  2. 接入期间桌面端免 Google 登录，Google 账号实验功能与自带额度模型暂停，断开并重启后自动恢复原登录态；
  3. 同步告知同机 `agy` CLI 也会读取同一份 `config.json`。

---

## 4. 功能 B（独立）：Antigravity 官方多账号切号

> 与功能 A 完全解耦，用于用户在**官方直连模式**下快速轮换多个 Google 账号额度，无需每次退出重登。

### 4.1 底层原理

- Antigravity 桌面端与 `agy` CLI 共享系统凭据库（Windows 凭据管理器 `CRED_TYPE_GENERIC` / macOS Keychain / Linux Secret Service）中的**同一份** Google 登录 JSON（含 `token` / `refresh_token` / `id_token` / 邮箱等）。
- Jolu 本地将每个账号的原始凭据 JSON 加密保存（复用 Jolu 既有 DPAPI / `auth/local_key.rs` + `infra/keychain.rs` 能力，不走云同步）。
- 切号流程：读取当前系统凭据 → 回存更新到当前账号副本（若未收录则先暂存 stash 防止误丢）→ 将目标账号凭据写回系统凭据库并回读校验 → 提示（或引导）重启桌面端。

### 4.2 安全与合规红线（参考 CCS 与 magpie）

1. **不伪造客户端 OAuth**：收录新账号委托本机官方 `agy` / `agy acp --login` 或读取用户已登录的当前系统凭据，Jolu 不硬编码 Google OAuth client secret、不冒充官方客户端直接调 Google 刷新接口（或只在明确策略下由 `agy` 自行用 `refresh_token` 续期）。
2. **切号前活跃保护**：检测 `~/.gemini/antigravity` / `~/.gemini/antigravity-cli` 最近是否有正在写入的会话（如 `-wal` 活跃窗口内），避免对话中途换号导致状态错乱；若检测到空闲的 `agy acp` 进程，需先安全结束或提示用户关闭，防止旧进程把过期 token 回写覆盖。
3. **只删副本不动登录**：在 Jolu 中删除已收录账号时，仅删 Jolu 本地副本，不主动清空用户系统凭据库。
4. **与功能 A 互不冲突**：若当前处于功能 A（网关模式），切号仅更新系统凭据库或提示先切回官方直连后再生效；切回官方直连时直接启用选中的官方账号。

---

## 5. 登录态与边界总览

| 问题 | 结论 |
|---|---|
| 开启网关后是否还需要 Google 登录？ | **不需要**。`gateway.enabled: true` 生效后桌面端走 `auth_method=gateway`，直接跳过登录。 |
| 断开恢复后是否要重新登录 Google？ | **正常不需要**。接入和断开只改 `config.json`，不碰系统凭据管理器里的 `refresh_token`；断开并重启桌面端后自动续期恢复原登录态（仅当用户主动撤销授权或长期失效时才需重登）。 |
| 能否同时用第三方网关 + `/boost` 等官方实验命令？ | **不能**。Google 官方规定 Enterprise Gateway 与 Google 登录严格互斥，开网关期间实验命令与官方内置模型暂停，断开重启后恢复。 |
| 为什么配置了网关还弹窗要登录？ | 排查四点：① 2.30+ 未写 `~/.gemini/config/config.json`；② WSL 下给了非 `127.0.0.1` 的明文 `http://`；③ 写了 `supportedMimeTypes` 导致配置失效；④ `admin_settings.json` 或 `AGY_LLM_GATEWAY_*` 环境变量覆盖。 |

---

## 6. 后续落地与验收清单（前置改造完成后执行）

1. **前置对齐**：按前置改造后的 Agent 注册表 / 接线抽象 / 路由接口重新核对模块落点与命名（尤其是 `antigravity` CLI 与 `antigravity-desktop` 的分工及对 `config.json` 的互斥协调）。
2. **功能 A 实施与验证**：
   - 单元测试：配置读写与快照还原（保留 `plugins`/`sidecars`）、`admin_settings.json` / 环境变量告警、`GET /v1/models?format=antigravity` 的 32 条目裁剪与 `maxTokens >= maxOutputTokens * 2` 校验、`<id>:<level>` effort 拆解转发。
   - 沙箱 / 真机验收：备份本机 `~/.gemini/config/config.json` → 接入并重启 Antigravity 桌面端 → 验证免登录拉取 Jolu 模型列表、带思考强度子菜单完成真实对话（含工具调用）并准确入账 → 一键断开并重启桌面端 → 确认 `config.json` 逐项还原且原 Google 登录自动恢复、无需重新登录。
   - 门禁检查：`cargo test`、`node scripts/dev/check-backend-architecture.mjs`、`node scripts/dev/check-frontend-architecture.mjs`、`node scripts/dev/check-i18n.mjs`、`pnpm --dir frontend typecheck`。
3. **功能 B 实施与验证（按需排期）**：
   - 单元测试：系统凭据读写封装、未收录凭据 stash 保护、活跃会话拦截、回读校验与失败回滚。
   - 真机验收：多账号收录、切号后重启桌面端验证账号切换生效、删除副本不影响当前登录态。
