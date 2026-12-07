# macOS 订阅连接修复与「复制授权链接」实施计划

> 执行方式：主智能体按任务顺序自己实现（见记忆「开发方式」），每个任务完成即跑该任务的测试，全部完成后统一做全量验证。

**目标：** 所有已支持订阅连接的供应商在 macOS 上能「读取本地登录」和「浏览器授权」；浏览器授权等待时提供「复制授权链接」。

**架构：** 钥匙串读取集中在 `infra/keychain.rs`（调用 `/usr/bin/security`）；各供应商只补 mac 分支，纯逻辑写成跨平台函数以便在 Windows 单测；授权链接经 `browser::Status.login_url` 交给前端。

**技术栈：** Rust（getrandom / ring / aes / cbc / aes-gcm，均为现有依赖）、React 19 + TypeScript。

**设计：** [docs/specs/2026-12-07-mac-auth-and-copy-link.md](../specs/2026-12-07-mac-auth-and-copy-link.md)

## 全局约束

- 不新增依赖；钥匙串只经 `/usr/bin/security`（绝对路径，不靠 PATH）。
- 凭证、令牌、钥匙串口令不进日志、前端或错误信息；错误信息只说原因类别。
- mac 专属代码放在 `#[cfg(target_os = "macos")]`，可测的解析 / 加解密写成跨平台函数。
- 生产代码单文件 ≤ 1000 行、单函数 ≤ 180 行（`check-backend-architecture.mjs`）。
- 新界面只用 `jn-*` 令牌、图标走 `@/icons`；设计稿没有的状态在代码注释与文档标「待确认」。

## 重点检查

1. 钥匙串里同名前缀条目有多个（例如用户自己也设过 `CLAUDE_CONFIG_DIR`）：只能取本次授权前不存在的那条，绝不删除授权前就有的条目。
2. 官方 CLI 输出大量内容或从不输出：读取线程必须一直读到 EOF，子进程不能因为管道写满卡住；拿不到链接时不显示按钮。
3. 输出里混入非官方域名的链接（如文档链接、代理地址）：只接受平台白名单主机的 https 链接。
4. 用户在钥匙串弹窗点了「拒绝」：`security` 返回非零，提示改用浏览器授权或在弹窗点允许，不能报成「未登录」以外的误导信息。
5. 自动打开浏览器失败：授权继续等待且显示复制按钮，不再直接失败。

---

### 任务 1：钥匙串模块 `infra/keychain.rs`

**文件：** 新建 `backend/src/infra/keychain.rs`；修改 `backend/src/infra/mod.rs`、`backend/src/lib.rs`（`pub(crate) use infra::keychain`）。

**接口（后续任务使用）：**
- `pub(crate) fn read_password(service: &str, account: Option<&str>) -> Result<Vec<u8>, KeychainError>`：`security find-generic-password -s <service> [-a <account>] -w`，去掉结尾换行；输出是十六进制（`security` 对非可打印口令的输出方式）时按十六进制解码。
- `pub(crate) fn list_services(prefix: &str) -> Result<Vec<(String, Option<String>)>, KeychainError>`：`security dump-keychain`（不带 `-d`），返回 (service, account)。
- `pub(crate) fn delete(service: &str, account: Option<&str>) -> Result<(), KeychainError>`。
- `pub(crate) enum KeychainError { Unsupported, NotFound, Denied, Failed }`；退出码 44 → NotFound，其余非零 → Denied（含用户点拒绝、128 取消）。
- 跨平台纯函数：`parse_dump(text: &str, prefix: &str) -> Vec<(String, Option<String>)>`、`decode_password_output(stdout: &[u8]) -> Vec<u8>`。

- [x] 测试 `parse_dump_reads_generic_password_service_and_account`：样例含 `class: "genp"`、`"svce"<blob>="Claude Code-credentials-1a2b3c4d"`、`"acct"<blob>="alice"`，以及 `class: "inet"` 条目和 `"svce"<blob>=<NULL>`；断言只返回 genp 且前缀匹配的项。
- [x] 测试 `password_output_strips_newline_and_decodes_hex`：`b"abc\n"` → `b"abc"`；`b"c3a9\n"` → `[0xc3, 0xa9]`；`b"hello1\n"` → `b"hello1"`；`b"4142\n"`（解码为可打印的 `AB`）→ 原样 `b"4142"`。规则：`security -w` 对含不可打印字节的口令输出纯十六进制串（无 `0x`），所以仅当整串为偶数长度十六进制、且解码后含非可打印 ASCII 字节时才解码，否则原样返回。
- [x] 实现；子进程限时 10 秒，stdout 上限 1 MiB，stderr 丢弃。
- [x] 运行 `cargo test --lib -- infra::keychain`，全部通过。

### 任务 2：Trae / ZCode 浏览器授权的随机数与设备公钥

**文件：** `backend/src/auth/browser/trae.rs`、`backend/src/auth/browser/zcode.rs`。

- [x] 测试 `ring_device_public_key_is_p256_spki_pem`（跨平台测试 `ring_public_key_pem()`）：PEM 以 `-----BEGIN PUBLIC KEY-----` 开头，base64 解码后 91 字节，前 27 字节与 Windows 版 DER 前缀相同，第 27 字节为 `0x04`。
- [x] 非 Windows：`random` 与 `poll_token` 改用 `getrandom`；`device_public_key` 调用 `ring_public_key_pem()`（`EcdsaKeyPair::generate_pkcs8` → `public_key()` 65 字节未压缩点 → 拼 DER → 每 64 字符换行的 PEM），私钥只留在内存。
- [x] 运行 `cargo test --lib -- browser::trae browser::zcode`。

### 任务 3：Trae 本地登录与签到

**文件：** `backend/src/quota/vendors/trae.rs`、`backend/src/checkin/vendors/trae.rs`。

**接口：** `pub(crate) fn trae_user_root(variant: &str) -> Option<PathBuf>`（放 `quota/vendors/trae.rs`）：Windows `%APPDATA%\<variant>`；mac `~/Library/Application Support/<variant>`；其他 `~/.config/<variant>`。签到的 `native_root` 改为调用它。

- [x] 测试 `ioreg_platform_uuid_is_parsed`：样例行 `    "IOPlatformUUID" = "12345678-1234-1234-1234-123456789ABC"` → 该 UUID；缺失 → None。
- [x] mac 的 `hardware_uuid`：`/usr/sbin/ioreg -rd1 -c IOPlatformExpertDevice`，用上面的解析函数，再走现有 `valid_uuid`。
- [x] 运行 `cargo test --lib -- trae`。

### 任务 4：ZCode 本地登录密钥（mac）

**文件：** `backend/src/quota/vendors/zcode.rs`。

- [x] mac 的 `os_credential_key`：`keychain::read_password("ZCode Credential Encryption", Some(<sha256 hex of path_display(credentials.json)>))` → 现有 `decode_key_blob`。去掉 `OS_KEY_SERVICE` / `decode_key_blob` / `hex_of` / `path_display` 在 mac 上的 dead_code 告警。
- [x] 运行 `cargo test --lib -- zcode`。

### 任务 5：Qoder 本地登录（mac）

**文件：** `backend/src/auth/qoder_desktop.rs`（行数接近上限时拆出 `auth/qoder_mac.rs`）。

**接口：** 跨平台纯函数 `pub(crate) fn decrypt_safe_storage_v10_cbc(encrypted: &[u8], password: &[u8]) -> Result<Vec<u8>, ()>`：去掉 `v10` 前缀，PBKDF2-HMAC-SHA1(password, `saltysalt`, 1003) 得 16 字节密钥，IV 为 16 个 `0x20`，AES-128-CBC + PKCS7。

- [x] 测试 `safe_storage_v10_cbc_round_trip`：测试里用同样参数加密 `{"schemaVersion":1}`，断言解密一致；口令错误、缺 `v10` 前缀均为 Err。
- [x] `auth_path` 按平台取根目录（mac `~/Library/Application Support`）。
- [x] mac 的 `local_session`：`keychain::list_services(" Safe Storage")` 里找 service 名含 `Qoder`（不区分大小写）的条目，按版本目录名优先匹配；读口令 → 解密 → 现有 `parse_local_auth`。读不到给出「请在钥匙串弹窗点允许，或使用浏览器授权」。
- [x] 运行 `cargo test --lib -- qoder`。

### 任务 6：Croli 与 Claude 本地登录（mac）

**文件：** `backend/src/quota/vendors/croli.rs`、`backend/src/auth/creds.rs`、`backend/src/auth/login_detect.rs`、`backend/src/auth/claude_auth.rs`（只改读取处）。

**接口：** `pub(crate) fn claude_credentials_json() -> Option<serde_json::Value>`（放 `auth/creds.rs`）：先读 `claude_dir()/.credentials.json`；mac 上没有文件且未设 `CLAUDE_CONFIG_DIR` 时读钥匙串 `Claude Code-credentials`（account 取 `$USER`，读不到再不带 account）。所有「读本机 Claude 凭证」的地方改用它。

- [x] Croli：mac 增加 `~/Library/Application Support/croli/auth.json` 与 `Croli/auth.json` 候选。
- [x] 运行 `cargo test --lib -- creds login_detect claude_auth croli`。

### 任务 7：命令行浏览器授权（mac）

**文件：** `backend/src/auth/browser/cli.rs`（必要时拆 `cli_locate.rs`）、`backend/src/agents/discovery.rs`。

- [ ] （测试未写：只能在非 Windows 运行；目录已加）discovery 非 Windows 的 `user_bin_dirs` 增加 `/opt/homebrew/bin`、`/usr/local/bin`（绝对路径，不拼 home）；测试 `mac_bin_dirs_include_homebrew`（cfg 非 windows 时断言，Windows 上跳过）。
- [x] `cli.rs` 查找改用 `discovery::find_bin(name, home)`；Windows 仍要求 `.exe`；非 Windows：Claude 直接用找到的文件；Codex 先找 npm 包内 `vendor/<aarch64|x86_64>-apple-darwin/codex/codex` 与 `vendor/<triple>/bin/codex`，没有再用找到的 `codex`。
- [x] 非 Windows 子进程环境额外保留 `USER`、`LOGNAME`、`SHELL`、`TMPDIR`，并把 node 与工具所在目录前置到 PATH。
- [x] Claude 凭证在钥匙串：`begin` 前记录 `list_services("Claude Code-credentials")`；会话读取时若 `.credentials.json` 不存在，取新增的那条读出 JSON，随后 `delete` 该条；授权前已有的条目一律不碰。测试纯函数 `new_entries(before, after)`。
- [x] 运行 `cargo test --lib -- browser::cli discovery`。

### 任务 8：后端授权链接

**文件：** `backend/src/auth/browser/mod.rs`、`backend/src/auth/browser/cli.rs`。

**接口：** `Status` 增加 `login_url: Option<String>`（serde 字段名 `login_url`）。`cli::Pending::login_url(&self) -> Option<String>`；跨平台纯函数 `cli::extract_login_url(line: &str, platform: &str) -> Option<String>`。

- [x] 测试 `extract_login_url_accepts_only_official_https_hosts`：Codex 行 `  https://auth.openai.com/oauth/authorize?client_id=x&state=y` → Some；`http://localhost:1455/...` → None；`https://evil.example/https://auth.openai.com` → None；Claude `https://claude.ai/oauth/authorize?...` → Some；Gemini `https://accounts.google.com/o/oauth2/v2/auth?...` → Some；超过 8192 字节 → None。
- [x] CLI 子进程 stdout / stderr 改为管道，各起一个线程逐行读到 EOF，首个合格链接写入 `Arc<Mutex<Option<String>>>`。
- [x] `start_browser_authorization`：拿到 pending 后写 `login_url`；打开浏览器失败只改提示，不 `fail`；轮询中 CLI 链接出现时补写；状态离开 waiting 时清空 `login_url`。
- [x] 运行 `cargo test --lib -- browser`。

### 任务 9：前端复制按钮

**文件：** `frontend/src/lib/api.ts`、`frontend/src/hooks/useBrowserAuthorization.ts`、`frontend/src/components/providers/ConnectDialog.tsx`、`frontend/src/snapshot/snapshotCommands.ts`（如有类型引用）。

- [x] `browserAuthorizationStatus` 返回类型加 `login_url: string | null`；hook 暴露 `loginUrl`（取消 / 结束时清空）。
- [x] `SubscriptionSection` 等待卡片：`browserPending && loginUrl` 时显示「浏览器没有弹出？」+ `Button kind="ghost" size="sm" icon="copy"`「复制授权链接」；点击 `navigator.clipboard.writeText`，成功后 2 秒内显示「已复制」并 `toast.success("已复制", "粘贴到浏览器地址栏打开；完成后这里会自动继续")`，失败 `toast.danger("复制失败", "请重试")`。注释标「待确认：设计稿无此状态」。
- [x] 运行 `pnpm --dir frontend typecheck`、`node scripts/dev/check-frontend-architecture.mjs`。

### 任务 10：全量验证与文档

- [x] `cargo test --manifest-path backend/Cargo.toml`；`node --test frontend/src/lib/*.test.mjs frontend/src/hooks/*.test.mjs`；两个架构门禁。
- [x] `aarch64-apple-darwin` 类型检查（占位 C 编译器，`CARGO_TARGET_DIR` 放临时目录，结束后删除）。
- [x] 浏览器预览截图核对等待卡片（`pnpm dev`，mock 数据）。
- [x] 新建 `docs/verification/2026-12-07-mac-auth-and-copy-link.md`：已验证项与 mac 真机待验证清单；AGENTS.md 模块 B 一行补充 mac 支持说明。
