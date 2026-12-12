# Jolu 全项目深度测试：问题清单与修复建议

> 日期：2026-12-12　测试方式：8 个子代理并行，分方向深度测试，主代理逐条抽查后汇总
> 基线：main @ aea45c4 加上本会话未提交的网关改动（WorkBuddy 非流式、自引用防护、namespace 展平、web_search 代搜、代搜逐轮记账）
> 测试纪律：不改仓库已跟踪文件，不做 git 写操作，不碰真实用户数据和工具配置，不发真实模型请求。探针、复现测试和截图都在 `output/deep-test/{a..h}/`（已被 git 忽略）

## 修复进度

| 批次 | 状态 | 说明 |
|---|---|---|
| 8 条 P0 | ✅ 已修（2026-12-12，未提交） | D1、E1、F1、F2、F3、F4、F5、H1。F2 按「有工具接入时拒绝改端口」处理。除 F2 外每条都有回归测试；F2 涉及桌面端 AppHandle，只做了编译和现有测试验证 |
| E9、E10 | ✅ 已修（未提交） | 「转移」只计失败后换候选；Key 每日请求数按 request_uid 去重；上下文按首轮输入校准 |
| 26 条 P1 | ✅ 已修（未提交） | 6 个子代理在隔离副本里并行修复，主代理审阅补丁后合并。取舍：E2 只排除 paused；E5 取消时只释放在途；C2 退出时结束进程树（另加 Job Object）；F8 只加接入前提示 |
| P2、P3 | 待修 | — |

合并后验证（主工作区）：后端全量 2066 个测试通过、0 失败，构建零告警；`pnpm run check`（前后端架构、i18n、typecheck）通过；前端测试 635 个、脚本测试 41 个全部通过。

### P1 修复中各组提出、留待鼠鼠决定的点

| 来源 | 问题 | 现状 |
|---|---|---|
| 组 3 / F9 | Claude 顶层 `model`：用户在接线期间改过的值，断开后保留；如果改成了网关模型 id，直连上游时可能不认 | 按「用户改过的不还原」处理 |
| 组 3 / F9 | Claude `effortLevel`：用户在接线期间改过的值，断开时仍按快照覆盖（接线时下调的值没记账） | 未改 |
| 组 3 | 写过主模型后用 `model=None` 重新接入，`applied.model` 变空，断开时上一轮的档位值认不出来（已有缺陷） | 未改，建议单列 |
| 组 3 | Claude 的「顶层 model 与 ANTHROPIC_MODEL 冲突」等接入前提示，前端只给 Gemini 接了确认弹窗 | 待定是否对所有工具展示 |
| 组 3 | 自定义工具在写完文件、标记 wired 之前崩溃，启动时会被标成 idle | 未改 |
| 组 3 | 顺手修了自定义工具 `custom::plan_wire` 的同类漂移快照问题（不在原清单）；为与生产调用一致，改了 6 个已有 Claude 测试的输入（断言未改） | 已合并，请确认 |
| 组 4 / E4 | Chat 流式块里的 model 用调用方请求的名字（与非流式一致），不用上游真实名字 | 已按此实现 |
| 组 4 | Anthropic → Chat 的 `prompt_tokens` 不含缓存读写，开了缓存时调用方看到的上下文占用偏小 | 另一个问题，未改 |
| 组 4 / E3 | 历史推理摘要回传为 `reasoning_content`，未在真实上游验证，个别严格校验的 Chat 服务商可能不接受 | 已实现 |
| 组 5 / B1 | Qwen Code 的输出是否含思考取决于所用服务商，目前按「不含」处理（与原来一致） | 待定是否逐行判定 |
| 组 5 / B3 | Qoder 账本的 `gmt_modified` 列名未用真实账本核实；列不存在时只靠 10 分钟回看兜底 | 已实现 |
| 组 5 / B2 | 已入库的 Gemini 订阅记录思考 Token 偏低，无法补回 | 待定是否在界面提示 |
| 组 6 / C2 | 中断通知改为退出时发送（以前是下次启动时）；`app.restart()`（更新安装后重启）路径可能不触发清理，只能靠 Job Object | 已实现 |
| 组 6 / H4 | warm-up 失败后退避 15 分钟起翻倍、8 小时封顶，只存在内存 | 参数可调 |
| 组 2 | `mcp_save_projects` 是同步命令，等 Skills 锁时界面可能短暂卡住；跨盘移动后隐藏临时目录可能删不干净 | 已实现 |

## 一、总览

| 严重程度 | 数量 | 含义 |
|---|---|---|
| **P0** | 8 | 数据丢失、损坏用户配置、安全绕过 |
| **P1** | 26 | 功能错误、静默改错数据或费用、影响 AI 工具原有功能 |
| **P2** | 39 | 明显体验问题、局部数据不准 |
| **P3** | 34 | 细节、i18n、边界格式 |
| 合计 | **107** | D6 与 F10 是同一个问题，已合并 |

各方向的测试范围：
- A：供应商与签到
- B：用量统计与计价
- C：会话、交接与自动化
- D：Skills、MCP 与 Library
- E：模型路由网关
- F：Agent 接线
- G：前端交互
- H：设置、灵动岛、更新与存储

**证据等级**（「证据」列）：
- **主复核**：主代理回到代码里亲自核对过。
- **测试复现**：子代理在隔离副本里写了测试并实际跑出失败。
- **探针**：用 node、python 或独立 Rust 探针实测。
- **截图**：在浏览器预览中实际点出来。
- **读码**：代码路径确定，但没有实跑。

前端门禁基线：`pnpm run check` 通过；前端 node 测试 634 个全部通过；浏览器巡检时控制台 error、warning 都是 0。

---

## 二、P0（8 条）：优先修

| 编号 | 问题 | 位置 | 修复建议 | 证据 |
|---|---|---|---|---|
| D1 | 卸载时勾选「删除全部本地数据」，会把用户在 Jolu 里停用过的 Claude Skills 永久删除。停用区在 `%APPDATA%\dev.ningz.jolu\skills-disabled`，`--restore-agents` 不会把它们移回原位。确认框还写着「各工具配置不受影响」 | `backend/windows/installer.nsi:932`、`backend/src/lib.rs:104-145` | 在 `restore_agents_headless` 里加一步 `skills::restore_parked`，逐条移回原位；原位置已有同名目录时改名后放回；移回失败就走现有的「还原失败→默认保留数据」二次确认。确认框文案同步修改 | 主复核 |
| E1 | Gemini 原生入口 `/v1beta/...` 完全绕过命名客户端 Key 的模型白名单、账号范围、Token 预算和并发上限。同一把 Key 走 Chat 入口返回 403，走 Gemini 入口返回 200 | `gateway/adapter/gemini.rs:28-178`、`gateway/server.rs:139-166` | 把 `ingress::prepare` 里客户端 Key 相关的四步（白名单、并发槽、预算预扣、账号范围）抽成公共函数，Gemini 入口复用；响应套上回冲和持槽。不带 Key 的本机请求不受影响 | 主复核、测试复现 |
| F1 | 用户原本就指向本机的上游（claude-code-router、LiteLLM、Ollama、本地 Gemini 代理），在快照时被当成「网关值」丢掉，接入再断开后无法还原。Claude 的 BASE_URL 被删，Codex 回落到 openai | `gateway/wiring/claude.rs:502,518`、`codex.rs:135,141`、`gemini_opencode.rs:71`；根因 `wiring/mod.rs:111` 的 `is_gateway_value` 把所有 localhost 都算网关 | 快照和还原时，判断「是不是我们写的」改用严格条件：本实例端口、`jolu-` 令牌、`Applied` 记录的值。宽松谓词只留给断开守卫 | 主复核、测试复现 |
| F2 | 在「设置 › 网络 › CLI 本地代理」改端口（中转模式）会绕过接线保护：已接入工具全部连不上；下次启动自愈把快照清空；逃生门和卸载也不再还原 | `proxy/host.rs:236-266`、`gateway/escape.rs:475-498`、`service/gateway/wiring_restore.rs:38-42` | Relay 分支改端口时复用 `set_gateway_port_locked` 的保护（拒绝，或先还原再改）。启动自愈对「令牌是本实例的、只有端口不同」的情况不 `mark_idle`。`restore_all` 对非 idle 的记录也执行还原 | 主复核 |
| F3 | Kimi：`providers` 或 `models` 写成内联表（合法 TOML）时被整段覆盖，用户的 moonshot 供应商和 Key 永久丢失 | `gateway/wiring/kimi.rs:95-112,138-140` | 用 `as_table_like_mut()` 同时处理 Table 和 InlineTable；遇到真正不是表的值就拒绝，不要替换 | 测试复现 |
| F4 | dsh：顶层序列整体缩进，或条目里用紧凑序列（`tags:\n- mine`）时，接线写出非法 YAML，接入期间 dsh 无法加载配置 | `gateway/yaml_lines.rs:61`、`wiring/dsh.rs:218-235,308-323` | 按第一个条目的实际缩进识别条目；写完后做一次只读的 YAML 解析校验，失败就拒绝写入 | 测试复现、PyYAML 校验 |
| F5 | Pi：用户只设了 `defaultModel`、没设 `defaultProvider` 时，断开会把 `defaultModel` 一起删掉 | `gateway/wiring/pi.rs:174-176,213-217` | 两个键分开还原：快照里有值就写回，值为 null 才删 | 测试复现 |
| H1 | settings.json 不是 UTF-8 时（例如用 PowerShell 5.1 的 `Set-Content` 按 GBK 保存），整份设置被默认值覆盖写回。不留 `.corrupt`，也不读 `.lastgood`，会丢失搜索 Key、自定义端口、分身、接线记录 | `backend/src/settings/mod.rs:92` | 只有 NotFound 才用默认值；其他读取错误先把原始字节另存为 `.corrupt`，再走 `.lastgood` 回读 | 主复核 |

---

## 三、P1（26 条）

### 3.1 静默改错用户数据或配置

| 编号 | 问题 | 位置 | 修复建议 | 证据 |
|---|---|---|---|---|
| A1 | 用「本机登录」导入一个账号，会把同平台**所有**订阅账号都加入模型池，包括用户主动移出的和已暂停的 | `commands/providers.rs:812-816` | 只对本次新增的 id 执行 `set_serve`，或者删掉这段，由前端已有的 `setServeMany(added)` 负责 | 主复核 |
| A2 | 自动同步会把唯一一条已暂停的连接改回「已连接」，并换掉它的凭证。注释写着「paused 会被拒绝」，但实际没有这个判断 | `auth/connections/sync.rs:32-108,144-170` | 在 `sync_from_local_with` 里跳过已暂停的连接，UPDATE 加上 `AND status!='paused'` | 主复核 |
| D2 | 在 OpenCode 页启停共享目录（`~/.claude/skills`、`~/.agents/skills`）里的 Skill，实际改的是 Claude Code（整个目录被移走）或 Codex 的 config.toml | `skills/backup.rs:44-54`、`commands/skills.rs:72` | 启停、删除、详情命令都带上 `platform`，`locate` 只在该平台的根目录里查找 | 探针、读码 |
| D3 | 连续快速启停两个 Skill，会丢掉一条停用登记，被停用的 Skill 在 Jolu 和 Claude Code 里都看不到了 | `skills/edit.rs:490-503`、`toggle.rs:53-75` | 所有会读写 `skills.json` 的命令加进程级锁，并在锁内重新 `load_config` | 读码 |
| D4 | 同盘改名失败（例如目录被终端或编辑器占用）也会走「复制再删除」兜底：原目录被清空，副本没有登记，Skill 下落不明 | `skills/toggle.rs:29-43,58` | 只有跨盘错误（17）才复制；被占用时直接报错不改动；复制后删除失败要登记或回滚 | 主复核、探针 |
| D5 | 编辑超过 512KB 的 SKILL.md 并保存，文件尾部被截断 | `skills/edit.rs:67`、`SkillEditor.tsx:83,133` | `detail.truncated` 为真时禁止编辑；后端保存时遇到超过上限的文件直接拒绝 | 读码 |
| D6 / F10 | 写前备份的文件名只有「文件名 + 秒」，同名的 settings.json、mcp.json、.env、cordis.patch.yml 互相覆盖，兜底备份失效 | `gateway/wiring/files.rs:144-156`、`agents/custom.rs:435` | 备份名加入 agent、路径哈希和毫秒，用 `create_new` 防止覆盖 | 测试复现 |
| F6 | 外部改了配置（出现漂移）后再点「接入」，仍沿用最早的快照，断开时会把用户后来换的上游改回旧值 | `gateway/escape.rs:180`、`wiring/mod.rs:293-295` | 只有文件仍是我们写的时候才沿用旧快照，否则按当前文件重新取快照 | 测试复现 |
| F9 | 接入期间用户自己的改动，在断开时被覆盖（Claude 的 env 键、Qwen 的 model、Antigravity 的自定义模型、WorkBuddy 的 availableModels），和确认弹窗「你改过的不会被还原」的承诺相反 | `wiring/claude.rs:419-441`、`qwen.rs:280-293`、`antigravity.rs:197-202`、`workbuddy.rs:275-277` | 每个键只在「当前值等于 `Applied` 记录的写入值」时才还原 | 测试复现 |
| H2 | 用 CLI 改的设置被桌面端「吸收」后不再触发副作用：`jolu settings set privacy_masking on` 后界面显示已开启，网关实际仍没有脱敏，直到重启 | `settings/mod.rs:129-147,185-188` | 加一个 `external_absorbed` 标志；`reload_external` 看到它为真时返回 true，触发副作用 | 读码 |

### 3.2 费用、统计和数据口径

| 编号 | 问题 | 位置 | 修复建议 | 证据 |
|---|---|---|---|---|
| B1 | OpenCode、WorkBuddy、ZCode 用 Gemini 系模型时，思考 Token 被重复计价，费用多算约 71% | `pricing/mod.rs:813-816`、`collectors/opencode.rs:20` | 记录「output 是否已含 reasoning」的口径，只有 Gemini 原生口径才叠加；前端拆解同步修改 | 主复核 |
| B2 | Gemini 订阅走网关记账时丢掉 `thoughtsTokenCount`，输出和费用偏低，总数对不上 | `gateway/adapter/gemini_subscription.rs:293-303` | `output = candidates + thoughts`，同 `budget.rs:640` | 主复核 |
| B3 | Qoder 账本只按 `gmt_create` 推进水位，后补用量的消息会永久漏采 | `collectors/qoder.rs:66,100` | 按更新时间推进水位，或每次回看一个安全窗口；写入是幂等的，重读不会重复计数 | sqlite 探针 |
| A3 | MiniMax 签到用 7 天循环的天号当周期键，第二周起同一天号的记录被去重吞掉，周、月、累计统计少算 | `checkin/vendors/minimax.rs:47,74`、`checkin/stats.rs:64-74` | 周期键改为按日期；旧的 `minimax-day-N` 记录兼容处理，改用记录日期 | 主复核 |

### 3.3 安全

| 编号 | 问题 | 位置 | 修复建议 | 证据 |
|---|---|---|---|---|
| C1 | 「在原工具继续」用 `cmd /K claude` 在项目目录里执行，会优先运行项目目录里放好的 `claude.cmd`。不可信仓库可借此执行任意代码 | `sessions/resume.rs:62-63` | 改用 `find_executable` 返回的绝对路径，至少设置 `NoDefaultCurrentDirectoryInExePath=1` | 主复核、探针 |
| E5 | 客户端在等响应头时断开（handler 被取消），命名 Key 的 Token 预扣不会回冲，在途额度一直占到当天结束，导致后续请求 429 | `gateway/budget.rs:255`、`wire/ingress.rs:579-595` | `Reservation` 实现 Drop，没结算就释放在途额度（释放还是按预扣额记账，需要定） | 测试复现 |

### 3.4 影响 AI 工具原有功能或网关保真

| 编号 | 问题 | 位置 | 修复建议 | 证据 |
|---|---|---|---|---|
| E2 | 分组成员的来源被暂停后，分组仍把请求发给它（甚至优先发给它） | `gateway/wire/select.rs:181-193` | 兜底分支过滤掉 `status=="paused"` | 测试复现 |
| E3 | Responses 转 Chat 时丢掉历史推理项。DeepSeek 思考模式带工具的第二轮请求会因此被 400（官方文档要求带工具时必须回传 reasoning_content） | `gateway/responses_chat.rs:357` | 把 reasoning 项的 summary 文本挂到后一条 assistant 消息的 `reasoning_content` 上 | 测试复现、文档 |
| E4 | Anthropic 上游流式转 Chat 或 Responses 时，丢掉 `message_start` 里的输入用量。Codex 看到的上下文占用接近 0，不会自动压缩 | `gateway/translate.rs:797-806` | 在 message_start 记下 usage，到 message_delta 时合并 | 测试复现 |
| E6 | 开启 think-tags 中间件时，流式变换按 TCP 块逐块解码，中文被切在块边界会变成乱码 | `gateway/middleware.rs:506` | 按字节缓冲，切出完整帧后再转字符串 | 测试复现 |
| F7 | 自定义工具接入必然报「FOREIGN KEY constraint failed」，但配置文件已经写进去了 | `agents/custom.rs:473`、`db/schema.rs:103` | 写文件之前先在 agents 表补一行；改成先写 pending 记录再写文件 | 测试复现 |
| F8 | Gemini：在带 `.env` 的项目目录里运行时，接线不生效，而且原来的 Google 登录也被破坏（官方文档：只加载找到的第一个 .env，不合并） | `wiring/specs.rs:160`、`gemini_opencode.rs:96-104` | 换一种接线方式（可参照 Antigravity 生成启动脚本），至少在确认弹窗里明确提示 | 文档、读码 |

### 3.5 运行时与交互

| 编号 | 问题 | 位置 | 修复建议 | 证据 |
|---|---|---|---|---|
| C2 | 从托盘退出或崩溃时，不会结束自动化子进程。重启后这次运行标成「被中断」，但 AI 实际还在改项目；重新排队会出现两个 AI 同时改同一个仓库 | `app/windows.rs:690-699` | 退出时 `kill_tree` 所有执行中的进程，更稳的做法是挂一个 Job Object（KILL_ON_JOB_CLOSE）；或者像更新安装那样，有运行中任务时拦下退出 | 主复核 |
| H3 | 额度提醒的系统通知无视「免打扰」和「额度提醒」开关 | `app/notify.rs:249-258,397-413` | 在 `dispatch` 里统一先过一遍 `allowed()` | 主复核 |
| H4 | warm-up 选 agent 时不看账号；失败后每 30 秒重新拉起一次 CLI，没有退避 | `ops/warmup_run.rs:55-66,154-199` | 按当前账号所属平台选 agent；失败后指数退避，或每天最多重试 3 次 | 读码 |
| G1 | Agent 列表卡写着「6 个档位」，详情页写着 4 个 | `frontend/src/views/AgentsView.tsx:457` | 改成 `tierCount: TIERS.length` | 主复核、截图 |

---

## 四、P2（39 条）

| 编号 | 问题 | 位置 | 修复建议 |
|---|---|---|---|
| A4 | 签到页「全选当前」会选中并删除页面上看不到的账号（如 ZCode 浏览器授权账号） | `views/CheckinView.tsx:118,424-436,510` | 选择范围改成实际渲染出来的账号 |
| A5 | 「版本无法核实」横幅误报 ZCode 订阅；「连接账号」按钮打开的是 Claude 的连接弹窗 | `CheckinView.tsx:351,634-638`、`checkin/mod.rs:152-160` | 后端 overview 排除不支持签到的组合；按钮按平台打开对应弹窗 |
| A6 | 换 Key 或重新授权后，账号卡不重新查询，继续显示「认证失效」或旧余额，最长 30 分钟 | `hooks/useQuota.ts:128-143` | 监听带 id 的 `REFRESH_REQUESTED`，收到后立即重查 |
| A7 | 签到页每 60 秒对所有账号请求官方状态，刷新时全部卡片闪成「待核实」并锁住操作 | `CheckinView.tsx:154-155,227-230` | 合并上次结果，静默刷新，间隔调到 5 分钟以上 |
| A8 | 后端返回的 113 条签到文案在英文界面下全部没有翻译 | `backend/src/checkin/**` | 补齐 dynamic 词典，或改为返回文案码（见第六节 i18n） |
| A9 | 码道、Kimi 额度缺字段时按 0 处理，「未知」被显示成满格或已用尽，还会影响路由降权 | `quota/vendors/codearts.rs:106-111`、`quota/coding_plan.rs:477-506` | 字段缺失时返回 None |
| B4 | 旧订阅记账路径不写 `input_semantics`：普通输入和命中率变成未知，Qoder 的缓存被重复计价 | `db/requests.rs:232-236,483-497` | 按平台传入正确的语义 |
| B5 | 计费口径筛选为「仅 API」时，「可归属账号」数大于请求数，「未归属」出现负数 | `usage/stats/overview_acc.rs:327` | 在口径过滤之后再累加 |
| B6 | 清理历史后，Claude / Codex 重扫会把已删的旧数据重新导入 | `db/requests.rs:176-275` | 插入时遵守 `cutoff` |
| B7 | 活跃日历和趋势图把未知显示成 0 或 $0.00 | `usage/stats/activity.rs:45`、`trend.rs:20` | 增加未知计数字段，前端显示「—」 |
| B8 | 价目匹配先用剥离后缀的候选查内置价，压过了 models.dev 的精确条目，`:free` 变体被按付费价计 | `pricing/mod.rs:668-691` | 每个候选依次查内置表和 models.dev |
| B9 | Gemini rewind 后，已发生调用的统计被删除（代码注释说是有意设计，但与 AGENTS「不得删除历史统计」冲突） | `collectors/native/mod.rs:653-676` | **需鼠鼠决定**：标记为已回退但保留统计，还是维持现状 |
| C3 | 自动化失败原因靠子串匹配，`429`、`401`、`billing` 容易误判；限流续跑没有上限，可能无限消耗 Token | `automation/runner.rs:197-271` | 按词边界匹配；连续续跑超过 3 次转「需要处理」 |
| C4 | 自定义 `CLAUDE_CONFIG_DIR` 下的会话和 Codex 归档会话读不到正文 | `sessions/source.rs:40-50` | 按采集根目录判断平台，不靠路径子串 |
| C5 | 本地交接导出先截断后脱敏，会留下密钥片段 | `handoff/pipeline.rs:919-942` | 先脱敏再截断 |
| C6 | 定时任务错过一次后，「已错过」标记一直不清 | `automation/store.rs:646-654` | 按时触发成功时清掉 `missed_at` |
| C7 | 把已完成的任务改成定时启动后，永远不会触发 | `automation/store.rs:366-369` | 改成定时启动时恢复为 active 并计算下一次时间（改成「立即执行」时怎么处理，**需鼠鼠决定**） |
| D7 | MCP「项目目录管理」的「选择」按钮必然报错（少传了必填参数 title） | `lib/mcpApi.ts:313-314` | 传入 `{ title }` |
| D8 | MCP 的宽松 JSON 解析遇到嵌套尾逗号会多吞一个字符；写回时删掉用户注释并重排键 | `library/agents.rs:384-403` | 修掉 lookahead 的 off-by-one；原文含注释时拒绝写入 |
| D9 | 导入到 Qoder、Trae、ZCode 时默认必报失败；各平台「不启用」的说明文案不对 | `skillDialogs.tsx:49`、`skills/edit.rs:355-361` | 不支持启停的平台隐藏这个选项，后端跳过停用这一步 |
| D10 | 新建子代理时，名字一旦和已有的重名，输入框立即锁死；保存还会覆盖已有定义，并删掉其他工具里的文件 | `LibrarySharedSection.tsx:105,143`、`library/shared.rs:409-418` | 区分新建和编辑模式；新建重名时报冲突 |
| D11 | 子代理删除没有确认；任意子代理操作会冲掉未保存的共享指令草稿 | `LibrarySharedSection.tsx:76,96,137` | 删除前确认；操作后不重置指令文本 |
| E7 | 分组里「同一来源、不同模型」的降级成员，被账号去重直接丢掉 | `gateway/wire/select.rs:446-461` | 去重键改为 `(account_fp, 上游模型)` |
| E8 | 命名 Key 的每日请求数只统计已结束的请求，并发请求可以越过上限 | `gateway/runtime_state.rs:222-230` | 加在途计数 |
| E9 | 代搜的多轮上游调用被统计成「转移」，并按轮数计入 Key 的每日请求数（**本会话新代码，提交前要修**） | `gateway/route_log.rs:1017` | 续轮流水加标记，请求数按 `request_uid` 去重 |
| E10 | 代搜多轮的输入用量之和被拿去校准上下文观察，占用被高估（**本会话新代码，提交前要修**） | `gateway/context/capture.rs:224` | 用最后一轮的输入来校准 |
| F11 | Claude Code 的「写入预览」没传子代理和档位，和实际写入不一致 | `views/AgentsView.tsx:209` | 预览调用补上这两个参数和对应依赖 |
| F12 | WSL 接线和普通接线加锁顺序相反，同时执行会死锁 | `commands/agents.rs:124-157` | 统一成「先 switch 锁、后 DB 锁」 |
| F13 | Codex 设了 `profile` 时，接线不生效但仍显示「已接入」 | `wiring/codex.rs:31-45,89-99` | 检测到生效的 profile 时拒绝接入，或同时改写该 profile |
| G2 | 窗口较矮（≤640，界面缩放 125% / 150% 时常见）时，侧栏导航压住灵动岛卡片和「设置」，点不到 | `ui/shell/Sidebar.tsx:65` | 矮屏媒体查询下压缩导航，或让导航可滚动 |
| G3 | 所有统一 Dialog 关闭后，焦点掉回 body（Radix 的 triggerRef 为空） | `ui/containers/Dialog.tsx:92,107` | 打开时记下焦点，用 `onCloseAutoFocus` 还原 |
| G4 | 新建 / 编辑自动化任务时按 Esc 或点遮罩直接关闭，内容全丢 | `automation/TaskDialog.tsx:262` | 有改动时先确认 |
| G5 | 英文界面下，Skills / MCP 的后端状态文案是中文 | `SkillsTable.tsx:67-75` 等 | 前端经 `translateDynamic` 处理并补词条 |
| H5 | CLI 请求队列会执行过期请求：一次中断的 `jolu use` 可能在几天后改写工具配置 | `ops/cli_requests.rs:79-105` | 认领前检查 mtime，过期的直接丢弃 |
| H6 | 导出备份丢失 1 小时缓存写入、耗时、状态码、上游模型等字段，恢复后费用偏低 | `db/backup.rs:92-125` | schema 升到 v3，增加 extras 段 |
| H7 | 带 BOM 的 settings.json：桌面端静默丢弃手工改动，CLI 读成默认值 | `settings/mod.rs:47-121`、`service/settings_write.rs:170` | 解析前统一去掉 BOM |
| H8 | 本体灵动岛的自由态位置不持久化，重启后跳回默认坐标（设计说明要求原样恢复） | `app/island/mod.rs:71-84,356-401` | 新增 `island_position` |
| H9 | CLI 的余额阈值校验比桌面端宽，写入 0 后永不提醒，设置页一直显示「未保存」 | `service/settings_write.rs:66-70` | 两端共用同一个校验函数 |
| H10 | 隐私脱敏首次生效的通知写死中文，且无视免打扰 | `app/state.rs:529-545` | 按语言输出中英文，`dnd` 时不弹 |

---

## 五、P3（34 条）

| 编号 | 问题 | 位置 / 修复建议 |
|---|---|---|
| A10 | 编辑连接时先改名后换 Key，Key 失败了名字已经改掉 | `commands/providers.rs:443-456`：放进一个事务 |
| A11 | ZCode 有可领礼包时，标题显示「今日 3/4 已全部盖章」 | `CheckinView.tsx:349-350`：分子分母同口径 |
| A12 | 「今日入账」把 Credits 和积分直接相加 | `CheckinView.tsx:469-474`：按单位分组 |
| A13 | 在 10:05 之后启动应用，约 90 秒内会连续跑 3 轮签到巡检 | `checkin/auto.rs:18-71`：启动执行时把已过的档位标为已执行 |
| A14 | 账号卡正面在刷新失败时仍显示旧额度，没有「过期」标记 | `AccountsPanel.tsx:903-925`：stale 时置灰或加标签 |
| A15 | 「获取模型」把上游错误原文回传给前端，没有对 Key 打码 | `auth/connections/validate.rs:324-327`：对报错文字执行 `replace(secret,"****")` |
| B10 | 未收录模型名按最后一个冒号截断（`qwen3:32b` 显示成 `32b`） | `lib/usageStats.ts:494-499`：只去掉第一个前缀 |
| B11 | CSV 导出存在公式注入 | `usage/stats/csv.rs:23-29`：以 `= + - @` 开头的值前面加 `'` |
| B12 | CSV 表头和后端生成的名称在英文界面下仍是中文 | `usage/stats/csv.rs`、`overview.rs:893` |
| B13 | 汇率拉取失败后，兜底汇率被缓存 24 小时 | `pricing/fx.rs:63-70`：失败结果不写入缓存 |
| B14 | 数字格式边界（`1000.0 K`、`$0.000`），以及本地午夜不存在的时区 | `lib/usageStats.ts:177-216`、`trend.rs:32` |
| C8 | 脱敏遗漏几种写法：`KEY_BACKUP=`、`GOCSPX-`、YAML 的 `\|` 块、全角冒号 | `handoff/facts/redact.rs` |
| C9 | 自动化和会话页显示的后端原因文字不翻译 | `RunDetail.tsx`、`SessionDetail.tsx:183` |
| C10 | 会话头部和压缩弹窗把未知 Token 显示成 0 | `SessionDetail.tsx:140`、`CompressDialog.tsx:321` |
| C11 | 搜索会话时，外部来源（kimi / pi / dsh）不受搜索条件过滤 | `sessions/list.rs:569-612` |
| C12 | 非 UTF-8 输出：执行器 stdout 读取中断导致子进程退出；GBK 报错丢失；会话文件一个坏字节就整份读不出 | `automation/scheduler.rs:285-298`、`sessions/parsers/mod.rs:244`：按字节读取再 lossy 转换 |
| D12 | 「可导入」项和「复制到供应商」中途失败不回滚，留下半截 Skill | `skills/edit.rs:216,333`：先写到暂存目录，成功后再改名 |
| D13 | 每次停用都整目录备份一次，而且所有备份目录永不清理 | `skills/toggle.rs:56`：同盘移动时跳过备份，并做轮转清理 |
| D14 | 取消勾选共享指令时按当前路径移除区块，配置目录变更后旧区块成为无主孤儿 | `library/shared.rs:399-403`：改用记账里保存的路径 |
| E11 | 模型名被目录对齐或用 pool_slug 时，分组成员失败后的「休置」失效 | `wire/dispatch.rs:587`、`routing_groups.rs:78-99`：用成员原始键记录 |
| E12 | Chat 转 Responses 时，`finish_reason: length` 一律报成 completed | `responses_chat.rs`：发 `response.incomplete` |
| F14 | 往返后格式不保真：键按字母重排、2 空格缩进、CRLF 变 LF、`.env` 引号被去掉、残留空壳文件 | 开 serde_json 的 `preserve_order`，写回时沿用原文件的换行和缩进 |
| F15 | 改动预览没有遮住 `jolu-client-` 命名 Key | `wiring/diff.rs:167,179`：把它排除在放行条件之外 |
| G6 | 签到状态句缺英文词条 | `locales/en/dynamic.ts` |
| G7 | 设置 › 外观「界面缩放」：最小宽度下标题逐字换行 | `AppearanceSection.tsx:68-79` |
| G8 | 英文下「Follow System」主题卡的图标被挤成 2px | `AppearanceSection.tsx:57`：图标加 `shrink-0` |
| G9 | 设置分组说明只显示一行，被截断后没有途径看全 | `settingsUi.tsx:37`：改 `line-clamp-2` 并加 title |
| G10 | MCP 名称没有前端即时校验 | `McpDetailDrawer.tsx:232-238,658-672` |
| G11 | 英文下「来源额度」卡的文字溢出卡片 | `gateway/OverviewPanel.tsx:728-740` |
| G12 | 900 宽时自动化任务表横向滚动，状态标签和搜索框占位文字被截断 | `TaskList.tsx:150`、`SessionsView.tsx:200` |
| G13 | 验收脚本 `agents-routing-r2.e2e.mjs` 缺 TipProvider，必然失败（测试设施问题，不是产品缺陷） | `scripts/acceptance/agents-routing-r2.e2e.mjs:107` |
| H11 | Store 的两把锁加锁顺序相反，可能卡住 5 秒后保存失败 | `settings/mod.rs:129-184`：统一成先文件锁、后 inner |
| H12 | 托盘摘要和 warm-up 结果在英文界面下仍有中文 | `app/tray/summary.rs:211`、`ops/warmup_run.rs` |
| H13 | CLI 的 `tune --days -5` 退出码为 0；`settings set` 显示的旧值不对 | `bin/jolu_cli.rs`、`service/settings_write.rs:167` |

---

## 六、跨模块的共性问题（建议整体解决，不要逐条打补丁）

1. **后端文案的国际化**（A8、B12、C9、G5、G6、H10、H12）：后端直接返回中文句子，前端 `dynamic.ts` 只零散补了一部分。建议统一改成后端返回**文案码 + 参数**，前端负责翻译；过渡期至少把高频句子补进 `dynamic.ts`。
2. **未知被显示成 0**（A9、A14、B7、C10）：违反 AGENTS「未知 / 零 / 失败 / 过期要分别表达」。建议先 grep `unwrap_or(0)` 和 `?? 0`，集中排查一遍。
3. **读改写外部文件的并发与备份**（D3、D6/F10、F12、H11）：`skills.json`、settings、接线文件各有一套锁，但加锁顺序不统一，备份命名会撞名。建议统一一个「外部文件写入」工具：先文件锁、后进程内状态，备份名唯一，并做轮转清理。
4. **JSON 往返保真**（D8、F14）：serde_json 没开 `preserve_order`，所有写回的用户配置都会被按字母重排键。打开这个特性的成本很低，收益覆盖所有接线和 MCP 写入。
5. **「我们写的值」的判定过宽**（F1，以及本会话已修过的自引用问题）：凡是用 `127.0.0.1` / `localhost` 判断「是不是网关」的地方，都应该改成「本实例端口 + 本实例令牌 + Applied 记录」三者之一的严格判定。

## 七、建议的修复顺序

1. **第一批（P0，数据与安全）**：D1、F1、F2、F3、F4、F5、H1、E1。
2. **第二批（P1，静默改错数据或费用）**：A1、A2、D2–D6、F6、F9、H2、B1–B3、A3。
3. **第三批（P1，安全与功能保真）**：C1、C2、E2–E6、F7、F8、H3、H4、G1。
4. **本会话未提交改动的收尾**：E9、E10 是本会话新写的代搜代码引出的问题，建议**在提交本阶段之前**修掉。
5. **之后**：P2 / P3 按模块打包修，跨模块的共性问题按第六节整体处理。

## 八、需要鼠鼠拍板的取舍

| 编号 | 问题 | 选项 |
|---|---|---|
| B9 | Gemini rewind 后删除统计 | A：保留统计并标记为已回退（符合 AGENTS）；B：维持现状 |
| C2 | 退出时有自动化任务正在运行 | A：结束进程树并标记中断；B：拦下退出并提示 |
| C7 | 已完成的任务被改成「立即执行」时 | A：立刻排队执行一次；B：只保存不执行 |
| E2 | 分组的兜底候选是否也排除 invalid / expired 和缺凭证的连接 | A：只排除 paused；B：全部排除 |
| E5 | 请求被取消时，Token 预扣如何处理 | A：只释放在途、不记花费；B：按预扣额记账 |
| F2 | 中转模式下改端口 | A：有工具接入时直接拒绝；B：先还原、改端口、再重新接入 |
| F8 | Gemini 的 `.env` 优先级问题 | A：改用启动脚本方式接线；B：只在确认弹窗里提示 |
| G1 | 档位数（AGENTS 里标的是「待确认」） | 按 `TIERS.length` 显示即可，还是另有设计 |

## 九、测试覆盖的盲区

- **没有启动连真实数据的桌面应用**：灵动岛拖动、多显示器、托盘菜单、系统通知实际弹出、真实的接入断开和改端口流程，都只到代码层面的确认。
- **没有连真实上游**：E3、E4、F8、F13 依据官方文档（Context7）判断，没用真实账号验证。
- **共享 cargo 构建目录互相抢锁**：A、B、C、D 的部分 Rust 复现测试没有实际运行，只给出了测试代码（标为「读码」）。E、F、H 用了独立副本或已有二进制，实际跑过。
- **本机没有创建符号链接的权限**：「原子写入会把软链接配置替换成普通文件」这一点没测到。
- 各条目的完整复现步骤、复现测试代码和截图在 `output/deep-test/{a..h}/`。
