# macOS 订阅连接修复与「复制授权链接」设计

日期：2026-12-07　状态：鼠鼠已确认方案与布局，开始实施

## 1. 目的

mac 用户反馈新建订阅连接时「读取本地登录信息」和「浏览器授权」都没反应。排查发现这两条链路大量只按 Windows 实现。本次让所有已支持订阅连接的供应商在 macOS 上走通这两条链路，并给浏览器授权加一个「复制授权链接」，在系统浏览器没有自动弹出时作为备用办法。

- 目标：mac 上能读取本地登录、能完成浏览器授权并保存；浏览器没弹出时，用户能复制链接自己打开。
- 不做：切换原工具当前登录（`cli_apply` 写回凭证）、Agent 接线、会话 / 用量采集在 mac 上的问题。这些不属于「新建订阅连接」，另行处理。
- 不能接受：为了能在 mac 上运行而放宽身份校验、域名白名单或凭证隔离；悄悄回退到示例数据。

## 2. 约束

- 开发机只有 Windows，没有 Mac。mac 专属分支只能做到：纯逻辑写成跨平台函数，在 Windows 上做单测；`#[cfg(target_os = "macos")]` 部分用 `aarch64-apple-darwin` 目标做类型检查。真机效果由 mac 用户验收。
- 不新增依赖：随机数用 `getrandom`，P-256 用 `ring`，PBKDF2 用 `ring::pbkdf2`，AES-CBC 用现有的 `aes` / `cbc`。
- 读 macOS 钥匙串一律调用系统自带的 `/usr/bin/security`（鼠鼠已定），不引入 security-framework。首次读取其他应用的条目时，系统会弹窗询问「security 想要使用钥匙串中的机密信息」，用户点「允许」或「始终允许」。只读元数据（`dump-keychain` 不带 `-d`）不会弹窗。
- 凭证加密存储：已于 2026-12-07 改为数据目录下 0600 主密钥 + AES-256-GCM（`auth/local_key.rs`），本次沿用。

## 3. 复制授权链接（鼠鼠已确认做法 A 与布局）

### 3.1 界面（设计稿没有这个状态，标「待确认」）

```
等待中（待确认）
┌──────────────────────────────────────────────────┐
│ ◌  等待浏览器授权与额度验证                          │
│    请在系统默认浏览器完成官方登录，验证成功后会自动返回。 │
│    浏览器没有弹出？ [⧉ 复制授权链接]                    │
└──────────────────────────────────────────────────┘
点击后 2 秒内按钮显示 [✓ 已复制]，右上角提示：
已复制，粘贴到浏览器地址栏打开；完成后这里会自动继续
```

- 后端一拿到链接就显示按钮，不做延时出现；链接还没拿到时不显示。
- 样式是低强调的文字按钮（`Button kind="ghost" size="sm"`），不和两个主按钮抢位置。
- 自动打开浏览器失败时不再判授权失败，而是继续等待，提示改为「没能自动打开浏览器，请复制授权链接到浏览器打开」。
- 授权结束（成功、失败、取消、10 分钟超时）后按钮随等待卡片消失。
- 复制失败时提示「复制失败，请重试」。

### 3.2 数据流

- 后端 `browser::Status` 新增 `login_url: Option<String>`，只在 `waiting` 状态下返回。
- 直接拿得到链接的六家（WorkBuddy、Qoder、Trae、Grok、ZCode、Croli）：`PendingLogin::begin` 之后立即写入状态。
- 命令行授权的四家（Claude、Codex、Gemini、OpenCode 走 Codex）：把官方 CLI 的 stdout / stderr 改为管道，后台线程持续读完（避免管道写满卡住子进程），逐行提取第一个符合该平台白名单的 `https://` 链接；轮询时如果拿到了就写入状态，拿不到就一直不显示按钮，授权照常进行。
- 链接校验：必须是 https、长度不超过 8KB、不含控制字符、主机在该平台白名单内（claude.ai / claude.com / console.anthropic.com；auth.openai.com；accounts.google.com）。
- 链接只含一次性的授权参数（state、PKCE challenge），不含凭证；Codex 的回调地址是 `localhost:1455`，所以复制后必须在同一台电脑上打开，这点与备用场景一致。

## 4. macOS 各供应商改动

| 供应商 | 读取本地登录 | 浏览器授权 |
|---|---|---|
| WorkBuddy | 已于 2026-12-07 完成 | 已完成 |
| Trae | `~/Library/Application Support/Trae`、`Trae CN`（storage.json 的加解密与平台无关）；签到的硬件 UUID 改用 `ioreg -rd1 -c IOPlatformExpertDevice` 的 `IOPlatformUUID`（未经真机核对 Trae mac 客户端是否用同一个值，标「待验证」） | 随机数改用 `getrandom`；设备公钥改用 `ring` 生成临时 P-256 密钥对，只导出公钥（与 Windows 版同样不落盘） |
| ZCode | 新版登录的 AES 密钥从钥匙串读：service `ZCode Credential Encryption`，account 为 credentials.json 绝对路径的 sha256 hex（keyring-rs 在 Windows 拼成 `account.service`，在 mac 分开存）；`ZCode.app` 版本探测按需补 | 随机数改用 `getrandom` |
| Qoder | `~/Library/Application Support/<目录>/auth.v1.dat`；mac 上 Electron safeStorage 为 `v10` + AES-128-CBC，密钥为 PBKDF2-HMAC-SHA1(钥匙串口令, "saltysalt", 1003, 16)，IV 为 16 个空格；钥匙串条目名 `<应用名> Safe Storage`，应用名未经核实，先读 `dump-keychain` 元数据找含 Qoder 的 Safe Storage 条目，再按名读取 | 上次已修好，不改 |
| Croli | 增加 `~/Library/Application Support/croli|Croli/auth.json` 候选 | 上次已修好 |
| Claude Code | 先读 `.credentials.json`（钥匙串写入失败时的官方回退位置）；没有文件且未设 `CLAUDE_CONFIG_DIR` 时读钥匙串 `Claude Code-credentials`；设了自定义目录的情况条目名带未公开后缀，如实报「暂不支持」 | 命令行查找不再只认 `.exe`，改用 Agent 探测的 `find_bin`；mac 上把 Homebrew 目录（`/opt/homebrew/bin`、`/usr/local/bin`）加入兜底；子进程 PATH 前置 node 与工具所在目录；凭证在钥匙串里时，启动前后对比 `Claude Code-credentials*` 条目元数据找出新条目，读出后删除这条临时条目 |
| Codex / OpenCode | 本来就读 `~/.codex/auth.json`，不改 | 查找同 Claude；npm 安装时优先用 `vendor/<triple>/` 下的原生二进制（避免 Node 包装进程被结束后留下孤儿登录进程），找不到才用包装脚本 |
| Gemini | 不改 | `node` 查找改用 `find_bin`，补 PATH |

钥匙串调用集中到一个新模块 `infra/keychain.rs`：`read_password(service, account)`、`list_services(prefix)`（解析 `dump-keychain` 的 `"svce"<blob>=` 行，只读元数据）、`delete(service, account)`。非 mac 平台全部返回「不支持」。解析函数跨平台编译，在 Windows 上用样例文本做单测。

## 5. 验证

- Windows：相关单测、`cargo test` 全量、前端类型检查与纯逻辑测试、前后端架构门禁。
- macOS：`aarch64-apple-darwin` 类型检查（C 依赖用占位编译器跳过）。
- 真机：发 mac 包给用户，按供应商逐一试「读取本地登录」「浏览器授权」「复制授权链接」。本次无法替代这一步，交付时列出待验证清单。

## 6. 留给实施时决定的细节

- 各 CLI 在管道输出（非终端）时是否打印授权链接，以实际输出为准；打印不了就不显示按钮。
- Qoder / ZCode / Claude 钥匙串条目若读取时用户点了「拒绝」，提示用户在钥匙串弹窗点「允许」或改用浏览器授权。
