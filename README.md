<div align="center">

<img src="./docs/logo/jolu-desktop-icon.png" alt="Jolu Logo" width="104" />

# Jolu

**面向多工具 AI 编程开发者的本地桌面控制中心**

额度与会话常驻桌面灵动岛（可拉出独立 Bot 圆球与 360° 技能轮盘） · 一个本机地址统一路由多平台模型与 MCP · 撞限流自动等待续跑 · 每日福利一键签到

[![Release](https://img.shields.io/github/v/release/meilule/Jolu?label=release&logo=github)](https://github.com/meilule/Jolu/releases/latest)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-blue)
![Stack](https://img.shields.io/badge/built%20with-Tauri%202%20%2B%20Rust-24C8DB)

[下载安装](#下载与快速上手) · [适用场景](#为什么做-jolu) · [核心画面](#核心画面) · [反馈问题](https://github.com/meilule/Jolu/issues)

简体中文 | [English](./README.en.md)

<br />

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/island-collapsed-dark.png" />
  <img src="./docs/assets/readme/island-collapsed.png" alt="Jolu 桌面灵动岛" width="448" />
</picture>

</div>

---

## 为什么做 Jolu

Jolu 面向**同时使用 Claude Code、Codex、Gemini CLI、OpenCode 等多款 AI 编程工具、手握多个订阅账号或 API Key 的重度个人开发者**，以及**需要在局域网多设备间共享额度的工作室与小团队**。

| 使用场景 | 常见痛点 | Jolu 怎么解决 |
| --- | --- | --- |
| **多工具 / 多账号高频编码** | 切网页查 5h / 7d 剩余额度、搞不清本轮消耗与上下文水位、各工具用量分散 | **桌面灵动岛**常驻置顶，智能跟随活跃 Agent 与账号，最多开 8 个分身；**用量统计**统一归账 |
| **长耗时任务 / 夜间批处理** | 跑到一半撞 5 小时限流直接中断，只能人工盯重置时间再从头跑 | **自动化**保留已完成改动并等待额度，恢复后在**原会话**自动续跑，同账号自动排队 |
| **多供应商模型切换与容灾** | 换模型要逐个改 CLI 配置文件，单把 Key 429 限流就卡壳 | **模型路由**提供统一本机入口，**14 家工具一键接线**（断开逐键无损还原），模型池自动轮替 |
| **跨工具协作与隐私安全** | Skills / MCP 每家重复配、换工具丢上下文、经第三方中转怕泄露密钥 | **Skills / MCP** 跨工具同步与网关汇聚、会话增量压缩交接 Markdown、请求出站前**内存级脱敏** |
| **多平台福利与多机共享** | 每天手动打开多个端签到、局域网多设备共用 Key 难控配额 | **一键与定时自动签到**；局域网签发命名客户端 Key（可设日限额、有效期与模型白名单） |

---

## 核心画面

> 以下图片均自动截取自零真实数据的脱敏静态快照（`pnpm snapshot`），仅作界面展示，不含任何真实凭证或本机隐私。

### 1. 桌面灵动岛：额度、会话与路由状态常驻屏幕

不切窗口、不开网页，统一深色实体硬件表面，提供 **经典卡片** 与 **胶囊样式**（含动态小机器人与液体分离气泡）；双击展开查看明细，**右键灵动岛**或点顶栏控制按钮原地翻切 **内置窗口控制面**，点顶栏「智能跟随」原地展开深色 **内嵌连接抽屉**，支持贴边停靠、最多 8 个分身以及后台等待确认（Claude Hooks / Codex Notify）置顶提醒。

| 经典卡片 · 收缩态 | 经典卡片 · 展开态 |
| :---: | :---: |
| <picture><source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/island-collapsed-dark.png" /><img src="./docs/assets/readme/island-collapsed.png" alt="经典灵动岛收缩态" width="380" /></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/island-expanded-dark.png" /><img src="./docs/assets/readme/island-expanded.png" alt="经典灵动岛展开态" width="380" /></picture> |
| 5h / 7d 额度进度条与今日 Token 一眼直读 | 双击展开：重置倒计时、指标微卡、活跃会话与顶栏控制 |

| 胶囊样式 + 液体分离气泡 | 内置窗口控制面（右键原地翻切） |
| :---: | :---: |
| <picture><source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/island-capsule-dark.png" /><img src="./docs/assets/readme/island-capsule.png" alt="胶囊灵动岛" width="320" /></picture> | <img src="./docs/assets/readme/island-control-panel.png" alt="灵动岛内置窗口控制面" width="360" /> |
| 双环额度、动态表情、上下文预警与并发会话气泡 | 置顶、免打扰、5 位停靠条、样式快切与分身管理 |

![灵动岛总控页](./docs/assets/readme/panel-island.png)

#### 胶囊专属：按住拉出独立 Bot 圆球

- **拉丝脱壳与磁吸回巢**：按住主胶囊里的 Bot 向外拉出（默认 ≥ 36px）即可触发弹性拉丝脱壳，化作独立悬浮桌面圆球自由停放（主胶囊同步收窄不留空洞）；拖近主胶囊约 60px 自动亮起磁吸圈吸附回巢，也支持双击圆球或在主窗口一键召回；支持靠边半隐与全屏游戏 / 视频自动避让。
- **拟物微互动与眼神跟随**：双环实时同步当前 5h / 7d 额度与专注计时；支持全局球面眼神跟随光标（**墨镜**配饰同步随双眼透视转动）、轻揉 600ms 摸头杀、高频晃动摇晕、连戳 3 次 360° 翻滚撒花、本地合成交互音效（免打扰自动静音），以及后台等待确认时的跳动提醒。
- **360° 三盘环形技能轮盘 + 玩法工坊**：长按圆球（支持盲操滑选松手触发）或右键呼出 360° 圆形技能轮盘，滚轮无感切换三套盘面，并可在主窗口 **灵动岛 → 胶囊设置 → 独立圆球** 工坊可视化编排槽位、换装与调手感。

<div align="center">
  <img src="./docs/assets/readme/island-bot-orb-wheel.png" alt="独立 Bot 圆球 360° 三盘技能轮盘" width="280" />
</div>

| 轮盘层 | 默认包含功能 |
| --- | --- |
| **01 · AI 效能盘** | 全部签到、刷新额度、启停模型中转、打开最近会话、新建自动化、吸回主岛 |
| **02 · 桌宠互动盘** | 投喂咖啡、切换装扮（皇冠 / 墨镜 / 猫耳 / 耳机）、呼吸引导（4-7-8 / 4-4-4 / 4-2-6）、吃啥转盘（支持自定义菜单）、360° 翻滚撒花、小憩打盹 |
| **03 · 日常轻工具盘** | 圆心照镜子（实时摄像头 + 镜像）、拨圈专注定时、屏幕取色（复制 HEX）、本地雨声白噪音、闪念便签（自动本地保存）、坐任务栏 |

![独立 Bot 圆球 · 玩法与自定义工坊](./docs/assets/readme/panel-island-orb.png)

### 2. 模型路由与 Agent 一键接入：一个本机地址管所有模型

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/gateway-overview-dark.png" />
  <img src="./docs/assets/readme/gateway-overview.png" alt="模型路由概览" />
</picture>

- **14 款内置工具一键接线**：覆盖 Claude Code、Codex、Gemini CLI、OpenCode、ZCode、Kimi CLI、DeepSeek Harness、Pi、Pencil、Qoder / Qoder CN、Qwen Code、Antigravity CLI、WorkBuddy（另支持自定义工具与 WSL 接线）；写入前可预览差异，断开时按快照逐键无损还原。
- **统一路由与高可用**：把官方订阅、官方 Key、第三方 Key 收进一个本机回环地址（支持可视化改端口与一键复制）；同厂多账号自动轮替，跨厂可编为 `group/<名称>` 按顺序 / 轮转 / 额度 / 意图分流，支持协议转换与上下文构成透视。
- **隐私脱敏与局域网共享**：发往外部厂商前自动将密钥与个人信息替换为占位符或同格式假密钥，收到回复后再还原，映射表仅驻留内存；局域网共享默认关闭，可按设备签发带限额与白名单的客户端 Key。

### 3. 自动化：撞限流不中断，额度恢复自动续跑

![自动化：等待额度并自动续跑](./docs/assets/readme/automation-wait.png)

- 把 Claude Code / Codex 任务设为立即、定时或「额度恢复后执行」；执行中途撞 5 小时或周限流时保留文件改动，自动监测并在**原会话**里续跑，同账号任务按队列依次执行。
- 始终沿用工具当前登录账号，执行前与续跑前复查登录态与已启用 Skills。

### 4. 一键签到：每日福利一次盖章

![一键签到与自动签到](./docs/assets/readme/panel-checkin.png)

- 覆盖 WorkBuddy（国内 / 国际）、Qoder（国内 / 国际）、Trae（国内 / 国际）与 ZCode 活动额度礼包；支持一键批量领取、`00:05` / `10:05` 分档自动签到、失败单条重试与隐私打码模式。

<details>
<summary><strong>展开查看更多界面截图（用量统计 · 会话线程 · Skills & MCP Router · Agent · 隐私脱敏 · 胶囊调音台等）</strong></summary>

<br />

| 内嵌连接抽屉（展开态顶栏直达） | 胶囊样式 · 展开卡片 |
| :---: | :---: |
| <img src="./docs/assets/readme/island-connection-drawer.png" alt="灵动岛内嵌连接抽屉" width="320" /> | <picture><source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/island-capsule-expanded-dark.png" /><img src="./docs/assets/readme/island-capsule-expanded.png" alt="胶囊灵动岛展开卡片" width="320" /></picture> |

**灵动岛 · 胶囊二级调音台**（实时主题舞台、风格预设与 Bento 调音台）
![灵动岛胶囊调音台](./docs/assets/readme/panel-island-studio.png)

**用量统计**（多口径 Token / 费用 / 缓存命中率、活跃热力图与调用明细导出）
![用量统计](./docs/assets/readme/panel-usage.png)

**Agent 一键接线**（自动探测本机工具与版本，配置漂移实时可见）
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/panel-agents-dark.png" />
  <img src="./docs/assets/readme/panel-agents.png" alt="Agent 页" />
</picture>

**模型路由 · 会话上下文观察 & 模型池**
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/gateway-session-dark.png" />
  <img src="./docs/assets/readme/gateway-session.png" alt="会话上下文观察" />
</picture>

![模型池与模型组合](./docs/assets/readme/gateway-pool.png)

**会话线程**（多工具会话检索、增量压缩交接 Markdown、一键在原工具续聊）
![会话线程](./docs/assets/readme/panel-sessions.png)

**扩展与工具 · Skills & MCP Router**（跨 8 家 Agent 同步、单工具屏蔽与网关汇聚）
![Skills 管理](./docs/assets/readme/panel-skills.png)
![MCP 工具与网关汇聚](./docs/assets/readme/panel-mcp.png)

**供应商连接 · 隐私脱敏 · 设置**
![供应商连接](./docs/assets/readme/panel-providers.png)
![隐私脱敏](./docs/assets/readme/panel-privacy.png)
![设置](./docs/assets/readme/panel-settings.png)

</details>

---

## 功能与平台支持

| 模块 | 一句话说明 |
| --- | --- |
| **灵动岛** | 深色经典卡片 / 胶囊双样式、Bot 圆球脱出与 360° 三盘轮盘、智能跟随、右键原地控制面、内嵌连接抽屉、最多 8 个分身、两级演示与玩法工坊 |
| **供应商** | 接入订阅账号、API Key 与本机已登录工具，统一查看额度、余额与状态 |
| **一键签到** | 礼券式每日福利领取、分档自动签到、多账号管理与隐私隐藏 |
| **用量统计** | 概览、活跃分析与调用明细；支持本机 / 网关口径筛选、USD / CNY 汇率、补价与 CSV 导出 |
| **会话线程** | 跨工具浏览与检索本机会话，增量压缩导出交接摘要，一键在原工具续聊 |
| **自动化** | 定时 / 排队 / 额度恢复续跑本地任务，自动复查登录账号与 Skills |
| **扩展与工具** | 跨工具管理 Skills（Git 导入、写前备份）与 MCP Server（跨 8 家同步、单工具屏蔽、MCP Router 汇聚） |
| **Agent** | 自动探测本机工具版本，14 款内置工具 + 自定义工具 + WSL 一键接线与无损还原 |
| **模型路由** | 统一本机回环入口、厂商模型池自动轮替、路由分组、协议转换、中间件、上下文观察与局域网共享 |
| **设置** | 外观缩放、代理诊断、独立隐私脱敏、数据导入导出、共享指令与子代理同步、成本调优建议与自动更新 |

- **已接入 AI 工具平台**：Claude Code、Codex、Gemini CLI、Grok、OpenCode、ZCode、Qoder / Qoder CN、WorkBuddy、Trae、Ollama、Croli、Antigravity CLI、Kimi Code、Pi、DeepSeek Harness、Qwen Code，以及自定义 OpenAI / Anthropic / Gemini 兼容供应商。
- **已支持额度服务商**：Claude / Codex / Gemini 官方订阅、智谱 GLM / Z.ai、Kimi、MiniMax、ZenMux、OpenCode Go、Grok、Ollama、Croli，以及 `sub2api` / `new-api` / `one-api` 兼容网关。
- **使用边界**：本地统计与在线额度为两条独立链路（有会话不代表能查额度，反之亦然）；火山方舟需高权限 AccessKey 故不支持；所有未知 / 不支持 / 查询失败均如实标注，绝不当作 0 处理；平台实际能力以应用内提示为准。

---

## 下载与快速上手

从 [GitHub Releases](https://github.com/meilule/Jolu/releases/latest) 下载对应安装包：

| 平台 | 文件 | 说明 |
| --- | --- | --- |
| Windows 10 / 11 x64 | `Windows-x86_64-Setup.exe` | 安装版，支持自选安装目录与应用内自动更新 |
| Windows 10 / 11 x64 | `Windows-x86_64-Portable.zip` | 便携版，解压即用（需系统已装 WebView2） |
| macOS（ARM64 / x64） | `macOS-arm64.dmg` / `macOS-x86_64.dmg` | 无 Apple 签名，首次打开需在系统设置中放行 |
| Linux x86_64 | `Linux-x86_64.AppImage` / `Linux-x86_64.deb` | — |

> Jolu 以 Windows 为主要开发与验收平台；macOS 与 Linux 可正常构建安装，但尚未在真机全面验收。卸载默认保留本地数据，如需清除可在卸载确认页手动勾选。

**三步上手：**

1. **启动应用**：启动后灵动岛常驻桌面；关闭主窗口不会退出后台采集与自动化调度，完整退出请右键系统托盘。
2. **连接账号**：在 **供应商** 页点 **从本机导入** 自动扫描已登录工具，或通过浏览器 OAuth / API Key 添加账号。
3. **按需启用**：在 **灵动岛** 页选择经典或胶囊样式并开启智能跟随（按住胶囊 Bot 向外拖出即可体验独立圆球与 360° 轮盘）；如需多账号统一调度，打开 **模型路由** 并在 **Agent** 页一键接入工具。

---

## 隐私与本地安全

- **本地优先**：统计记录存入本机 SQLite（`%APPDATA%\dev.ningz.jolu\usage.db`），配置存入 `settings.json`，不经第三方中转服务器收集隐私。
- **凭证隔离**：API Key 仅在 Rust 后端处理，界面列表脱敏展示，不写入普通日志、导出 CSV 或诊断包。
- **内存级出站脱敏**：开启隐私脱敏后，经模型路由发出的密钥与个人信息在出站前替换、回包时还原；映射表仅驻留内存、不落盘，引擎异常时直接 503 拒发，绝不放行明文。
- **改动可回退**：Agent 接线、Skills 与 MCP 写入前均自动备份；断开接入按接入前快照逐键还原，不覆盖手动修改。

---

## 常见问题

<details>
<summary>为什么本机 Token、灵动岛增量和官方订阅额度不完全一致？</summary>

三者口径不同：本机统计来自本地会话日志（按平台聚合），灵动岛增量仅计入本轮新鲜输入输出，官方额度可能包含跨设备用量及服务商刷新延迟；此外本地统计与在线额度彼此独立，没有本地会话记录时不会自动补出历史。

</details>

<details>
<summary>找不到灵动岛或主窗口了怎么办？</summary>

单击系统托盘图标可打开主窗口（Windows 托盘可能收纳在隐藏图标区）；在 **灵动岛** 页确认已开启显示，如曾切换显示器或缩放，点页头「重置位置」即可归位。

</details>

<details>
<summary>拉出独立 Bot 圆球后怎么放回主胶囊，或玩游戏时怎么避免遮挡？</summary>

把圆球拖近主胶囊约 60px 会触发绿色磁吸圈松手回巢，也可直接双击圆球，或在主窗口「灵动岛 → 胶囊设置 → 独立圆球」点「立即召回」。开启「靠边半隐与全屏防打扰」后，圆球靠边会自动半隐缩入，全屏视频或游戏期间自动侧身避让。

</details>

<details>
<summary>为什么预览模式或静态快照中的数据和桌面端不一样？</summary>

浏览器预览（`pnpm dev`）和静态快照（`pnpm snapshot`）只使用合成示例数据用于展示与样式对齐，不读取任何本机凭证或记录。

</details>

<details>
<summary>如何备份全部数据或迁移设备？</summary>

设置里的「导入 / 导出」仅包含统计与会话标题（不含凭证）。如需完整备份，先在设置中打开数据目录，从系统托盘完全退出 Jolu，再复制整个目录到可信位置。

</details>

---

## 开发与构建

技术栈：**Tauri 2 · Rust · React 19 · TypeScript · Vite · Tailwind CSS 4 · SQLite**（开发规范见 [AGENTS.md](./AGENTS.md)）。

```bash
pnpm install && pnpm --dir frontend install
pnpm dev              # 浏览器预览（脱敏示例数据）
pnpm tauri dev        # 桌面端开发模式（连接 Rust 后端与本机数据）
pnpm --dir frontend typecheck && cargo test --manifest-path backend/Cargo.toml
```

<details>
<summary>展开查看完整命令、命令行工具 <code>jolu</code> 与项目目录结构</summary>

```bash
# 构建脱敏静态快照并批量重拍 README 截图
pnpm snapshot
node scripts/dev/capture-readme-shots.mjs

# 架构门禁与前端单元测试
node scripts/dev/check-frontend-architecture.mjs
node scripts/dev/check-backend-architecture.mjs
node --test frontend/src/lib/*.test.mjs frontend/src/hooks/*.test.mjs

# 本地打包 Windows NSIS 安装包（不生成更新签名产物）
pnpm tauri build --config '{"bundle":{"createUpdaterArtifacts":false}}'
```

**命令行 `jolu`**（源码构建：`cargo build --release --manifest-path backend/Cargo.toml --bin jolu_cli`，与桌面端共用数据目录）：

```bash
jolu status                                     # 模型路由总览与各工具接线状态
jolu tune --days 30                             # 成本调优建议（只读）
jolu claude run --model kimi/k2                 # 单次经模型路由运行 Claude Code（不改配置）
echo sk-... | jolu provider add custom 我的网关 --base-url https://… --protocol openai --model …
jolu group add main rotate kimi/k2 zcode/glm-5  # 新建路由分组并立即生效
```

```text
jolu/
├─ frontend/    React 19 多窗口前端（ui / icons / motion / theme / views / components / hooks / lib / snapshot）
├─ backend/     Tauri 2 + Rust 后端（22 个单向分层领域目录：commands / app / service / gateway / quota / ...）
├─ docs/        设计稿（jolu-new.pen / Jolu.pen）、README 截图、品牌素材与版本规则
└─ scripts/     快照与截图生成、图标构建、架构门禁、发布与验收脚本
```

更多说明见 [版本号规则](./docs/release-versioning.md)、[路线图](./docs/plans/2026-10-21-jolu-development-roadmap.md) 与 [未验证项清单](./docs/todo/2026-10-22-unverified-integrations.md)。

</details>

---

## 反馈、致谢与许可证

- [提交问题或建议](https://github.com/meilule/Jolu/issues)（请附上版本、系统与复现步骤，截图与日志注意隐藏凭证）· [发行记录](https://github.com/meilule/Jolu/releases)
- 本项目源码基于 [MIT License](./LICENSE) 开源；部分模型协议兼容参考与字体许可分别见 [docs/licenses/](./docs/licenses/magpie-community-plugins.md) 与 [frontend/public/fonts/](./frontend/public/fonts/Inter-LICENSE.txt)。欢迎提交问题清晰、附验证说明的 PR。
- **致谢**：在多工具探测、统一网关路由策略与配置兼容等设计思路上，借鉴并受益于 [Magpie](https://github.com/yetone/magpie) 与 [CC Switch](https://github.com/farion1231/cc-switch) 等优秀开源项目。

## Community 社区

[linux.do](https://linux.do/) - A thriving developer community.

## Star History

<a href="https://www.star-history.com/?repos=meilule%2FJolu&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=meilule/Jolu&amp;type=date&amp;legend=top-left&amp;theme=dark" />
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=meilule/Jolu&amp;type=date&amp;legend=top-left" />
    <img alt="Jolu Star History" src="https://api.star-history.com/chart?repos=meilule/Jolu&amp;type=date&amp;legend=top-left" width="100%" />
  </picture>
</a>
