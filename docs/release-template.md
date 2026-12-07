# Release 说明与自动生成机制

`.github/workflows/release.yml` 在四平台构建通过后，会调用 [release-notes.mjs](../scripts/release/release-notes.mjs) 自动生成完整的 GitHub Release 页面说明与 `latest.json` 更新摘要，无需手动拼接：

- **变更分组**：扫描上一正式版本标签到 `HEAD` 的提交记录（自动剔除 `[skip ci]` 标记与合并提交），按 Conventional Commits 归类为 `✨ 新功能 · Features`、`🐛 问题修复 · Bug Fixes`、`⚡ 性能与优化 · Improvements` 与 `📝 文档与工程 · Docs & Chores`。
- **多平台下载矩阵**：自动生成 Windows（Setup / Portable）、macOS（Apple Silicon / Intel）与 Linux（AppImage / Debian）的直链、文件大小与安装提醒。
- **SHA-256 校验**：在 CI 中对已上传安装包现场计算 SHA-256 并折叠展示。
- **应用内更新摘要**：抽取最多 3 条核心功能或修复写入 `latest.json` 的 `notes` 字段，供应用内更新弹窗直接阅读。
- **PR 自动分类兜底**：[.github/release.yml](../.github/release.yml) 同步配置了 GitHub 原生 Release Notes 分类，供手动在网页端点击「Generate release notes」或合并 PR 时使用。

---

## 手动覆盖模板（仅大版本或人工补充重点时使用）

如需为里程碑版本手工润色发行说明，可在发布后前往 GitHub `Releases → Edit release` 按以下结构补充：

```markdown
## Jolu v0.0.0（YYYY-MM-DD）

### ✨ 新功能 · Highlights

- 一句话说明最核心的新能力
- 一句话说明次要新能力

### 🐛 问题修复 · Bug Fixes

- 修复的具体问题与影响范围
```
