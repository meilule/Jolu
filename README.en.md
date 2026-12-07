<div align="center">

<img src="./docs/logo/jolu-desktop-icon.png" alt="Jolu Logo" width="104" />

# Jolu

**A local desktop control center for multi-tool AI coding workflows**

Desktop island for live quotas & sessions (pull out the standalone Bot Orb & 360° skill wheel) · One local endpoint for every model & MCP tool · Auto-wait & resume through rate limits · One-click daily check-in

[![Release](https://img.shields.io/github/v/release/meilule/Jolu?label=release&logo=github)](https://github.com/meilule/Jolu/releases/latest)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-blue)
![Stack](https://img.shields.io/badge/built%20with-Tauri%202%20%2B%20Rust-24C8DB)

[Download](#download--quick-start) · [Who it's for](#why-jolu) · [Highlights](#product-tour) · [Report an issue](https://github.com/meilule/Jolu/issues)

[简体中文](./README.md) | English

<br />

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/island-collapsed-dark.png" />
  <img src="./docs/assets/readme/island-collapsed.png" alt="Jolu desktop island" width="448" />
</picture>

</div>

---

## Why Jolu

Jolu is built for **power developers who juggle multiple AI coding tools (Claude Code, Codex, Gemini CLI, OpenCode, etc.) and multiple subscriptions or API keys**, as well as **studios and small teams sharing quotas across local machines**.

| Workflow | The pain | How Jolu solves it |
| --- | --- | --- |
| **Daily multi-tool / multi-account coding** | Opening dashboards to check 5h / 7d quotas, losing track of token spend and context fill across CLIs | Always-on **Desktop Island** with smart follow and up to 8 clones, backed by unified local **Usage** analytics |
| **Long tasks & overnight runs** | Hitting a 5-hour cap mid-task aborts progress and forces you to babysit reset windows | **Automation** preserves edits, waits for quota recovery and resumes inside the **original session** |
| **Multi-provider failover & switching** | Editing each CLI's config file by hand and getting stuck whenever one key hits 429 | One local **Model routing** address, **one-click wiring for 14 tools** (exact snapshot restore on unwire) and automatic pool rotation |
| **Cross-tool setup & privacy** | Reconfiguring Skills / MCP per tool, losing context across tools, or leaking secrets to third-party relays | Cross-tool **Skills / MCP sync & MCP Router**, incremental Markdown handoff and **in-memory outbound privacy masking** |
| **Daily rewards & LAN sharing** | Claiming daily check-ins manually across apps, or sharing keys across machines without spending caps | **One-click & scheduled auto check-in**; named LAN client keys with daily request/token caps, expiry and model allowlists |

---

## Product tour

> Every screenshot below is captured automatically from the sanitized static UI snapshot (`pnpm snapshot`) using synthetic example data—no real credentials or private records.

### 1. Desktop Island: quotas, sessions and routing always in sight

No window switching, no web dashboards. Both **Classic card** and **Capsule** styles share a unified dark matte hardware surface (`#0B0E0D`). Double-click to expand; **right-click the island** (or click the header control button) to flip in place into the **built-in window control panel**; click the header switcher to open the native dark **inline connection drawer**. Supports edge docking, smart follow, up to 8 clones and amber permission-wait alerts (Claude Hooks / Codex Notify).

| Classic card · Collapsed | Classic card · Expanded |
| :---: | :---: |
| <picture><source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/island-collapsed-dark.png" /><img src="./docs/assets/readme/island-collapsed.png" alt="Classic island collapsed" width="380" /></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/island-expanded-dark.png" /><img src="./docs/assets/readme/island-expanded.png" alt="Classic island expanded" width="380" /></picture> |
| At-a-glance 5h / 7d quota bars and today's tokens | Double-click for reset countdowns, micro-cards, sessions and header controls |

| Capsule + liquid detached bubble | Built-in window controls (right-click in place) |
| :---: | :---: |
| <picture><source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/island-capsule-dark.png" /><img src="./docs/assets/readme/island-capsule.png" alt="Capsule island" width="320" /></picture> | <img src="./docs/assets/readme/island-control-panel.png" alt="Island built-in window control panel" width="360" /> |
| Dual rings, expressive bot, context alert and detached session bubble | Pin, DND, 5-way docking, style toggle and clone management |

![Island hub](./docs/assets/readme/panel-island.png)

#### Capsule exclusive: pull out the standalone Bot Orb

- **Elastic tear-off & magnetic recall**: drag the Bot outward from the Capsule island (default ≥ 36px) to snap it loose into an independent floating desktop orb while the Capsule contracts seamlessly; drag within ~60px of the Capsule to light up the magnetic recall halo and dock back home, or double-click / click **Recall** from the main window. Supports edge auto-peek and automatic yield during fullscreen games or videos.
- **Tactile micro-interactions & spherical gaze**: dual outer rings track live 5h / 7d quotas or your focus timer; spherical eye tracking follows your cursor across monitors (with **Shades** rotating in synced perspective), alongside 600ms head-pat purrs, shake-to-dizzy, triple-tap 360° confetti flips, synthesized local SFX (auto-muted in DND) and urgent hop alerts for agent approvals.
- **360° 3-deck radial wheel & customization studio**: long-press (with blind-slide release trigger) or right-click the orb to open the 360° radial wheel, scroll to switch seamlessly across 3 decks, and customize slots, gear, mini-tool content and physics inside **Island → Capsule Studio → Bot Orb**.

<div align="center">
  <img src="./docs/assets/readme/island-bot-orb-wheel.png" alt="Standalone Bot Orb 360-degree radial skill wheel" width="280" />
</div>

| Deck | Built-in actions |
| --- | --- |
| **01 · AI Power** | Check-in all, Refresh quotas, Toggle model relay, Jump to latest session, Create automation, Snap home |
| **02 · Pet Play** | Feed coffee, Cycle gear (Crown / Gaze-tracked Shades / Cat Ears / Headphones), Guided breathing (4-7-8 / 4-4-4 / 4-2-6), Meal spinner (customizable menu), 360° flip & confetti, Nap mode |
| **03 · Daily Tools** | Live camera mirror (horizontally flippable), Focus Pomodoro timer, Screen eyedropper (copy HEX), Local rain white noise, Auto-saved quick note, Perch atop taskbar |

![Bot Orb customization studio](./docs/assets/readme/panel-island-orb.png)

### 2. Model routing & one-click Agent wiring

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/gateway-overview-dark.png" />
  <img src="./docs/assets/readme/gateway-overview.png" alt="Model routing overview" />
</picture>

- **One-click wiring for 14 built-in tools**: Claude Code, Codex, Gemini CLI, OpenCode, ZCode, Kimi CLI, DeepSeek Harness, Pi, Pencil, Qoder / Qoder CN, Qwen Code, Antigravity CLI and WorkBuddy (plus custom tools and WSL wiring). Preview config diffs before writing; unwiring restores your original keys one by one.
- **Unified endpoint with failover**: combine official subscriptions, official keys and third-party keys behind one localhost address (with visual port editing and one-click copy). Auto-rotate accounts inside vendor pools, build `group/<name>` routing groups (order / round-robin / quota / intent), convert protocols and inspect per-session context composition.
- **Privacy masking & LAN sharing**: strip API keys and personal data before outbound requests leave your machine and restore them on response using an in-memory map; optional LAN sharing uses named client keys with budgets and model allowlists.

### 3. Automation: wait out rate limits and resume automatically

![Automation waiting for quota and resuming](./docs/assets/readme/automation-wait.png)

- Schedule Claude Code or Codex tasks immediately, on a timer, or "after quota recovers". If a run exhausts its 5-hour or weekly window, Jolu keeps file edits intact, monitors recovery and continues in the **original session** while queueing same-account tasks.
- Always uses the tool's currently signed-in account and re-verifies login state and enabled Skills before running or resuming.

### 4. Daily check-in: claim rewards in one click

![Check-in and auto check-in](./docs/assets/readme/panel-checkin.png)

- Covers WorkBuddy (China / Global), Qoder (China / Global), Trae (China / Global) and ZCode gift packs with batch claiming, scheduled `00:05` / `10:05` auto check-in, per-account retry and screenshot privacy masking.

<details>
<summary><strong>Explore more screenshots (Usage · Sessions · Skills & MCP Router · Agents · Privacy masking · Capsule studio)</strong></summary>

<br />

| Inline connection drawer (from header) | Capsule · Expanded card |
| :---: | :---: |
| <img src="./docs/assets/readme/island-connection-drawer.png" alt="Island inline connection drawer" width="320" /> | <picture><source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/island-capsule-expanded-dark.png" /><img src="./docs/assets/readme/island-capsule-expanded.png" alt="Expanded capsule card" width="320" /></picture> |

**Island · Capsule studio** (live theme stage, style presets and Bento controls)
![Capsule studio](./docs/assets/readme/panel-island-studio.png)

**Usage analytics** (multi-scope tokens, estimated cost, cache hit rate, activity heatmap and CSV export)
![Usage](./docs/assets/readme/panel-usage.png)

**Agents** (auto-detected local tools & versions with config drift tracking)
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/panel-agents-dark.png" />
  <img src="./docs/assets/readme/panel-agents.png" alt="Agents" />
</picture>

**Model routing · Context inspection & Model pool**
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/gateway-session-dark.png" />
  <img src="./docs/assets/readme/gateway-session.png" alt="Session context breakdown" />
</picture>

![Model pool and routing groups](./docs/assets/readme/gateway-pool.png)

**Sessions** (cross-tool search, incremental Markdown handoff and one-click continue in original CLI)
![Sessions](./docs/assets/readme/panel-sessions.png)

**Extensions · Skills & MCP Router** (sync across 8 Agents, per-tool disabling and unified gateway hub)
![Skills](./docs/assets/readme/panel-skills.png)
![MCP Tools and Router](./docs/assets/readme/panel-mcp.png)

**Providers · Privacy masking · Settings**
![Providers](./docs/assets/readme/panel-providers.png)
![Privacy masking](./docs/assets/readme/panel-privacy.png)
![Settings](./docs/assets/readme/panel-settings.png)

</details>

---

## Modules & platform support

| Module | Summary |
| --- | --- |
| **Island** | Dark matte classic card & capsule styles, pull-out Bot Orb with 360° 3-deck wheel, smart follow, in-place right-click controls, inline connection drawer, up to 8 clones and live studio |
| **Providers** | Connect subscriptions, API keys and locally signed-in tools with unified quota & balance views |
| **Check-in** | Coupon cards for daily rewards, scheduled auto check-in, multi-account management and privacy masking |
| **Usage** | Overview, heatmap analysis and per-call logs with local/gateway scope filters, USD/CNY toggle, custom pricing and CSV export |
| **Sessions** | Search and inspect local transcripts read-only, incrementally compact into handoff Markdown, or continue in the original tool |
| **Automation** | Run, schedule or quota-resume local CLI tasks with per-account queueing and Skill/login checks |
| **Extensions** | Cross-tool Skills management (Git import, auto-backup) and MCP Tools (8-Agent sync, per-tool disable, MCP Router hub) |
| **Agent** | Auto-detect installed tools & versions; one-click wiring and snapshot restore for 14 built-in tools, custom tools and WSL |
| **Model routing** | Unified localhost gateway, vendor pool auto-rotation, routing groups, protocol conversion, middleware, context breakdown and LAN sharing |
| **Settings** | Appearance & zoom, proxy diagnostics, dedicated privacy masking, import/export, shared instructions/subagents, cost tuning advice and auto-updates |

- **Supported AI tools**: Claude Code, Codex, Gemini CLI, Grok, OpenCode, ZCode, Qoder / Qoder CN, WorkBuddy, Trae, Ollama, Croli, Antigravity CLI, Kimi Code, Pi, DeepSeek Harness, Qwen Code, plus custom OpenAI / Anthropic / Gemini compatible endpoints.
- **Supported quota providers**: Claude / Codex / Gemini official subscriptions, Zhipu GLM / Z.ai, Kimi, MiniMax, ZenMux, OpenCode Go, Grok, Ollama, Croli and `sub2api` / `new-api` / `one-api` gateways.
- **Boundaries**: local usage statistics and online quota checks are independent pipelines; Volcengine Ark requires a high-privilege control-plane AccessKey and is intentionally unsupported; unknown, unsupported and failed states are shown explicitly and never treated as zero; always rely on the capability hints shown in the app.

---

## Download & quick start

Download the latest build from [GitHub Releases](https://github.com/meilule/Jolu/releases/latest):

| Platform | File | Notes |
| --- | --- | --- |
| Windows 10 / 11 x64 | `Windows-x86_64-Setup.exe` | Installer with custom install folder and automatic in-app updates |
| Windows 10 / 11 x64 | `Windows-x86_64-Portable.zip` | Portable zip (requires WebView2) |
| macOS (ARM64 / x64) | `macOS-arm64.dmg` / `macOS-x86_64.dmg` | Unsigned; allow in System Settings on first launch |
| Linux x86_64 | `Linux-x86_64.AppImage` / `Linux-x86_64.deb` | — |

> Windows is the primary platform where features and acceptance checks are verified. macOS and Linux builds compile and install, but have not been systematically tested on real machines. Uninstalling preserves local data by default unless ticked on the confirmation page.

**Three steps to get started:**

1. **Launch**: the floating island appears automatically. Closing the main window keeps collection and automation running in the background; quit completely from the system tray.
2. **Connect accounts**: open **Providers → Import from local** to pick up signed-in tools, or add accounts via browser OAuth / API key.
3. **Tailor your flow**: choose Classic or Capsule on the **Island** page and enable smart follow (drag the Capsule Bot outward to detach the standalone Bot Orb & 360° wheel); turn on **Model routing** and wire tools in one click on the **Agent** page.

---

## Privacy & local-first design

- **Local storage**: statistics live in local SQLite (`%APPDATA%\dev.ningz.jolu\usage.db`) and preferences in `settings.json`, with no telemetry or cloud relay server.
- **Credential isolation**: API keys stay in the Rust backend, appear masked in the UI and never enter regular logs, CSV exports or diagnostics.
- **In-memory outbound masking**: when privacy masking is enabled, secrets and personal info are substituted before leaving localhost and restored on response; the map never touches disk and fails closed (`503`) if the engine is unavailable.
- **Reversible config edits**: every Agent, Skill and MCP write creates a backup first; unwiring restores original keys from your pre-wire snapshot without overwriting manual changes.

---

## FAQ

<details>
<summary>Why don't local tokens, island deltas and official quotas match exactly?</summary>

Each measures something different: local stats aggregate on-disk logs per platform, island deltas reflect fresh tokens in the current turn, and official quotas may include other devices or provider refresh lag. Local stats and online quotas are independent.

</details>

<details>
<summary>I can't find the island or main window—where did it go?</summary>

Left-click the system tray icon (check the overflow tray on Windows) to open the main window. On the **Island** page, ensure visibility is enabled and click **Reset position** if your monitor layout or scaling changed.

</details>

<details>
<summary>How do I dock the detached Bot Orb back into the Capsule, or keep it out of the way in games?</summary>

Drag the Bot Orb within ~60px of the Capsule to trigger the green magnetic recall halo and snap it home, double-click the orb, or click **Recall** under **Island → Capsule Studio → Bot Orb**. With **Edge auto-peek & hide in fullscreen apps** enabled, the orb tucks neatly against screen edges and yields automatically during fullscreen videos or games.

</details>

<details>
<summary>Why does the browser preview or static snapshot show different data?</summary>

Both `pnpm dev` and `pnpm snapshot` use synthetic example data for UI preview and never read real local credentials or usage logs.

</details>

<details>
<summary>How do I back up everything or move to another machine?</summary>

Settings import/export covers usage history and session titles only (no credentials). For a full backup, open the data folder from Settings, quit Jolu completely from the tray and copy the folder to a trusted location.

</details>

---

## Development

Stack: **Tauri 2 · Rust · React 19 · TypeScript · Vite · Tailwind CSS 4 · SQLite** (see [AGENTS.md](./AGENTS.md) for conventions).

```bash
pnpm install && pnpm --dir frontend install
pnpm dev              # Browser preview with synthetic demo data
pnpm tauri dev        # Desktop app with Rust backend and local data
pnpm --dir frontend typecheck && cargo test --manifest-path backend/Cargo.toml
```

<details>
<summary>Expand full commands, <code>jolu</code> CLI and project layout</summary>

```bash
# Build sanitized static snapshot and recapture README screenshots
pnpm snapshot
node scripts/dev/capture-readme-shots.mjs

# Architecture guards and frontend unit tests
node scripts/dev/check-frontend-architecture.mjs
node scripts/dev/check-backend-architecture.mjs
node --test frontend/src/lib/*.test.mjs frontend/src/hooks/*.test.mjs

# Build a local Windows NSIS installer (without signed updater artifacts)
pnpm tauri build --config '{"bundle":{"createUpdaterArtifacts":false}}'
```

**`jolu` CLI** (build from source with `cargo build --release --manifest-path backend/Cargo.toml --bin jolu_cli`; shares the desktop data directory):

```bash
jolu status                                     # Model routing overview and tool wiring
jolu tune --days 30                             # Cost tuning advice (read-only)
jolu claude run --model kimi/k2                 # Run Claude Code via model routing once without editing config
echo sk-... | jolu provider add custom my-gw --base-url https://… --protocol openai --model …
jolu group add main rotate kimi/k2 zcode/glm-5  # Create a routing group immediately
```

```text
jolu/
├─ frontend/    Multi-window React 19 frontend (ui / icons / motion / theme / views / components / hooks / lib / snapshot)
├─ backend/     Tauri 2 + Rust backend (22 unidirectional domain modules: commands / app / service / gateway / quota / ...)
├─ docs/        Design files (jolu-new.pen / Jolu.pen), README screenshots, brand assets & release rules
└─ scripts/     Snapshot & screenshot capture, icon tooling, architecture guards, release & acceptance scripts
```

See also [release versioning](./docs/release-versioning.md), [roadmap](./docs/plans/2026-10-21-jolu-development-roadmap.md) and [unverified integrations](./docs/todo/2026-10-22-unverified-integrations.md).

</details>

---

## Feedback, acknowledgments & license

- [Open an issue](https://github.com/meilule/Jolu/issues) (include version, OS and repro steps, and mask any credentials in screenshots/logs) · [Releases](https://github.com/meilule/Jolu/releases)
- Licensed under the [MIT License](./LICENSE); third-party protocol compatibility notices and font licenses are kept in [docs/licenses/](./docs/licenses/magpie-community-plugins.md) and [frontend/public/fonts/](./frontend/public/fonts/Inter-LICENSE.txt). Pull requests with clear problem descriptions and verification notes are welcome.
- **Acknowledgments**: Jolu's design for multi-agent discovery, unified gateway routing, and configuration interoperability drew inspiration from open-source projects including [Magpie](https://github.com/yetone/magpie) and [CC Switch](https://github.com/farion1231/cc-switch).

## Community

[linux.do](https://linux.do/) - A thriving developer community.

## Star History

<a href="https://www.star-history.com/?repos=meilule%2FJolu&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=meilule/Jolu&amp;type=date&amp;legend=top-left&amp;theme=dark" />
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=meilule/Jolu&amp;type=date&amp;legend=top-left" />
    <img alt="Jolu Star History" src="https://api.star-history.com/chart?repos=meilule/Jolu&amp;type=date&amp;legend=top-left" width="100%" />
  </picture>
</a>
