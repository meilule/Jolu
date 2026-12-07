# Antigravity（agy）额度查询接入方案

> 状态：方案定稿，代码未动。日期：2026-12-05（2026-12-06 按 magpie 参照重写）。
> 本文件是 Jolu 仓库内的实施计划，不夹带任何真实凭据。

## 1. 结论

**不自己调 Google 的额度接口，改为驱动 agy 自己的 `usage` 子命令并解析它的 JSON。**

- 命令行：`agy usage --output-format json`（agy ≥ 1.5.22 的官方子命令）
- 本机实测：agy 1.5.25，耗时 7.37 秒，退出码 0，输出 2106 字节，真实额度
- 零凭据处理：不读凭据管理器、不扫二进制、不碰 client_secret、不发任何我们自己拼的 HTTP 请求
- token 续期交给 agy：过期的 token 由 agy 自己续，Jolu 不需要承担这个责任
- 反代（模型接线）**已经做完**，本次不动：`backend/src/gateway/wiring/antigravity.rs`（348 行）

这条路线照搬 magpie `magpie-community/plugins` 的 `packages/agy-cli`。其 `usage.mjs` 的注释把立场写得很清楚：

> Only agy asks Google for the quota: its own /usage, so every request Google sees is one agy makes itself.
> （只有 agy 自己去问 Google 额度：走它自己的 /usage，这样 Google 看到的每个请求都是 agy 自己发的。）

## 2. 为什么不自己调接口（记录被否掉的路线）

前一版方案打算「读本机凭证 → 直接 POST `retrieveUserQuotaSummary`」。实测能跑通（约 300ms），但有三个代价：

| 代价 | 事实 |
|---|---|
| token 只有 1 小时 | 凭据里 `expires_in = 3599`。agy 停超过一小时就必然 401，需要用户手动开一次 agy |
| 自续期要刮密钥 | `agy.exe`（268MB）内 `GOCSPX-` 的偏移是 86930796，且必须**按 35 字符精确截断**（`GOCSPX-` + 28）才有效。多读相邻字节就 `invalid_client`。agy 每次升级都可能让偏移失效 |
| 与 magpie 重复 | 同一件事写两遍，两边都要跟着 Google/agy 的变更维护 |

结论：这条路只在「快」上有优势，稳定性与可维护性都更差。放弃。**若将来确实嫌 7 秒慢，再把它作为可选快路径加回来，失败时回退到 spawn。**

## 3. 已实测的事实（本机真实执行，非推断）

### 3.1 命令与耗时

```
agy 1.5.25  ·  C:\Users\Administrator\AppData\Local\agy\bin\agy.exe
agy usage --output-format json   →  exit 0, 7.37s, 2106 bytes
```

`agy usage --help` 证实子命令存在，且 `--json` 是 `--output-format json` 的简写。

### 3.2 真实输出（原样，仅格式化）

```json
{
  "status": "SUCCESS",
  "command": {
    "name": "usage",
    "data": {
      "description": "Within each group, models share a weekly limit and a 5-hour limit...",
      "groups": [
        {
          "name": "Gemini Models",
          "description": "Models within this group: Gemini 4 Neon, Gemini 4 Carbon, ...",
          "buckets": [
            { "id": "gemini-weekly", "name": "Weekly Limit Remaining", "window": "weekly",
              "remaining_fraction": 0.08696252107620239, "reset_time": "2026-12-08T06:04:44Z" },
            { "id": "gemini-5h", "name": "Five Hour Limit Remaining", "window": "5h",
              "remaining_fraction": 0.9447898864746094, "reset_time": "2026-12-05T20:04:44Z" }
          ]
        },
        {
          "name": "Claude and GPT models",
          "description": "Models within this group: Claude Opus 5.5, Claude Sonnet 5.5",
          "buckets": [
            { "id": "3p-weekly", "name": "Weekly Limit Remaining", "window": "weekly",
              "remaining_fraction": 0.494951456785202, "reset_time": "2026-12-11T08:28:28Z" },
            { "id": "3p-5h", "name": "Five Hour Limit Remaining", "window": "5h",
              "remaining_fraction": 1, "reset_time": "1970-01-01T00:00:00Z" }
          ]
        }
      ]
    }
  }
}
```

字段要点（写解析时必须逐条照顾）：

- 桶标识字段是 **`id`**，magpie 解析时同时认 `bucketId` / `bucket_id`，我们照做以便兼容不同版本
- `remaining_fraction` 与 `reset_time` 都是 **snake_case**；同一份数据里 camelCase 也可能出现，两种都认
- **`reset_time = 1970-01-01T00:00:00Z` 表示没有重置时间**（未使用的窗口），必须当成 `None`，不能显示成 1970 年
- 分组名带后缀与连词：`"Gemini Models"` / `"Claude and GPT models"`。magpie 去掉 ` models` 后缀并把 ` and ` 换成 ` & `，得到 `Gemini` / `Claude & GPT`
- 同一分组内的桶共享额度；跨分组独立

### 3.3 环境前提（决定边界情况）

- **`~/.gemini/config/config.json` 里的 `gateway` 决定 agy 读不读 Google 额度。**`{"gateway":{"enabled":true}}` 打开时，agy 会通过网关列出网关的模型，`/usage` 返回 `{"groups": []}`，**读不到 Google 额度**。本机该文件没有 `gateway` 键，所以读的是 Google 自己的额度（与实测成功一致）。Jolu 目前的接线（`settings.json` + `jolu-agy.cmd` 环境变量）**不写这个 gateway**，因此不冲突
- Windows 上凭据在凭据管理器 target `gemini:antigravity`；无 keyring 的平台用文件 `~/.gemini/antigravity-cli/antigravity-oauth-token`。本机该文件不存在
- 本机会话目录只有 2 个条目 / 1MB。magpie 文档提到 agy 每次启动会扫全部会话（1,819 个会话、1GB 时 CPU 明显偏高），本机不存在这个问题，但别的用户可能遇到

### 3.4 agy 的失败输出（解析时要分类）

magpie 用正则判类，我们照搬这几类（大小写不敏感）：

| 特征 | 含义 | 我们映射到 |
|---|---|---|
| `valid license of this product` 或 `(#3501)` | 该账号没有该产品许可 | `Forbidden` |
| 账号被禁用 | 账号停用 | `Forbidden` |
| `eligibility check failed` / `not eligible` / `unsupported (country\|region)` / `does not support google tos` | 不合资格或地区不支持 | `Forbidden` |
| `needs authentication` / 认证相关 | 登录失效 | `Unauthorized` |
| 网络错误字样（timeout / connection / proxy 等） | 网络问题 | `Failed`（文案指向网络/代理） |
| `groups` 为空或无 `enabled` 且有数值的桶 | 额度不可用（含网关打开的情况） | `Failed`（文案说明可能走了网关） |

## 4. 架构落点

沿用现有链路，不改结构：

```
connection_quota(connection_id)
  └─ quota::registry::route
       └─ platforms::uses_native_quota("antigravity", "auth")   ← 已为 true，无需改
            └─ QuotaRoute::LocalLogin
                 └─ quota::registry::local_login("antigravity")  ← 本次新增一行
                      └─ antigravity_quota::local_quota()        ← 本次新增
                           └─ spawn agy usage --output-format json
```

`platforms::native()` 已经包含 antigravity（`platforms.rs:29` 只排除 claude / codex / custom / mimo / minimax），所以现在唯一的缺口就是 `local_login` 返回 `None`，界面显示「暂未接入」。

**现成设施，直接复用，不重写：**

| 需要 | 用哪个 |
|---|---|
| 找 agy 可执行文件 | `crate::agents::discovery::find_bin("agy", &home)`（带目录戳缓存） |
| 判断是否装了 agy | `crate::agents::discovery` 的 `dir_antigravity` / `Spec { bin: "agy" }` |
| 配置根目录列表 | `crate::antigravity_usage::discover_roots(home)` |
| 子进程超时后杀整棵树 | `crate::infra::proc::wait_or_kill_tree(&mut child, timeout, poll)` |
| 取消时杀整棵树 | `crate::infra::proc::kill_child_tree(&mut child)` |

## 5. 逐文件改动

### 5.1 新增 `backend/src/quota/vendors/antigravity.rs`

职责只有三件：找 agy、跑命令、解析 JSON。签名对齐现有约定：

```rust
pub(crate) fn local_quota() -> QuotaState
```

要点：

- **超时 45 秒**（magpie 的 `DEFAULT_TIMEOUT_MS` 就是 45s，上限 120s）。实测 7.4s，留足余量
- **输出上限 1MB**，读满即截断并判失败，避免异常输出撑爆内存
- 只读 stdout，stderr 仅用于失败时的分类判断
- 用 `wait_or_kill_tree` 等结束，超时返回 `Failed`（文案：agy 响应超时）
- **不做并发合并**：magpie 用 `usageTurn` 把多次读串行化，避免同时拉起多个 400MB 的 agy。我们在 `QuotaState` 层加一把 `OnceLock<Mutex<()>>` 或复用现有额度缓存的节流，最简单的做法是让调用方（额度刷新）不并发触发；实现时在模块内加一个进程内互斥即可
- **解析函数独立且纯函数**：`parse_usage_report(&str) -> Result<QuotaState, UsageError>`，不碰进程，便于用真实样本写单测

窗口输出（照 `trae.rs:278` 的 `{title} · {name}` 约定，分组编进 `window_name` 与 `key`，因为 `QuotaWindow` 没有 group 字段）：

| key | window_name | used_percent |
|---|---|---|
| `antigravity:gemini-weekly` | `Gemini · 每周` | 91.3 |
| `antigravity:gemini-5h` | `Gemini · 5 小时` | 5.5 |
| `antigravity:3p-weekly` | `Claude & GPT · 每周` | 50.5 |
| `antigravity:3p-5h` | `Claude & GPT · 5 小时` | 0.0 |

`used_percent = (1 - remaining_fraction) * 100`，保留一位小数。`resets_at` 原样透传 ISO 字符串；`1970-01-01T00:00:00Z` 与缺失一律 `None`。`window` 到中文的映射：`5h` → `5 小时`，`weekly` → `每周`，其他取 `displayName` 原文。

**不编造账号身份**：`/usage` 不返回账号或套餐信息（magpie 注释明确写了这一点），所以 `plan` / `email` 字段留空，界面显示「Antigravity 账号（未提供）」。

### 5.2 `backend/src/quota/vendors/mod.rs`

加一行：

```rust
pub(crate) mod antigravity;
```

（该文件是 `pub(crate) mod croli; gemini; grok; mimo; minimax; ollama; qoder; trae; workbuddy; zcode;` 的混排，按字母序插入即可。）

### 5.3 `backend/src/lib.rs:88` 附近

按现有 `pub(crate) use quota::vendors::{...}` 的形式加：

```rust
pub(crate) use quota::vendors::antigravity as antigravity_quota;
```

### 5.4 `backend/src/quota/registry.rs:67`

```rust
"antigravity" => Some(crate::antigravity_quota::local_quota),
```

**注意**：同文件的一致性测试 `every_catalog_platform_with_subscription_quota_has_an_auth_route` 只检查「同时有 `subscription_quota` 和 `auth_connection`」的平台，所以只加 `subscription_quota` 不会触发它失败。这是有意的（见 5.7）。

### 5.5 `backend/src/auth/agent_configs.rs`

新增 `antigravity_active(home)`，用于「本机凭证」列表与一键收录：

- **只判存在，不取 token**：Windows 查凭据管理器是否存在 target `gemini:antigravity`；其他平台查文件 `~/.gemini/antigravity-cli/antigravity-oauth-token` 是否存在
- 同时要求 `find_bin("agy", home)` 找得到（没装 agy 就算有凭据也读不到额度）
- 指纹 `material`：优先用凭据里的 `refresh_token`（只做 Sha256 取前 8 字节，`oauth_fingerprint_token` 现有实现），读不到时退回「agy 路径 + 文件大小 + mtime」。两种都能保证同一台机器同一次登录指纹稳定
- 返回 `LocalConnection`：平台 `antigravity`，名称 `Antigravity`，账号显示「未提供」

> 待确认：`LocalConnection` 里账号字段的展示文案（见第 8 节）。

### 5.6 `backend/src/auth/local_enroll.rs:165`

新增一行：

```rust
"antigravity" => ("monitor:native:antigravity:cli", "Antigravity", "Google 登录", None),
```

与 gemini 的 `monitor:native:gemini:cli` 保持同一形状。

### 5.7 `frontend/src/lib/platformCatalog.json`（antigravity 条目，第 155–164 行）

- `capabilities` 增加 `subscription_quota`
- 改写 `limitation`：去掉「不读取凭证」的表述，改成「额度由本机 agy 的 `usage` 子命令读取，不直接访问 Google 接口」
- **不加 `auth_connection`**：加了会让供应商页给 Antigravity 冒出「添加账号」入口，而它只能靠本机 agy 登录，走不通

### 5.8 不需要改

- `platforms.rs`：`native("antigravity")` 已为 true，`CATALOG.len() == 19` 不变
- `quota/mod.rs`、`quota/registry.rs` 的 `route()`：链路已通
- `gateway/wiring/antigravity.rs`：反代已完成，本次不动
- 前端额度卡片渲染：`QuotaWindow` 结构不变，多窗口自然并列显示

## 6. QuotaState 映射

| agy 情况 | 状态 | 界面文案方向 |
|---|---|---|
| 退出码 0 且 `status == "SUCCESS"` 且有可用桶 | `Ready` | 四个窗口 |
| 退出码 0 但 `groups` 空 / 无 enabled 且带数值的桶 | `Failed` | 额度不可用；可能被 Antigravity 的网关接管 |
| 认证类失败 | `Unauthorized` | 登录已失效，打开一次 agy 重新登录 |
| 许可 / 停用 / 不合资格 / 地区不支持 | `Forbidden` | 该账号不具备 Antigravity 额度 |
| 超时 | `Failed` | agy 响应超时 |
| 网络类失败 | `Failed` | 检查网络或代理 |
| 找不到 agy | `Failed` | 未检测到 agy，无法读取额度 |

**401 类必须映射 `Unauthorized`、不得映射 `Failed`**：前者告诉用户「打开 agy 登录一下」，后者会被理解成接口坏了。

## 7. 验证

1. `cargo test --manifest-path backend/Cargo.toml`：新增纯解析单测，用第 3.2 节的真实样本
2. 单测覆盖：`1970` 重置时间 → `None`；`id` / `bucketId` / `bucket_id` 三种标识；`groups` 为空 → 错误；`status != SUCCESS` → 错误；分组名归一（`Claude and GPT models` → `Claude & GPT`）
3. `cargo clippy` 与 `scripts/dev/check-backend-architecture.mjs`：新模块行数与分层要过门禁
4. 真机：`connection_quota` 对 `monitor:native:antigravity:cli` 返回四个窗口，数字与 `agy usage` 原生命令一致
5. 负向真机：临时改坏凭据或断网，确认落到 `Unauthorized` / `Failed` 而不是 `Ready`
6. 预览验收脚本（`scripts/acceptance/`）按现有习惯加一条只读检查

## 8. 风险与待确认

| 项 | 说明 |
|---|---|
| 7.4 秒延迟 | 额度卡片刷新会等这么久。建议加缓存（与现有额度缓存一致），本次不引入快路径 |
| agy 升级 | 子命令或字段名可能变。解析必须宽松（两种命名都认）且失败可读，不能 panic（发布版 `panic = "abort"`） |
| Windows 上 spawn 400MB 进程 | 并发读会互相拖慢，需进程内串行 |
| 网关被打开 | 用户自己开了 Antigravity App 的 gateway 时读不到额度。本次只在文案里说明，不引入 magpie 那套「镜像目录」（junctions + 去 gateway 的 config.json），成本明显不值 |
| 账号身份缺失 | `/usage` 不给邮箱与套餐，界面只能显示「未提供」。待确认是否可接受 |
| `LocalConnection` 账号文案 | 待确认统一措辞（我倾向「未提供」而不是猜一个邮箱） |
| 许可与地区拒绝的真实样本 | 本机账号正常，这几类只有 magpie 的代码依据，没有真实输出。实现时按宽松匹配写，并标注未验证 |

## 9. 建议的实施顺序

1. `vendors/antigravity.rs` 的纯解析 + 单测（不碰进程，先把数据层做对）
2. 接上 spawn 与超时杀树，单测用假的 agy 可执行文件（写一个 echo JSON 的脚本），不依赖真实 agy
3. `mod.rs` / `lib.rs` / `registry.rs` 三处登记，跑后端测试与架构门禁
4. `agent_configs` 与 `local_enroll` 的收录路径
5. `platformCatalog.json` 能力与文案
6. 真机验收 + 负向验收
7. 归属声明：代码参照 magpie `packages/agy-cli`（MIT），在 `docs/licenses/` 补一条出处与许可
