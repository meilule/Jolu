# Jolu Agent 双向能力总线（Control Plane）架构与工具清单草案

日期：2026-12-06
状态：**草案（RFC v0.1，不含代码实现；灵动岛审批卡与权限审计面板等界面在落地前需补齐设计稿确认）**
关联文档：
- [产品定位与功能边界](2026-11-23-jolu-product-positioning.md)
- [通用 MCP 配置管理：现状复核、设计与汇聚评估](2026-11-24-mcp-config-management.md)
- [Agent 工具调用矩阵与工具链边界](2026-11-24-tool-call-matrix.md)
- [灵动岛渲染与交互技术方案](2026-11-24-island-rendering-tech.md)
- 设计稿参考：`docs/ui/jolu-new.pen`（`I-13 · 灵动岛进阶概念 02 · AI 一句话造插件`）

---

## §0. 定位演进与核心不变量

[产品定位与功能边界](2026-11-23-jolu-product-positioning.md) 将 Jolu 的现有定位定义为：**「连接并管理多个 AI 账号、把账号池模型接入各 Agent、并通过灵动岛观察状态」**。在这个阶段，通道基本是**单向的**：人类配置路由与连接，Agent 被动把请求发到 Jolu 网关。

本草案探讨下一阶段的演进方向——打通 **Jolu ↔ 外部 Agent 的双向通道**，让 Jolu 从「人用的模型控制台」升级为**「人守边界与拍板、多 Agent 共享模型池 / 上下文 / 灵动岛的本机 AI 能力总线（Local AI Control Plane）」**。外部 Agent（Claude Code、Codex、OpenCode、Cursor、Antigravity 等）不再只是模型消费者，也可以受控地感知额度、借调其他模型、委派同机其他 Agent 协作、触发灵动岛状态与人工确认，以及热载自己生成的桌面微插件。

全设计必须守住 4 条硬不变量：

1. **单一能力内核**：内置 MCP、`jolu` CLI 与桌面端 UI 统一经过 Rust 后端的 `control_plane` 能力服务层，同一能力绝不维护两套权限校验或两套业务逻辑。
2. **会话级调配优先于全局改写**：Agent 调配模型应优先使用**单次借调**或**带 TTL 的作用域偏好**；多 Agent 并发场景下，禁止 Agent 静默改写人类用户的全局默认模型与接线配置。
3. **凭证只进不出与隐私脱敏**：沿用 `backend/src/gateway/mod.rs` 纪律，任何工具返回值、事件广播与审计日志绝不暴露上游明文 Key、OAuth Refresh Token 或未脱敏密钥。
4. **默认保守与分级审批**：沿用 `backend/src/agents/hooks.rs` 与 [通用 MCP 配置管理](2026-11-24-mcp-config-management.md) 原则——默认不主动修改外部 Agent 本地配置；高风险动作与脚本信任必须由用户在灵动岛或主窗口显式确认后才放行。

---

## §1. 现有代码地基复核（直接复用，不重复造轮子）

仓库内已有一批可直接承接双向总线的模块，不需要推翻重写：

| 现有资产 | 代码路径 | 已具备能力 | 在 Control Plane 中的复用方式 |
|---|---|---|---|
| MCP 网关汇聚端与按需发现 | `backend/src/gateway/mcp_hub.rs`、`backend/src/gateway/server.rs`、`backend/src/library/mcp/on_demand.rs` | Streamable HTTP 端点 `POST /mcp/jolu/hub/{target}`（协议 `2024-11-05`）；`local_only` 中间件校验 Host/Origin/局域网白名单；`remote_caller` 屏蔽本地 `stdio`；工具数超过 10 个时自动切换 `find_tools` / `call_tool` 按需发现 | 作为主力通道直接挂载官方内置 `jolu` MCP 服务，零额外常驻进程、不占 Agent 工具上下文窗口 |
| 多 Agent MCP 配置分发与归属保护 | `backend/src/library/mcp/`（`mod.rs`、`store.rs`、`sync.rs` 等） | 覆盖 8 家 Agent 的 MCP 配置格式读写；`user_modified` 按内容归属判定、写前备份与统一并发锁 | 复用其安全分发与用户配置保护能力，向已接入 Agent 暴露内置 `jolu` 服务或独立命令行兜底 |
| 模型目录、路由分组、额度与脱敏 | `backend/src/gateway/`（`catalog.rs`、`routing_groups.rs`、`quota_snapshot.rs`、`budget.rs`、`mask/`、`activity.rs`） | 模型目录与分组策略（`order/rotate/usage/smart/pace/intent`）；额度快照注册表；预扣/回冲预算引擎；隐私脱敏占位替换与还原；网关实时活动流向广播 | 为 Agent 感知额度目录、单次借调模型、独立子预算限额与隐私脱敏提供底层能力 |
| 命令行与桌面端代办队列 | `backend/src/bin/jolu_cli.rs`、`backend/src/ops/cli_requests.rs` | 已支持 `status/catalog/group/provider/settings/tune` 等子命令，以及基于 `cli-requests/` 原子文件的桌面端代办机制 | 作为终端 Agent 与 Skill 自检的兜底入口，并补充 `jolu widget` / `jolu cp` 等子命令 |
| 受控 Agent Hooks | `backend/src/agents/hooks.rs` | 默认关闭、按快照零残留还原、80 字符脱敏摘要、`--agent-hook` 恒返回 0 且绝不阻断 CLI 交互 | 复用轻量回执设计思路与脱敏规范，把外部 Agent 等待状态或任务回传接入灵动岛 |
| 会话交接与非交互执行器 | `backend/src/handoff/`、`backend/src/automation/runner.rs` | 跨工具脱敏事实抽取与交接文档生成；Claude Code / Codex 非交互运行、输出流解析与限额等待续跑 | 复用为跨 Agent 委派（`jolu_handoff_create` / `jolu_delegate_agent`）的执行底座 |
| 胶囊灵动岛舞台与命中系统 | `frontend/src/components/island/`（`IslandContour.tsx`、`Bot.tsx`、`CapsuleIsland.tsx`）、`frontend/src/views/capsule/CapsuleWindow.tsx`、`backend/src/app/island/clones.rs` | 固定透明大舞台窗口、轮廓鼠标穿透、多岛分身、卫星分离气泡与 Bot 表情/环 | 承载模型互调流向指示、L3 交互式人工审批气泡，以及 `I-13` 声明式微插件渲染 |

---

## §2. 总体架构与双向通路设计

### 2.1 系统总览

整个能力总线采用**「一个能力内核 + 两条调用入口 + 三重状态通道」**的收敛结构：

```mermaid
flowchart LR
  subgraph Agents["外部 AI Agent（本机）"]
    A1["Claude Code / Codex / OpenCode / Cursor / Antigravity"]
    A2["Terminal 脚本 / Skills（无 MCP 时）"]
  end

  subgraph Entry["统一接入层（薄入口）"]
    MCP["内置 jolu MCP 服务（挂入 mcp_hub.rs）"]
    CLI["jolu CLI（扩展 jolu_cli.rs）"]
    WFS["微插件约定目录（~/.jolu/widgets/）"]
  end

  subgraph Core["Rust ControlPlaneService（单一能力内核）"]
    AUTH["调用方识别 & remote_caller 隔离"]
    GATE["L1 / L2 / L3 分级权限闸门"]
    GUARD["防循环递归（trace_id / depth）& 子预算"]
    AUDIT["全链路审计日志（SQLite）"]
  end

  subgraph Subsystems["Jolu 后端能力域"]
    GW["网关 & 额度：catalog / quota_snapshot / wire / mask / budget"]
    HAND["协作 & 执行：handoff / automation::runner"]
    ISLAND["灵动岛前端：通知气泡 / L3 审批卡 / Bot 视线与环"]
    WENGINE["微插件运行时：Schema 校验 / 探针执行 / 120ms 热重载"]
  end

  A1 -->|"Streamable HTTP /mcp/jolu/hub/{target}"| MCP
  A2 -->|"Shell / 文件热载"| CLI
  A1 -->|"一句话生成落盘"| WFS
  MCP --> AUTH
  CLI --> AUTH
  WFS --> WENGINE
  AUTH --> GATE --> GUARD --> AUDIT
  AUDIT --> GW
  AUDIT --> HAND
  AUDIT --> ISLAND
  AUDIT --> WENGINE
  ISLAND -.->|"用户点击允许/拒绝（反向回传）"| GATE
  HAND -.->|"task_wait / 异步结果"| MCP
```

### 2.2 正向通道（Agent → Jolu）的三条路径分工

1. **主力通道：内嵌到 `mcp_hub.rs` 的官方内置 `jolu` MCP 服务**
   - 不起独立子进程，直接与网关和 Tauri 宿主共享内存状态（毫秒级读取实时额度快照、当前路由负载、灵动岛队列与在途预算）。
   - 自动复用 `library/mcp/on_demand.rs` 的 `find_tools` / `call_tool` 按需发现机制，开放 15+ 个工具也不会撑爆 Agent 的上下文 Token。
   - **局域网隔离**：当请求标记为 `remote_caller == true`（局域网远端接入）时，内置 `jolu` 控制工具**默认全部屏蔽**，仅允许本机回环进程调用。
2. **兜底与自检通道：`jolu` CLI 扩展（[jolu_cli.rs](file:///d:/develop/Jolu/backend/src/bin/jolu_cli.rs)）**
   - 面向纯终端脚本、无 MCP 支持的旧工具，以及 `create-jolu-widget` 等 Skill 的本地自检。
   - 本地校验类命令（如 `jolu widget validate / test`）直接复用 Rust 内核本地完成；需要通知桌面端或读取运行态的命令通过 [cli_requests.rs](file:///d:/develop/Jolu/backend/src/ops/cli_requests.rs) 或本机受权回环管理口转发，桌面端未运行时给出明确引导。
3. **微插件专用旁路：`~/.jolu/widgets/<id>/` 文件契约 + 热重载**
   - 承接 `I-13` 设计理念：外部 Agent 读完官方 Skill 后只需写声明式文件即可，**哪怕用户没配 MCP 也没把 `jolu` 加进 `PATH`，依然能完成“一句话造插件并热载上岛”**。

### 2.3 反向通道（Jolu → Agent）如何回传

- **同步直返**：只读查询、`jolu_ask_model` 单次借调、微插件校验结果等在单次 MCP `tools/call` 中直接返回结构化 JSON。
- **异步句柄 + 阻塞等待**：跨 Agent 委派（`jolu_delegate_agent`）可能耗时数十秒到数分钟，调用立即返回 `{ task_id, status: "pending_approval" | "running" }`，Agent 通过 `jolu_task_wait(task_id, timeout_sec)` 长轮询等待终态结果（每次最长等待 25~30s，支持断线续等）。
- **人工审批阻塞回传**：需要人类确认的 L3 工具或显式 `jolu_island_ask_approval` 会在灵动岛弹出确认气泡，等待用户点击**允许 / 拒绝**后把决策回传给调用方 Agent；超时未操作默认按**拒绝（deny）**处理，绝不默认放行。

---

## §3. 三层权限模型与五大安全护栏

### 3.1 L1 / L2 / L3 三层权限分级

每项开放给 Agent 的能力都在注册表元数据中硬编码声明风险级别，用户可在主窗口总控开关上进一步收紧（只允许降权，不允许 Agent 自行提权）：

| 级别 | 语义定位 | 默认放行策略 | 灵动岛表现 | 典型操作 |
|---|---|---|---|---|
| **L1 · 只读感知与轻量提示** | 无副作用、不额外扣费、不改任何配置与磁盘用户文件 | 总开关开启后默认自动放行 | 轻量胶囊徽章 / 进度提示（带频控，不打断操作） | 查额度、查预算、查模型目录、搜会话与交接摘要、推送非打扰状态气泡、查看微插件 Schema/本地校验 |
| **L2 · 受限弹性调配** | 会产生受控费用或修改瞬态作用域状态，但不改全局持久化配置 | 在**白名单 + 子预算 + 防环规则**内自动放行；超阈立即拦截或升级为 L3 确认 | 胶囊显示借调流向指示（如 `Claude 借调 → kimi-k2`） | 单次借调池内模型（`jolu_ask_model`）、设置带 TTL 的当前会话选路提示（`jolu_route_hint`）、生成脱敏交接摘要、测试纯声明式微插件 |
| **L3 · 高影响变更 / 跨 Agent 执行 / 脚本信任** | 修改持久化配置、拉起外部 Agent 进程（尤其涉及写工作区）、信任或热载含本机脚本的插件 | **必须人工显式确认**（不设默认免审自动执行） | 灵动岛弹出卫星交互审批气泡（展示：发起 Agent、动作、目标、预估成本、风险摘要），支持「允许一次 / 拒绝」 | 切换全局 Profile、委派另一个 Agent（尤其带写权限）、提交自动化任务草稿、首次信任或变更哈希后的脚本探针微插件 |

### 3.2 五大安全护栏

1. **防循环递归（Recursion Guard）**
   - 每次通过 `ControlPlaneService` 发起的模型借调或 Agent 委派，都在网关请求头 / 运行上下文里注入 `trace_id`、`caller_agent` 与 `call_depth`。
   - 规定默认最大深度 **`MAX_CALL_DEPTH = 1`**（即：人类 → Agent A → 借调模型 / 委派 Agent B 允许；Agent B 不得再递归调用 `jolu_ask_model` 或 `jolu_delegate_agent`），彻底杜绝 A ↔ B 死循环刷爆额度。
2. **Agent 独立子预算（Sub-Budget）**
   - 复用 `backend/src/gateway/budget.rs` 体系，但为 Agent 主动发起的 L2/L3 调用建立独立额度池（例如：`agent_single_call_usd_cap` 单次上限、`agent_daily_usd_cap` 每日上限、`agent_rpm_cap` 频次上限），与人类正常编码对话隔离计账，超限即拒绝并返回明确余额原因。
3. **会话级调配优先于全局改写**
   - Agent 切换模型优先用 `jolu_ask_model`（单次请求级）或 `jolu_route_hint`（仅绑定特定 `caller_agent + project_key`，TTL 默认 15 分钟且进程退出失效）。用户显式切换全局 Profile 属于 L3 人工确认动作。
4. **默认脱敏与最小上下文原则**
   - `jolu_ask_model` 与 `jolu_delegate_agent` 在传递日志、报错片段或交接摘要前，默认经过 `gateway/mask/` 与 `handoff/facts/` 脱敏处理，过滤密钥、Token、内网地址与个人隐私字段；严禁向外部借调模型发送无关环境变量或完整凭据文件。
5. **全链路审计与透明可追溯**
   - 在 SQLite 新增 `agent_control_audit` 表，记录每次调用的关键事实：
     `id, ts_ms, caller_agent, project_key, tool, tier, decision (allow/deny/timeout/error), trace_id, call_depth, cost_usd_micros, latency_ms, summary`
   - 所有 L2/L3 调用与 L3 审批记录可在主窗口审计列表查看，严禁将明文提示词正文或密钥写入审计摘要。

---

## §4. 内置工具清单草案（MCP Tools + CLI 映射）

> 命名规范：所有内置工具统一以 `jolu_` 为前缀；若挂入 `mcp_hub.rs`，通过 `jolu:<tool>` 或按需发现入口（`find_tools` / `call_tool`）暴露，避免与其他第三方 MCP 重名。

### 域 A · 全局感知与自省（L1）

| MCP 工具名 | 权限 | 关键入参 | 返回要点 | 对应 `jolu` CLI | 阶段 |
|---|---|---|---|---|---|
| `jolu_quota_status` | L1 | `platform?, connection_id?` | 各已连接账号/订阅的剩余百分比、最紧窗口、重置倒计时、快照新鲜度与未知状态标识（不返回任何密钥） | `jolu quota` 增强 `--all --json` | P1 |
| `jolu_budget_status` | L1 | `scope? ("user" \| "agent")` | 今日/本周/本月已用 Token 与估算费用、Agent 子预算剩余额度、各路由分组当前健康度 | `jolu cp budget --json` | P1 |
| `jolu_model_catalog` | L1 | `protocol?, capability?, only_available?` | 可用模型与 `group/<slug>` 列表、当前分组策略、标注「可借调 / 已用满 / 未知」 | `jolu catalog --json`（已有） | P1 |
| `jolu_session_search` | L1 | `query, platform?, project_path?, limit?` | 跨平台近期会话索引（标题、平台、项目路径、时间、ID，不含敏感正文全文） | `jolu sessions search <query>` | P1 |
| `jolu_handoff_read` | L1 | `handoff_id \| session_id` | 读取已生成的脱敏交接事实摘要与导出 Markdown | `jolu handoff show <id>` | P1 |

### 域 B · 模型互调与路由协作（L2 / L3）

| MCP 工具名 | 权限 | 关键入参 | 返回要点 | 对应 `jolu` CLI | 阶段 |
|---|---|---|---|---|---|
| `jolu_ask_model` | **L2** | `target`（模型名或 `group/<slug>`）, `messages` 或 `prompt`, `system?`, `max_tokens?`, `mask_pii? (默认 true)`, `purpose` | 目标模型回复文本、实际路由到的来源名（脱敏）、Token 用量、估算费用与 `trace_id`（不提供跨协议隐式工具执行，定位纯分析/评审/长文总结外脑） | `jolu ask <target> ...` | P2 |
| `jolu_route_hint` | **L2** | `prefer_group_or_model, ttl_minutes? (默认 15, 上限 60), reason` | 仅对当前 `(caller_agent, project_key)` 生效的临时选路偏好与到期时间，不改全局默认接线 | `jolu cp route-hint ...` | P2 |
| `jolu_profile_switch` | **L3** | `profile_name, reason` | 需经灵动岛/主窗口人工批准；批准后切换指定 Profile 并返回切换前快照名（便于回滚） | `jolu use <name>`（已有） | P3 |

### 域 C · 跨 Agent 协作与交接（L1 / L2 / L3）

| MCP 工具名 | 权限 | 关键入参 | 返回要点 | 对应 `jolu` CLI | 阶段 |
|---|---|---|---|---|---|
| `jolu_handoff_create` | **L2** | `session_id?, target_agent, scope_summary, focus?` | 调用 `handoff` 管线生成脱敏交接文档并返回 `handoff_id` 与脱敏后的交接包 | `jolu handoff create ...` | P3 |
| `jolu_delegate_agent` | **L3** | `target_agent ("claude-code" \| "codex" ...), cwd, task_prompt, mode ("readonly_review" \| "workspace_write"), handoff_id?, timeout_sec?` | **强制 L3 人工审批**，尤其 `workspace_write` 高亮警告；启动隔离非交互任务并立即返回 `{ task_id, status }`，执行过程实时汇报至灵动岛 | `jolu cp delegate ...` | P3 |
| `jolu_task_status` | L1 | `task_id` | 查询异步委派任务当前状态、已耗时、改动文件列表与节选输出日志 | `jolu cp task status <id>` | P3 |
| `jolu_task_wait` | L1 | `task_id, wait_sec? (上限 30)` | 阻塞等待审批结果或任务阶段终态，返回终态结果、产出摘要与退出原因 | `jolu cp task wait <id>` | P3 |

### 域 D · 灵动岛桌面交互与自动化（L1 / L3）

| MCP 工具名 | 权限 | 关键入参 | 返回要点 | 对应 `jolu` CLI | 阶段 |
|---|---|---|---|---|---|
| `jolu_island_notify` | L1 | `title, detail?, tone ("info" \| "success" \| "warn" \| "error"), progress? (0..100), ttl_sec?` | 在灵动岛胶囊推送轻量状态或长任务进度（内置每 Agent 频控与防刷屏合并） | `jolu island notify ...` | P1 |
| `jolu_island_ask_approval` | **L1 发起 · 阻塞待人拍板** | `title, summary, details?, options? (默认 允许/拒绝), timeout_sec? (默认 120)` | Agent 遇到不确定/高风险步骤时主动请求人类在灵动岛拍板；返回 `{ approved, choice, reason? }`，超时一律 `approved: false` | `jolu island ask ...` | P2 |
| `jolu_automation_propose` | **L3** | `name, trigger (cron/quota), target_agent, cwd, prompt, skills?` | 仅创建**未启用的自动化草稿**并弹出人工审批启用，绝不私自挂上定时后台执行 | `jolu automation propose ...` | P3 |

### 域 E · 自生长微插件生态（衔接 `I-13`，L1 / L2 / L3）

| MCP 工具名 | 权限 | 关键入参 | 返回要点 | 对应 `jolu` CLI | 阶段 |
|---|---|---|---|---|---|
| `jolu_widget_schema` | L1 | 无 | 返回当前版本的 `manifest.json` / `view.json` JSON Schema、允许的探针类型、语义色令牌表与 6 个标准参考示例 | `jolu widget schema` | P1 |
| `jolu_widget_validate` | L1 | `widget_dir` | 对磁盘插件包进行静态 Schema 校验、字段长度/颜色令牌检查与路径安全检查 | `jolu widget validate <dir>` | P1 |
| `jolu_widget_test` | **L2**（声明式）/ **L3**（未信任脚本） | `widget_dir` | 实际跑一次探针（声明式探针自动放行，本地脚本在受控沙箱且获得信任后运行），返回原始 JSON 与映射后的胶囊四槽位预览 | `jolu widget test <dir>` | P1 |
| `jolu_widget_mount` | **L2**（声明式）/ **L3**（含脚本） | `widget_id, mode ("clone" \| "slot" \| "alert_only")` | 热加载并按指定方式挂载上岛；含脚本且未信任时先拉起 L3 源码审计授权卡 | `jolu widget mount <id>` | P1–P2 |

---

## §5. 与「AI 一句话造插件（I-13）」的融合契约简稿

结合 `docs/ui/jolu-new.pen` 中 `I-13` 画板设定，微插件生态通过**「视觉权归 Jolu，数据权归插件，生成与微调权归本机 AI」**的契约保证 30 秒生成、120ms 热重载且视觉 100% 统一。

### 5.1 插件包目录与分享格式

- **工作目录**：`~/.jolu/widgets/<widget-id>/`
  - `manifest.json`：插件 ID、名称、刷新周期（`intervalMs`，设下限防空转）、挂载形态（`clone / slot / alert_only`）、权限声明（访问的域名 / 端口 / 是否含本地脚本）与探针配置。
  - `view.json`：纯声明式模板（禁止任意 HTML/JS/CSS），定义胶囊 4 槽位与展开态 Bento 卡片的数据绑定规则及条件预警规则。
  - `probe.ps1` / `probe.py` / `probe.mjs`（**仅进阶场景需要**）：必须向 `stdout` 输出单行结构化 JSON。
  - `state.json`（可选）：由 Jolu 运行时托管的轻量键值状态（供饮水 `+1 杯`、专注番茄钟等动作按钮更新）。
- **单包分享（`.jolu-widget`）**：标准化压缩归档（含 `manifest.json`、`view.json`、可选脚本与文件 SHA-256 摘要），支持导入 Jolu 时自动做静态校验；若内含脚本文件，默认进入**待信任冻结态**，必须由用户在审计弹窗看完脚本源码并点击「信任并启用」后方可调度执行；后续脚本内容哈希变更须重新确认（本机用户在开发热载清单里的自建插件可选择开启开发信任标记）。

### 5.2 两档数据探针分级（70% 场景零脚本）

| 探针档位 | 适用场景（对应 `I-13` 画廊） | 运行方式与安全边界 |
|---|---|---|
| **Tier A · 声明式内置探针（优先）** | `http`（GitHub PR/CI、行情汇率、极简天气）、`tcp_port`（本地端口 `:3000/:5432` 灯阵）、`timer`（喝水 / 专注计时） | 由 Rust 运行时原生异步执行；**零脚本进程开销**；`http` 复用 `gateway/net_guard.rs` 地址安全校验并支持声明 JSONPath 提取；导入时仅需确认声明的域名/端口 |
| **Tier B · 受控本地脚本探针** | 必须调用系统命令的场景，如 `nvidia-smi` + `ollama ps`（RTX 4090 雷达）、`docker ps` | Windows 强制 `CREATE_NO_WINDOW` 无黑框、强制 UTF-8、单次超时 `3000ms`、stdout 上限 `64 KiB`、单插件并发互斥（上一次未结束不叠开新进程）、失败超阈值自动指数退避 |

### 5.3 胶囊声明式视觉槽位与热重载链路

- **胶囊收缩态严格 4 槽位**：
  - `bot`：`ringPercent`（`0..100`）、`ringColor`（仅限语义令牌 `green / amber / red / blue / muted`）、`expr`（`idle / focus / alert / happy`）、`alertWhen`（条件表达式触发琥珀/红色预警与 `alert_only` 冒泡）。
  - `left`：图标令牌 + 短标题（自动超长截断，如 `RTX 4090 · 71°C`）。
  - `middle`：等宽关键数值（如 `18.4/24G`、`CI 6/6 ✓`）。
  - `right`：状态徽章或微交互动作按钮（如 `68 tok/s`、`+1 杯`）。
- **展开态标准积木**：仅开放 `progress_bar`（进度条）、`metric_grid`（双列指标）、`status_list`（端口/容器灯阵）与 `actions`（外链跳转 / 更新 `state.json` / 立即探测 / 打开目录让 AI 微调）。
- **120ms 热重载链**：Rust 文件监听 `~/.jolu/widgets/` → 100ms 防抖 → 校验 `manifest.json` + `view.json` → 立即触发探针探测一次 → 推送事件至 `CapsuleWindow` / `WidgetCapsuleView`，直接在现有 `IslandContour` + `Bot` 外壳内热更新。
- **官方 `create-jolu-widget` Skill**：由 Jolu 现有 Skills 管理器一键写入各外部 Agent，内置完整 Schema 与 6 个画廊范例，并要求 AI 写入文件后先调用 `jolu_widget_validate` + `jolu_widget_test`（或 `jolu widget validate / test`）确认通过再交付用户。

---

## §6. 典型端到端协同流程

### 流程 1：主 Agent 感知额度并单次借调模型池“外脑”（L1 → L2）

```mermaid
sequenceDiagram
  actor U as 用户（主 Agent 终端）
  participant A as Claude Code
  participant CP as Jolu Control Plane
  participant GW as 网关与脱敏模块
  participant IS as 灵动岛

  U->>A: 分析 200KB 崩溃日志给修复方案
  A->>CP: jolu_quota_status() / jolu_model_catalog()
  CP-->>A: 返回当前连接余量与池内长上下文可用模型
  A->>CP: jolu_ask_model(target, masked_logs, purpose)
  CP->>CP: 校验 L2 白名单 + 子预算 + call_depth <= 1
  CP->>GW: 隐私脱敏 + 路由转发到目标模型
  CP->>IS: 推送短暂流向微标（Claude -> 长上下文模型）
  GW-->>CP: 返回分析摘要与实际用量
  CP->>CP: 结算 Agent 子预算并写入 agent_control_audit
  CP-->>A: 返回脱敏还原后的诊断结论
  A-->>U: 给出最终修复方案
```

### 流程 2：主 Agent 委派另一 Agent 独立审阅并由灵动岛人工拍板（L2 → L3）

```mermaid
sequenceDiagram
  participant C as 主 Agent（Claude Code）
  participant CP as Jolu Control Plane
  participant IS as 灵动岛审批气泡
  actor U as 人类用户
  participant X as 被委派 Agent（Codex）

  C->>CP: jolu_handoff_create(scope, focus)
  CP-->>C: 返回脱敏交接包 handoff_id
  C->>CP: jolu_delegate_agent(codex, readonly_review, handoff_id)
  CP->>IS: 弹出 L3 审批卡（发起方 / 只读模式 / 目标目录）
  CP-->>C: 返回 { task_id, status: "pending_approval" }
  C->>CP: jolu_task_wait(task_id, wait_sec=30)
  U->>IS: 点击「允许这次」
  IS->>CP: 回传人工放行决策
  CP->>X: 经 automation::runner 隔离启动（禁用其再递归调用）
  X-->>CP: 输出审阅报告（实时进度同步至灵动岛）
  CP-->>C: task_wait 返回完成状态与审阅结论
```

---

## §7. 分期落地路线建议（Phase 0 ~ Phase 3）

| 阶段 | 核心目标 | 关键交付项 | 验收标准与用户价值 |
|---|---|---|---|
| **Phase 0 · 总线骨架与安全地基** | 建立统一能力内核与审计基线，不开放外部写与调模风险 | 新建 `backend/src/control_plane/`（权限模型、策略配置、防环上下文、`agent_control_audit` SQLite 表）；将内置 `jolu` 虚拟 Server 挂入 `gateway/mcp_hub.rs`（默认关闭、支持 `remote_caller` 强制隔离） | `mcp_hub` 能受控列出并审计一次测试工具调用；`remote_caller == true` 请求下内置控制工具完全不可见 |
| **Phase 1 · 只读感知 + 灵动岛提示 + 微插件 MVP** | 跑通最稳的 L1 感知与 `I-13` 一句话造插件闭环 | 落地**域 A 全部 L1 只读工具** + `jolu_island_notify`；落地 `backend/src/widgets/`（热重载、Tier A/B 探针）+ `WidgetCapsuleView`；内置 `create-jolu-widget` Skill + `jolu widget validate / test` CLI | 用户在 Claude/Codex 中一句话生成 RTX 4090 / 端口灯阵插件，120ms 热载上岛且视觉完全融入原胶囊；Agent 能准确读到实时额度与目录 |
| **Phase 2 · 模型互调 + 灵动岛人工审批闭环** | 激活多模型“借脑”与人在灵动岛做守门人的核心交互 | 落地 `jolu_ask_model`（独立子预算 + 隐私脱敏 + `MAX_CALL_DEPTH = 1`）与 `jolu_route_hint`；完成灵动岛 L3 交互式审批卫星气泡（`jolu_island_ask_approval` + L3 统一拦截）；主窗口增加权限策略开关与审计流水 | 主 Agent 可一键借调池内其他模型；灵动岛能直观显示「谁在借调谁」以及「点击允许/拒绝」并准确结算 Agent 子预算 |
| **Phase 3 · 跨 Agent 协作与分享生态** | 让本机多个 Agent 在人类监督下分工协作与流转插件 | 落地 `jolu_handoff_create` + `jolu_delegate_agent`（**先只开放 `readonly_review` 只读审阅，稳定后再评估开放受控 `workspace_write`**）+ `jolu_automation_propose`；完成 `.jolu-widget` 单包导入源码审计与 6 个画廊预设模板 | Claude 可安全委派 Codex 审阅代码并拿回结果；外部导入含脚本的 `.jolu-widget` 必须源码确认后才允许执行 |

---

## §8. 待决策问题清单（Open Questions）

在进入设计稿补充与 Phase 0 编码前，建议优先拍板以下 6 个边界问题：

1. **Control Plane 能力入口默认暴露策略**：当用户开启「Agent 双向总线」总开关时，是**默认挂载到 `mcp_hub.rs` 对已接入 MCP Hub 的 Agent 自动可见**（推荐：体验无感），还是需要在每个 Agent 的分发列表里手动逐个勾选启用？
2. **`jolu_ask_model` 的协议与工具权限范围**：借调其它模型时，建议一期仅定位为**「纯文本/结构化思考外脑」**（不开放让被借调模型再去调工具的二次循环，可控且不会引发嵌套副作用）；是否同意该收口定位？
3. **跨 Agent 委派（`jolu_delegate_agent`）一期权限范围**：建议一期**仅开放 `readonly_review`（只读代码审查/测试分析，配合 `--permission-mode plan` 或只读沙箱）**，把直接改文件的 `workspace_write` 留到二期隔离工作区成熟后启用（推荐）；或者一期就需要允许互改工作区文件？
4. **L3 审批气泡的超时策略与触发方式**：当用户专注其他全屏应用未及时点击灵动岛审批气泡时，建议默认 **`120s` 超时自动拒绝**（安全默认），同时保留可配置的超时秒数与审计提示；是否接受？
5. **微插件（`I-13`）上岛后的默认挂载形式**：用户用 AI 新建一个微插件后，默认以**独立分身胶囊**出现（一眼看到但多占屏幕位置）、**主胶囊切槽**（不增窗口，需切换），还是按类型**默认挂为主胶囊切槽 / 条件预警冒泡**并支持一键拆出为分身（推荐）？
6. **界面补充节奏**：Phase 2 的**灵动岛 L3 审批卡气泡**与主窗口 **Control Plane 权限/子预算/审计面板**目前在 `docs/ui/jolu-new.pen` 中尚无正式画板。建议在进入 Phase 2 前先按规范在 `jolu-new.pen` 补齐画板确认后再动前端，是否按此节奏推进？
