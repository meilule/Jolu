# Jolu Agent 双向能力总线（Control Plane）架构草案（v0.2 · 第一性原理收敛版）

日期：2026-12-06（2026-12-08 经第一性原理重审修订为 RFC v0.2）
状态：**草案（RFC v0.2，不含代码实现；前置真机验证债清偿前不启动功能编码）**
关联文档：
- [产品定位与功能边界](2026-11-23-jolu-product-positioning.md)
- [通用 MCP 配置管理：现状复核、设计与汇聚评估](2026-11-24-mcp-config-management.md)
- [Agent 工具调用矩阵与工具链边界](2026-11-24-tool-call-matrix.md)
- [灵动岛渲染与交互技术方案](2026-11-24-island-rendering-tech.md)
- [未验证集成清单](../todo/2026-10-22-unverified-integrations.md)
- 设计稿参考：`docs/ui/jolu-new.pen`（`I-10` / `I-12` / `I-13` / `I-17`）

> **v0.1 → v0.2 核心修订摘要**
>
> v0.1 试图一次性建设「18+ MCP 工具 + 跨 Agent 任务编排 + 持凭证主进程内嵌脚本微插件运行时（`I-13`）+ 灵动岛 L3 审批闭环」。经第一性原理与源码地基重审，v0.2 砍掉并反转约 60%～70% 的重设计，收敛为：**「先还真机验证债 → 收口独立本地受权控制面与既有风控 → 仅暴露 4 个高杠杆原语（含零脚本 Push 状态槽）」**。

---

## §0. 第一性原理与系统定位边界

### 0.1 本机多 AI 环境的 4 条不可约简现实

剥离抽象概念，回到单台开发者桌面电脑上的物理与信息论现实：

1. **账号与额度中心化不可避免，但路由决策必须是确定性的**：只有 Jolu 掌握全局账号池、订阅余量与分组策略，因此统一选路有独占价值；但选路是毫秒级确定性计算，**让慢、贵、随机的 LLM 先查额度再推理改路由（`route_hint`）是控制面反模式**。
2. **本机同 OS 用户进程之间不存在强制安全沙箱**：Claude Code、Codex、OpenCode、Gemini CLI 与 Jolu 以完全相同的用户权限运行，各自拥有完整终端与文件系统读写权限。依赖 LLM 自愿调用 MCP 审批工具，或在无鉴权回环端口前加标记字段，不能构成真实安全边界。
3. **LLM 输出 Token 有成本与长度墙，MCP 客户端有严格超时墙**：要求主 Agent 把 200KB 日志作为 MCP 工具 JSON 入参吐出，等价于让主模型耗费约 5 万 output tokens 原样复述文本；而无 SSE 保活的阻塞式长请求会在真实 MCP 客户端 30–60 秒超时墙前断连。
4. **人类注意力是最稀缺资源，灵动岛物理形态只适合周边态势感知**：40px 高、依赖鼠标穿透切换的悬浮胶囊，适合做轻量进度展示、异常提示与快速回跳终端，不适合承载需要阅读 diff 或代码细节的高危审批。

### 0.2 「基础设施层」与「桌面伴侣层」的执行边界

Jolu 当前代码体量已达相当规模（网关、多平台配额、用量对账、会话解析、Automation、Skills、MCP Hub、桌面灵动岛共存于一体）。从安全与稳定性第一性原理出发，必须划清一条刚性边界：

- **持凭证主进程最小攻击面原则**：Jolu 桌面主进程持有用户全部解密 API Key 与 OAuth Refresh Token，只应承载高可靠基础设施（模型路由、账本、配置分发、只读感知）与纯数据展示，**绝不内嵌通用第三方或 AI 生成脚本执行器（如 `probe.ps1/py/mjs` 调度运行时）**。
- **桌面伴侣扩展外置原则**：若后续因社区传播或桌面互动需求需要复杂微件市场 / 桌面伴侣生态，应拆分为**不持有任何凭证权限的独立轻量伴侣进程**，通过本机受权只读/状态 API 消费 Jolu 事件，而非污染网关与凭证主进程。

### 0.3 修订后的 4 条工程红线

1. **单一受权本地控制口**：逐步淘汰多套临时文件/轮询旁路，收敛为带本机令牌（或 `gateway_client_keys`）的本地受权控制入口，且与 `Mode::Relay` 启停解耦。
2. **确定性路由与会话亲和优先**：选路与限流回退留在网关路由组策略内确定性完成，严禁 Agent 在会话中途改写全局接线或击穿 Prompt Cache。
3. **凭证只进不出与按次强制脱敏**：任何工具返回值与审计日志绝不暴露明文 Key；外部咨询场景必须支持不依赖全局开关的按次强制脱敏与还原。
4. **默认保守与零静默改写**：未经用户显式确认不改写外部 Agent 配置或全局 Profile；数据返回严格区分「可读 / 不支持正文 / 未知 / 失败」。

---

## §1. 现有代码地基与结构债实核

### 1.1 可直接复用的扎实底座

代码复核显示，Jolu 的核心底层工程质量高于表面印象，具备低成本收敛控制面的条件：

| 已有资产 | 代码位置 | 已有能力与工程事实 | v0.2 中的复用决策 |
|---|---|---|---|
| 零锁网关热路径与低 Tauri 耦合 | `backend/src/gateway/runtime_state.rs`、`backend/src/app/background.rs`、`backend/src/proxy/host.rs` | 已落地 `RwLock<Arc<GatewaySnapshot>>` 与独立只读连接池 `DbRead`；全量扫描 `gateway/` + `proxy/` 仅 4 个文件引用 `tauri::AppHandle`，`ProxyDeps` 本身**零 `AppHandle` 字段** | 无需推翻现有架构，可以极低改造成本将本地控制面抽成独立于代理模式启停的能力入口 |
| 完备的客户端密钥与预算引擎 | `backend/src/gateway/access.rs`、`backend/src/gateway/budget.rs`、`backend/src/gateway/wire/mod.rs` | `gateway_client_keys` 表与预扣/回冲引擎已完整实现日/周/月 Token 与费用上限、并发槽、模型白名单、账号白名单、有效期与只读限制；`wire::handle` 已接收 `client_key: Option<String>` | **彻底废弃另写 Sub-Budget 的设想**，内部咨询与外部受限接入直接复用 `gateway_client_keys` |
| MCP Hub 与 8 家 Agent 配置管理 | `backend/src/gateway/mcp_hub.rs`、`backend/src/library/mcp/`、`frontend/src/components/mcp/McpToolsView.tsx` | 已实现 Streamable HTTP Hub 入口、`user_modified` 内容归属保护、写前备份、统一并发锁，以及前端管理面板 | 作为外部 Agent 获取受控内置能力的主入口（需补鉴权、模式解耦与 SSE 保活） |
| 原生会话分叉执行器 | `backend/src/handoff/executor.rs` | `fork_args` 实现了 Claude Code `--resume --fork-session --no-session-persistence` 与 Codex `exec fork` 只读无工具分叉，可零重传复用原生会话与缓存 | 保留该原生路径服务订阅与缓存复用用户，同时补充 `wire::handle` 可选后端给 API 池用户 |
| 胶囊灵动岛与按需圆球生命周期 | `frontend/src/components/island/`（`IslandContour.tsx`、`Bot.tsx`、`CapsuleIsland.tsx`）、`backend/src/app/island/clones.rs`、`backend/src/app/island/bot_orb.rs` | 固定透明舞台与轮廓穿透、多岛上限 `MAX_ISLANDS = 8`（含本体）、独立圆球懒创建与回巢 120s 自动销毁 | 复用现有 `IslandContour` + `Bot` 渲染极简 **Push 状态槽**，不新造 DSL 引擎 |

### 1.2 必须先直面修复的 6 项现实约束与结构债

| # | 现状问题 | 代码依据 | 对双向能力的直接影响 |
|---|---|---|---|
| 1 | **回环免鉴权与 `relaxed` 短路** | `backend/src/gateway/server.rs:82-89` 对回环 `/mcp/jolu/hub/*` 直接放行、`library/mcp/format.rs:124` 写空 `headers`；`proxy/host.rs:464` 在本机 Relay 设 `gateway_auth_relaxed = true`，`runtime_state.rs:136-138` 在 `relaxed` 下直接返回 `client_key: None` | 本机即便使用 `jolu-client-` 命名 Key，也会被短路丢弃，导致预算、并发槽与白名单在本机场景全部失效；任意本机进程也可冒充任意 Agent 访问 Hub |
| 2 | **4 套割裂的本机 IPC** | HTTP Gateway/MCP Hub、`cli-requests/` 原子文件队列（`ops/cli_requests.rs`）、CLI 直写 SQLite/`settings.json` + 2s 轮询（`app/background.rs:148-209`）、`agent-hooks/*.json`（`agents/hooks.rs`） | `quota_snapshot.rs`（明确不落盘）、在途预算与路由冷却留在桌面进程内存中，独立 `jolu` CLI 读不到实时状态；多套旁路极易绕过控制策略 |
| 3 | **`Mode::Observe` 冷启动死锁** | `proxy/host.rs:568-576` 仅在 `Mode::Relay` 挂载 gateway 路由；`library/mcp/types.rs:238` 默认 `mcp_hub_enabled = false` | 未切换代理中转、直接用官方订阅连接 Agent 的用户，整套 `/mcp/jolu/hub/*` 入口根本不存在 |
| 4 | **无 SSE 进度与保活机制** | `mcp_hub.rs:172-198` `GET` 返回 `405`，`POST` 硬编码普通 `application/json` 响应；且 `on_demand.rs:30-36` 对 `claude-code` / `codex` / `pi` / `antigravity` 故意跳过 `find_tools`/`call_tool`（由客户端原生懒搜索） | 长耗时咨询无法发心跳/进度帧，极易撞外部客户端 30–60s 超时墙；同时向主力 Agent 暴露 18+ 细碎工具仍会加重工具搜索噪声与误调用 |
| 5 | **脱敏逻辑与全局开关耦合** | `gateway/mask/mod.rs:49-50`、`mask/response.rs`、`wire/mod.rs` 读取全局 `static CONFIG` | 当用户全局关闭脱敏时，内部借脑调用无法做到单次强制脱敏与响应回填 |
| 6 | **核心链路真机验证赤字** | `docs/specs/2026-11-24-tool-call-matrix.md:4,310-316`、`docs/todo/2026-10-22-unverified-integrations.md` | 虽然 2026-11-24 已修复 `S1/S7` 与 `D1–D10` 主力转换问题，但**真实账号的模型工具调用 E2E 记录仍为 0 条**，且各 Agent 对带 `Authorization` 头的 Streamable HTTP Hub 尚未真机实测 |

---

## §2. 明确砍掉与反转的 v0.1 设计（为什么不做）

对照第一性原理，v0.2 正式裁剪或反转以下能力，避免持续堆叠高复杂低收益抽象：

| v0.1 设计项 | v0.2 判定 | 裁剪 / 反转依据 |
|---|---|---|
| **域 E：`I-13` 脚本探针微插件运行时**（`view.json` UI DSL + `probe.ps1/py/mjs` 调度器 + SHA-256 源码审计 + `.jolu-widget` 压缩包 + 4 个 `jolu_widget_*` 工具） | **彻底反转：砍掉 Pull 运行时，收敛为 Push 状态槽** | ① 持凭证主进程绝不执行第三方/AI 生成脚本；② 仓库已有 `js_hooks`、`agents/hooks`、`mcp`、`skills/automation` 4 套扩展体系，不需再造第 5 套；③ 改为**外部推送纯数据 JSON 到 `jolu_island_slot`**（同时统一 `I-10` 与 `I-17`），0 脚本执行、0 UI DSL，仍实现 100% 统一胶囊视觉 |
| **域 C：`jolu_delegate_agent` + 异步任务状态机 + `task_wait` 轮询** | **砍掉** | 主力 Agent 自身已具备原生 Subagent 与终端调用能力；经 MCP → 灵动岛审批 → 仅硬编码支持 Claude/Codex stdout 的 `automation::runner` → 30s 轮询多绕 5 层，脆且低效 |
| **域 B：`jolu_route_hint` 与 `jolu_profile_switch`** | **砍掉** | HTTP LLM 请求里根本没有 `project_key`；会话中途切源直接击穿 Prompt Cache（`wire/select.rs:264`）；选路属于确定性路由组策略，全局 Profile 切换属于人类操作边界 |
| **域 D：`jolu_island_ask_approval`（MCP 主动审批工具）** | **砍掉** | 依赖可能已被 Prompt Injection 的 LLM 主动调审批不是安全边界；40px 胶囊也不宜做高危决策台。未来若确需岛内授权，应走外部 Agent 原生权限钩子（如 `agents/hooks.rs` 中已接入事件的 Claude Code `PermissionRequest`）的受控桥接，而非造 MCP 工具 |
| **独立 `Agent Sub-Budget` 新模块** | **砍掉，复用现有轮子** | 修复 `relaxed` 模式对 `jolu-client-` 的短路后，直接复用 `gateway/access.rs` + `budget.rs` 的全部风控与配额表 |
| **既有 `cli-requests/` 文件队列与 2s 轮询** | **纳入淘汰重整** | 统一走带本地令牌的受权 HTTP 控制口，让 `jolu` CLI 退化为薄客户端 |
| **`jolu-new.pen` 非核心伴侣展板（`I-14`～`I-23` 等）** | **冻结扩张** | 在核心真机验证债清偿及 4 原语落地闭环前，不再向主工程合入游戏、声控、语音推理、桌宠养成等伴侣功能 |

---

## §3. 收敛后的目标架构（统一本地控制面 + 4 原语）

### 3.1 系统结构图

```mermaid
flowchart LR
  subgraph Agents["本机外部 Agent 与轻量外置脚本"]
    AG["Claude Code / Codex / OpenCode / Antigravity"]
    SH["jolu CLI / 外部 10 行采集脚本"]
  end

  subgraph Ingress["统一受权回环入口（独立于 Mode::Relay 监听）"]
    HUB["/mcp/jolu/hub/{target}（Streamable HTTP + SSE 保活）"]
    LOC["/__jolu/local/*（本机令牌鉴权 / 局域网与远程禁用）"]
  end

  subgraph Core["ControlPlane 薄控制层"]
    KEY["客户端 Key / 本机令牌校验 & gateway_client_keys 风控"]
    MASK["按次 MaskOverride 强制脱敏 + 防递归深度<=1"]
    AUDIT["轻量化调用审计（SQLite）"]
  end

  subgraph Primitives["四个高杠杆原语"]
    P1["jolu_pool_snapshot（L1 只读自省）"]
    P2["jolu_consult（L2 语义外脑 · 支持路径直读）"]
    P3["jolu_sessions_query（L1 跨工具只读记忆）"]
    P4["jolu_island_slot（L1 Push 状态槽）"]
  end

  subgraph Reuse["既有 Jolu 内核资产"]
    GW["quota_snapshot / catalog / wire::handle / access / budget"]
    SES["sessions / handoff（保留原生分叉执行器）"]
    ISL["IslandContour / Bot（最多 2 槽并发 + TTL + 让位告警）"]
  end

  AG -->|"Authorization: Bearer 令牌"| HUB
  SH -->|"Authorization: Bearer 令牌"| LOC
  HUB --> KEY
  LOC --> KEY
  KEY --> MASK --> AUDIT
  AUDIT --> P1 & P2 & P3 & P4
  P1 --> GW
  P2 --> GW
  P3 --> SES
  P4 --> ISL
```

### 3.2 3 项低成本高回报的底座收口规格

在开放 4 个原语之前，先完成 3 项最小代价的架构收口：

1. **本地控制面与 `Mode::Relay` 解耦**：
   - 无论代理处于 `Mode::Observe`、未开启 LLM 代理还是 `Mode::Relay`，只要桌面端运行就在 `127.0.0.1` 暴露受权本地控制端口（`/mcp/jolu/hub/*` 与 `/__jolu/local/*`）。
   - `remote_caller == true`（局域网共享来源）默认完全屏蔽 `/__jolu/local/*` 与内置 Jolu MCP 控制工具；严禁把浏览器可触发的 `jolu://` 深链做成免鉴权写入灵动岛状态槽的入口。
2. **统一本机令牌 + 修复 `relaxed` 命名 Key 短路**：
   - 安装/启动时在应用数据目录生成受 `0600` / DPAPI 保护的本机管理令牌供 `jolu` CLI 使用，使 `jolu` 退化为调 `/__jolu/local/*` 的薄客户端，逐步替代 `cli-requests/` 文件队列与 2s 轮询（同时 CLI 可直读内存态额度快照与在途预算）。
   - 修改 `backend/src/gateway/runtime_state.rs:136`：即使在 `relaxed` 本机中转模式下，只要调用方提供了 `jolu-client-` 命名 Key，依然严格校验其有效性、预算、并发槽与白名单（不带 Key 的常规本机直连保持现有零配置兼容）；同时在 `gateway_client_keys` 增加可选 `agent` 归属元数据，解决 `jolu-client-` 前缀丢失 Agent 归属的问题。
3. **按次强制脱敏 `MaskOverride` + `mcp_hub.rs` SSE 进度保活**：
   - 给 `gateway/mask/` 与 `wire::handle` 增加请求级可选覆盖参数（允许内部外脑调用在用户关闭全局脱敏时依然强制脱敏并还原响应）；
   - 给 `mcp_hub.rs` 的 `POST` 入口增加 `Accept: text/event-stream` 协商响应能力：当工具执行超过短阈值（如 5 秒）时，按 Streamable HTTP 规范输出心跳 / 阶段进度通知，完成后发送最终 JSON-RPC 结果帧，彻底规避客户端硬超时。

---

## §4. 四个核心原语规格（从 18+ 工具收敛到 4 个）

只保留**单靠外部 Agent 自己无法原生完成、强依赖 Jolu 独占全局视角**的 4 个能力；其中 `jolu_pool_snapshot` 与 `jolu_sessions_query` 严格服务用户发起的感知与回忆，不充当每轮请求的自动调度器。

| 原语名称 | 级别 | 核心定位 | 关键入参 | 返回要点 | CLI / HTTP 映射 |
|---|---|---|---|---|---|
| **`jolu_pool_snapshot`** | L1 只读 | 全局连接与子预算自省（按需调用，不用于每轮选路） | `platform?`、`include_groups?` | 各连接状态、最紧窗口余量与重置倒计时、`updated_ms` 新鲜度、`group/<slug>` 列表、当前 `jolu-client-` Key 剩余日/月额度（零明文密钥） | `jolu quota --snapshot --json` / `GET /__jolu/local/pool` |
| **`jolu_consult`** | **L2 受限** | **语义外脑咨询**：借调模型池内其他强推理/长上下文模型做评审或诊断 | `target`（`group/<slug>` 或模型 ID）、`question`、**`file_paths?`（限定工作区内相对路径）**、**`git_diff?`**、`max_tokens?` | 目标模型答复、实际路由到的来源标签（脱敏）、Token 与估算费用、内部调用 trace；**关闭工具循环，禁止二次递归** | `jolu ask <target> --file ...` / `POST /__jolu/local/consult` |
| **`jolu_sessions_query`** | L1 只读 | **跨工具会话记忆检索**（严格标明正文可读范围） | `query`、`platform?`、`project_path?`、`include_handoff?`、`limit?` | 匹配的会话标题、时间、项目路径、已有脱敏 `handoff` 摘要；**显式返回 `body_available: true \| false`** 与受控截断片段 | `jolu sessions query <q>` / `GET /__jolu/local/sessions` |
| **`jolu_island_slot`** | L1 Push | **桌面灵动岛推送状态槽**（统一收口 `I-10` / `I-13` / `I-17`） | `slot_id`、`label`、`value`、`badge?`、`icon?`、`tone`、`progress? (0..100)`、`ttl_sec`、`action_url?` | 当前槽位生效状态、过期时间或因高优告警被暂时折让的原因；带单来源频控、**最多 2 槽并发**、到期自动清理 | `jolu island push ...` / `POST /__jolu/local/island/slot/{id}` |

### 4.1 关键设计约束说明

- **为什么 `jolu_consult` 必须支持 `file_paths` 磁盘直读？**
  当用户要求 Claude 分析 200KB 日志或大文件时，由 Claude 传入 `{ target: "group/long-context", file_paths: ["logs/crash.log"], question: "定位根因" }`，Jolu 后端校验路径位于授权工作区内且未超体积上限（如总计 512 KiB）后，直接从磁盘读取、强制经过 `MaskOverride` 脱敏再送 `wire::handle(..., Some(agent_key))`——**既省去主模型 5 万 output tokens 复述开销，又保证隐私与预算可控**。
- **为什么 `jolu_sessions_query` 必须强制带 `body_available` 字段？**
  目前仅有 Claude Code、Codex、ZCode、Antigravity 支持只读解析正文，其余平台只有索引元数据；在返回体结构化字段上如实标出边界，符合 [产品定位与功能边界](2026-11-23-jolu-product-positioning.md#L45-L49) 的数据可信原则，防止上层 Agent 把「无正文」误判为「空会话」。
- **为什么用 `jolu_island_slot` 反过来彻底解决 `I-13`「一句话造插件」？**
  `I-13` 用户真正想要的不是「Jolu 进程替我调度 `.ps1` 和解析自创 `view.json`」，而是**「我对 AI 说一句中文，桌面立刻出现风格与 Jolu 灵动岛完全一致的 RTX 4090 / Docker 端口 / CI 绿灯胶囊」**。反转为 Push 后：
  - 精简版官方 Skill（`create-jolu-slot`）只需教外部 AI 为用户生成一个外部小脚本或 Windows 计划任务 / Agent Hook（例如 10 行 PowerShell 调 `nvidia-smi` 后执行 `jolu island push --slot gpu --label "RTX 4090 · 71°C" --value "18.4/24G" --tone warn`）；
  - Jolu 前端完全复用 `IslandContour` + `Bot` 槽位渲染该 JSON，视觉 100% 统一、120ms 上岛、到期自动淡出，**且 Jolu 持凭证主进程永远不运行任何外部脚本**。

---

## §5. 典型端到端协同流程

### 流程 1：主 Agent 借调长上下文外脑分析本地大日志（零 output 复述 + 强制脱敏）

```mermaid
sequenceDiagram
  actor U as 开发者
  participant A as Claude Code
  participant HUB as Jolu MCP Hub (SSE 保活)
  participant GW as 网关 + MaskOverride + ClientKey 预算

  U->>A: 分析 logs/crash.log 定位崩溃根因
  A->>HUB: jolu_consult(target="group/long-context", file_paths=["logs/crash.log"])
  HUB->>GW: 校验工作区路径与命名 Key 额度，直读文件并强制脱敏
  GW-->>HUB: 推理期间每 5s 输出 SSE 进度心跳
  GW->>GW: 确定性路由组选源 + 单轮无工具推理 + 结算 Key 费用
  HUB-->>A: 返回脱敏还原后的根因分析（不消耗 Claude 大量 output tokens）
  A-->>U: 给出诊断与修复建议
```

### 流程 2：零脚本自造硬件质感胶囊（外部脚本 Push → 灵动岛渲染）

```mermaid
sequenceDiagram
  actor U as 开发者
  participant A as Codex / Claude（已同步 create-jolu-slot Skill）
  participant EXT as 本机外部小脚本 / Hook（独立进程）
  participant LOC as Jolu 本地受权控制口
  participant ISL as 胶囊灵动岛（jolu_island_slot）

  U->>A: 帮我在灵动岛盯一下 RTX 4090 显存和 Ollama 状态
  A->>EXT: 按 Skill 生成外部采集脚本（仅调用 nvidia-smi + jolu island push）
  EXT->>LOC: POST /__jolu/local/island/slot/gpu（携带本机令牌）
  LOC->>LOC: 鉴权 + 频控 + TTL 检查
  LOC->>ISL: 更新槽位状态并触发 Bot / 胶囊样式渲染
  Note over ISL: Jolu 主进程零脚本执行、零 UI DSL，视觉 100% 统一
```

---

## §6. 严格先后顺序的落地路线（Step 0 → Step 2）

**原则：先还债、再收口、最后极简上线；上一步未过，不开启下一步编码。**

| 阶段 | 核心目标 | 关键工作项 | 硬验收标准 |
|---|---|---|---|
| **Step 0 · 真机验证清账（硬前置）** | 消灭核心链路「0 真机记录」的盲区，实测客户端兼容性 | ① 按 [Agent 工具调用矩阵](2026-11-24-tool-call-matrix.md) 跑通至少 4 条真实账号工具调用 E2E 记录（覆盖 Anthropic/Chat/Responses 直通与转换、Claude 订阅桥、`mcp_search`）；<br>② 实测 Claude Code、Codex、OpenCode、Antigravity 连接带 Bearer Token 且支持 SSE 心跳的 `/mcp/jolu/hub/<agent>` 实际兼容度与超时阈值 | 所有实测日志与矩阵状态更新进 `docs/verification/` 与能力矩阵，无未经验证的假定 |
| **Step 1 · 底座止血与收口** | 补齐安全与可用性短板，消除割裂 IPC | ① 解耦本地控制口监听（`Mode::Observe`/无代理下同样监听只绑 `127.0.0.1` 的受权控制口，屏蔽 `remote_caller`）；<br>② 修复 `runtime_state.rs:136` 在 `relaxed` 下短路 `jolu-client-` 的缺陷并增加 `agent` 归属字段；<br>③ 补 `gateway/mask` 按次 `MaskOverride` 与 `mcp_hub.rs` `POST -> text/event-stream` 心跳帧；<br>④ 新增本机管理令牌并将 `jolu` CLI 切换为薄客户端 | 本机使用命名 Key 能真实触发日预算与并发限制；`Observe` 模式下 `jolu quota --snapshot` 与 MCP Hub 可直接连通；`cli-requests/` 进入废弃路径 |
| **Step 2 · 4 原语最小闭环与 2 周自用检验** | 仅交付 4 个高杠杆原语，靠真实使用数据决定演进 | ① 在 `mcp_hub.rs` 内建挂载 `jolu_pool_snapshot`、`jolu_consult`、`jolu_sessions_query`、`jolu_island_slot`；<br>② 在灵动岛胶囊实现最多 2 槽位的 `IslandSlot` 状态渲染与高优告警让位逻辑；<br>③ 提供 `create-jolu-slot` 轻量 Skill 与 `jolu island push` / `jolu ask` 命令 | 连续高强度自用 **2 周**，统计 4 个原语的真实周调用频次与省心度；在此期间冻结 `I-13` 脚本运行时与 `I-14`～`I-23` 伴侣玩法 |

---

## §7. 待实证与待拍板事项（Open Questions）

在进入 Step 0 实测与 Step 1 动手前，仅需确认以下 4 项核心决策：

1. **硬前置优先级确认**：是否同意先把 **Step 0（真实账号工具调用 E2E 验证 + 主力 Agent MCP Hub 鉴权/SSE 兼容实测）** 列为启动双向能力改造前不可跳过的硬前置？
2. **本机控制口端口策略**：是复用现有代理端口（无论 `Observe`/`Relay` 统一挂载 `/__jolu/local/*` 与 `/mcp/jolu/hub/*`），还是为本地控制面分配独立、恒定只绑 `127.0.0.1` 的小管理端口（与模型代理端口启停完全解耦，推荐）？
3. **`jolu_consult` 磁盘读取安全边界**：对 `file_paths` 入参，是否锁定为**仅限当前已登记工作区（`project_dir`）内文件 + 跳过 `.env` / 常见密钥文件名 + 总字节上限（如 512 KiB，推荐）**，还是允许读取工作区外指定路径（如系统绝对日志路径）？
4. **产品增长与桌面伴侣分离红线**：是否确认 **「Jolu 持凭证主进程永不执行任何第三方/AI 生成脚本」**；若未来出于社区传播考量确实要做 `.jolu-widget` 分享市场或复杂桌面宠物生态，明确采用**独立无凭证伴侣进程**架构推进？
