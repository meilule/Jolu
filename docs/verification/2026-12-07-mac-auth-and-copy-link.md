# macOS 订阅连接与「复制授权链接」验收记录

日期：2026-12-07　设计：[2026-12-07-mac-auth-and-copy-link.md](../specs/2026-12-07-mac-auth-and-copy-link.md)　计划：[../plans/2026-12-07-mac-auth-and-copy-link.md](../plans/2026-12-07-mac-auth-and-copy-link.md)

## 已验证（Windows 开发机）

| 项目 | 命令 / 方式 | 结果 |
|---|---|---|
| 本机密钥加解密、建钥、并发建钥 | `cargo test --lib -- local_key` | 通过 |
| 钥匙串元数据解析、口令输出解码 | `cargo test --lib -- infra::keychain` | 通过 |
| Trae 临时 P-256 公钥（ring）格式 | `ring_device_public_key_is_p256_spki_pem` | 通过 |
| Trae mac 硬件 UUID 解析 | `ioreg_platform_uuid_is_parsed` | 通过 |
| Qoder safeStorage v10 CBC 解密 | `safe_storage_v10_cbc_round_trip` | 通过 |
| WorkBuddy mac 客户端定位 | `mac_runtimes_pick_main_binaries_and_order_by_edition` | 通过 |
| CLI 授权链接提取（白名单、嵌套链接、超长） | `extract_login_url_accepts_only_official_https_hosts` | 通过；首版把被拒链接里嵌套的官方地址误判为合格，已修复 |
| 钥匙串新条目比对、子进程 PATH、npm 包与 Codex 原生二进制定位 | `cli_support` 其余测试 | 通过 |
| 后端全量 | `cargo test --manifest-path backend/Cargo.toml` | 1798–1799 通过；`gateway::sessions` / `gateway::wire` 各有一个测试偶发失败，见下节 |
| 前端 | `pnpm --dir frontend typecheck`、`node --test frontend/src/lib/*.test.mjs frontend/src/hooks/*.test.mjs`（569 项） | 通过 |
| 架构门禁 | `check-backend-architecture.mjs`、`check-frontend-architecture.mjs` | 通过 |
| 复制授权链接界面 | `node scripts/acceptance/browser-auth-copy-link.cjs`（合成 IPC） | 通过：发起前无按钮、等待时显示、点击后剪贴板为授权链接并显示「已复制」、授权完成后消失；截图在 `output/acceptance/browser-auth-copy-link/` |

## 网关测试偶发失败

- `gateway::sessions::tests::local_only_sessions_without_gateway_routing_are_excluded`：把 HEAD 源码用 `git archive` 只读导出后单独运行 `gateway::` 测试 3 次，3 次均失败（HEAD 上另有 2 个 `gateway::server` 测试失败，工作区里未提交的 `server.rs` 改动已修好）。结论：改动前就存在，原因是测试断言「没有在途请求」，而在途请求是进程内全局状态，会被并行测试写入；单独运行能通过。
- `gateway::wire::tests::concurrent_requests_rotate_evenly_and_each_counts_once`：工作区全量运行时偶发 1 次，HEAD 上 3 次未复现。它测的是网关并发轮转分配，本次没有改动这段代码，判断是计时相关的偶发失败，未处理。

## macOS 编译检查

`cargo check --lib --tests --target aarch64-apple-darwin`（C 依赖用只生成空文件的占位编译器跳过，只检查 Rust 部分，不链接）：通过。首次检查发现一个只在 Windows 有效的测试引用了 Windows 专属函数、一条未使用变体告警，均已修复。本次改动的文件在 mac 目标下没有新告警；剩余告警均为其他文件原有。

## 需要 mac 真机验收

小的没有 Mac，以下只能由 mac 用户在真机上确认：

1. **WorkBuddy**：读取本地登录（5.6 起登录加密，需借用 `/Applications/WorkBuddy.app` 的运行时解码，是否弹钥匙串、能否成功未知）；浏览器授权与保存；国际版 .app 名称。
2. **Trae**：本地登录目录 `~/Library/Application Support/Trae`、`Trae CN`；浏览器授权（ring 生成的设备公钥是否被官方接受）；签到上报的硬件 UUID 是否与 Trae mac 客户端一致。
3. **Qoder**：本地登录目录 `~/Library/Application Support/com.qoder*.app.stable/auth.v1.dat` 是否存在；钥匙串里 `* Safe Storage` 条目名；v10 CBC 解密能否成功。
4. **ZCode**：钥匙串条目 `ZCode Credential Encryption` + 路径哈希账号能否读到；浏览器授权。
5. **Croli**：`~/Library/Application Support/croli/auth.json` 等候选目录是否命中。
6. **Claude Code**：本地登录从钥匙串 `Claude Code-credentials` 读取；浏览器授权后在钥匙串找出隔离目录新建的条目、读取并删除；官方 CLI 输出里能否截到授权链接。
7. **Codex / OpenCode / Gemini**：从访达启动 Jolu 时能否找到 Homebrew / npm 安装的命令与 node；Codex 原生二进制路径（`vendor/<triple>/codex/codex`）；能否截到授权链接。
8. **复制授权链接**：在真实授权中出现、复制后粘到浏览器能完成授权。
9. **钥匙串弹窗**：首次读取其他应用条目时弹窗文案、点「拒绝」后的提示是否清楚。
