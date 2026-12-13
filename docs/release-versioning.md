# Jolu 版本与发行规则

版本号采用 `主版本.次版本.修订号`。修订号每次加 1；`100` 是当前次版本线的最后一个修订号，下一版次版本加 1，修订号归零。

```text
0.1.0 → 0.1.1 → 0.1.2 → … → 0.1.99 → 0.1.100 → 0.2.0 → 0.2.1
```

## 每版单独发行

发行由 `.github/workflows/release.yml` 完成。

正式发行仓库为 [meilule/Jolu](https://github.com/meilule/Jolu)。应用更新端点在 `backend/tauri.conf.json`，更新包下载地址由 `scripts/release/release-assets.mjs` 生成，并由 `scripts/release/verify-release.mjs` 限定为该仓库；迁移仓库时须同步修改这三处。工作流跟随当前检出的仓库发布，更新签名继续使用原有密钥。

- `main` 的每次推送先通过 `.github/workflows/quality.yml` 质量门禁，再自动使用一个新的 `vX.Y.Z` 标签和同名 GitHub Release 打包发行，上传该版本的安装包、签名与 `latest.json`。PR 单独运行 `quality.yml`，Windows 上分别执行前端和 Rust 检查，汇总检查为 `Quality / gate`。
- 每次发行使用独立的 `vX.Y.Z` 标签和同名 GitHub Release，上传该版本的安装包、签名与 `latest.json`。
- 版本号取 `backend/tauri.conf.json`、已有 `vX.Y.Z` 标签与已公开发行版中的最高版本，再按上述规则递增（草稿不参与）（`scripts/release/next-release-version.mjs`）。构建时以 `--config` 注入版本号，不改写仓库里的配置文件。
- 维护者也可手动点击 `workflow_dispatch` 触发，或手动推送 `v*` 标签（须与 `backend/tauri.conf.json` 版本一致，也可使用 `gh workflow run release.yml --ref vX.Y.Z` 对已有标签重新触发）。发行标签不应强制改指向或复用到别的提交。
- 只改文档或工具、无需发版的提交，可在提交信息中加入 `[skip ci]` 跳过。

## 流程与校验

1. 运行完整质量检查，包括架构与增量基线、国际化、供应商契约、类型、Node 单测、浏览器回归及 Rust 编译与库测试。
2. 计算版本号，按当前提交创建草稿发行版。
3. Windows（NSIS + Portable ZIP）、macOS arm64 / x86_64（app、dmg）、Linux x86_64（AppImage、deb）四路并行构建，使用仓库 Secret `TAURI_SIGNING_PRIVATE_KEY`（带密码的私钥）和 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` 签名更新包；私钥必须与 `backend/tauri.conf.json` 中的公钥成对，换钥会让已安装版本无法验证更新。由 `scripts/release/release-assets.mjs collect` 统一重命名为 `Jolu-vX.Y.Z-<平台>` 后上传。
4. `release-assets.mjs manifest` 用四个平台的 `.sig` 生成 `latest.json`，下载地址指向 `releases/download/vX.Y.Z/…`。`verify-release.mjs` 核对标签、清单、安装包名称、签名文件和下载地址都属于这一版。
5. 校验通过后，草稿转为公开并标记为最新。应用的更新端点 `releases/latest/download/latest.json` 由此指向新版本。任一平台失败时发行版保持草稿，现有更新端点不受影响。
6. 构建失败或取消留下的草稿不占号：下一次构建先删除同号草稿，再按同一版本号重建，发行版本号保持连续，旧包也不会与新包混在一页。

macOS 安装包目前没有 Apple 开发者签名和公证，首次打开需要在系统设置中手动允许。

## 版本更新说明

- 构建发行说明与 `latest.json` 应用内更新摘要（`scripts/release/release-notes.mjs`）默认只收录 `feat`、`fix`、`perf` 及破坏性变更，自动过滤 `refactor`、`docs`、`test`、`ci`、`build`、`chore`、`style` 等纯工程提交（完整记录仍保留在底部对比链接中）。
- 混合提交可在正文末尾添加 `用户更新：`（或 `Release-Notes:`）仅向用户展示这几条要点、隐藏内部开发明细；纯内部的功能或修复提交可写 `用户更新：无`（`Release-Notes: none`）从更新日志中排除。
- 大版本可在仓库放置 `docs/release-notes/vX.Y.Z.md` 覆盖自动生成的更新正文与应用内弹窗摘要，下载表、SHA-256 校验值与对比链接仍由脚本自动拼接。

## Windows 免安装版与签名

- 每次发行同时提供 `Jolu-vX.Y.Z-Windows-x86_64-Setup.exe` 和 `Jolu-vX.Y.Z-Windows-x86_64-Portable.zip`；缺少 Portable 时校验失败，不公开发行版。
- Portable 解压运行，账号、设置和历史仍存当前用户目录，与安装版共用；需要系统已安装 WebView2 Runtime。ZIP 只包含 `Jolu.exe` 和使用说明，不携带构建机器的数据。
- 工作流先构建带更新功能的安装包，再用 `JOLU_UPDATES_ENABLED=0` / `VITE_JOLU_UPDATES_ENABLED=0` 和 `--no-bundle` 编译免安装版，由 `scripts/release/package-portable.ps1` 打包。免安装版需手动下载新版 ZIP 替换程序，避免应用内更新把它变成安装版。
- `Setup.exe.sig` 是安装包的独立更新签名，不是可执行程序，也不是另一种安装包。`latest.json` 内嵌该签名，供应用内更新验签使用；手动安装只需下载 `.exe`。
- Portable 不进入安装版更新清单，也不生成更新 `.sig`。Tauri 更新签名与 Windows Authenticode 代码签名不是一回事。

## 版本号重排记录

2026-11-25 按鼠鼠要求把已公开的发行版重排成连续编号：`v0.1.8`→`v0.1.7`、`v0.1.9`→`v0.1.8`、`v0.1.10`→`v0.1.9`、`v0.1.12`→`v0.1.10`（标签指向的提交不变，附件改名并改写 `latest.json` 的版本与下载地址）。这些旧安装包内部写的仍是原版本号（如重排后的 `v0.1.10` 安装包装上显示 0.1.12）；已安装 0.1.12 的机器要等发行版到 `v0.1.13` 才会再收到自动更新；想用 `v0.1.11`、`v0.1.12` 需手动下载安装一次。
