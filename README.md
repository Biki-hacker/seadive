<p align="center">
  <img src="assets/seadive_logo.png" alt="Seadive sailboat logo" width="170">
</p>

<h1 align="center">Seadive</h1>

<p align="center">
  <strong>A native Windows computer-use runtime, built in Rust.</strong><br>
  Observe the desktop, plan with your chosen AI provider, and execute validated actions locally.
</p>

<p align="center">
  <a href="https://github.com/Biki-hacker/seadive/actions/workflows/ci.yml">
    <img alt="CI" src="https://github.com/Biki-hacker/seadive/actions/workflows/ci.yml/badge.svg?branch=main">
  </a>
  <a href="https://github.com/Biki-hacker/seadive/releases/latest">
    <img alt="Latest release" src="https://img.shields.io/github/v/release/Biki-hacker/seadive?display_name=tag">
  </a>
  <a href="LICENSE">
    <img alt="Apache 2.0 license" src="https://img.shields.io/badge/license-Apache--2.0-blue.svg">
  </a>
  <img alt="Windows 11 x64" src="https://img.shields.io/badge/platform-Windows%2011%20x64-0078D4?logo=windows">
</p>

<p align="center">
  <a href="#download">Download</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="CONTRIBUTING.md">Contributing</a> ·
  <a href="SECURITY.md">Security</a>
</p>

---

> [!IMPORTANT]
> Seadive can interact with your desktop and files. Start with `--dry-run`, keep the
> default **Confirm** approval mode, and supervise every task. A validated plan is
> not a guarantee that an automated action is appropriate for your situation.

## What is Seadive?

Seadive is a local-first Windows computer-use agent—not a chatbot with unrestricted
shell access. You describe an objective; an optional AI provider can propose a
structured plan; Seadive validates the plan, applies local safety rules, asks for
approval when required, performs native Windows actions, and checks the result.

The **CLI/TUI** and **native desktop GUI** use the same in-process session and
execution core. There is no separate automation server or mandatory database
service.

### Highlights

- **Native desktop access:** Windows UI Automation (`IUIAutomationCacheRequest`
  prefetch), window discovery, persistent DXGI Desktop Duplication with Windows
  Graphics Capture fallback, built-in Windows OCR + optional
  `OmniParser-icon_detect` Set-of-Marks (`~3.08 MiB`), `SendInput` actuation with
  an independent custom virtual cursor overlay (`assets/cursor.png`), and
  post-action verification.
- **Fast, token-lean agent loop:** anchored hybrid DOM/UIA diffs with persistent
  `element_id`s, unchanged-screenshot skipping, `look_at_region` high-res ROI
  zoom, lane-parallel waves + local post-condition assertions
  (`assert_dom_change`, `assert_screen_change`, `assert_focus_changed`), and
  prompt prefix caching (static-top layout, Anthropic `cache_control`, OpenAI
  `prompt_cache_key`).
- **Task-scoped event awareness (0% idle CPU):** in-process `EventBus`
  (`tokio::sync::broadcast` + `watch`), task-scoped `SetWinEventHook` listeners,
  and CDP `MutationObserver` + `Network.enable` idle tracking—active only when
  needed and torn down on completion.
- **Two front ends:** `seadive.exe` provides CLI commands and an interactive
  Ratatui terminal UI; `seadive-gui.exe` provides the native desktop app (`wgpu`
  with automatic `glow` fallback).
- **Provider choice & thinking modes:** built-in presets for OpenAI, Google,
  Anthropic, OpenRouter, Groq, DeepSeek, Mistral, xAI, Together, and local
  Ollama (plus custom OpenAI-compatible endpoints), with provider- and
  model-specific thinking/reasoning depth controls.
- **Safety controls & overlays:** confirmation by default (persisted across
  restarts), typed and validated actions, always-on-top overlays with clickable
  **Yes / No / Turn Off** buttons and global hotkeys, `Esc×2` runtime abort,
  protected filesystem locations, cancellation, and an inspectable action
  history.
- **Browser and computer workflows:** pooled loopback-only Chrome DevTools
  Protocol integration, primary logged-in Chrome profile launching, scoped
  filesystem operations, and bounded process execution.
- **Local voice & self-updates:** push-to-talk and optional hands-free English
  speech recognition using CPU-based Moonshine + Silero VAD with local-only
  speculative pre-warming (TLS + shell/window caches on speech onset; zero LLM
  calls until utterance end) and a floating notch, plus SHA-256-verified GitHub
  Releases updates for both GUI and CLI.
- **Persistent history:** local SQLite task history and precondition-checked
  workflow replay.

## Download

Prebuilt releases target **Windows 11 x64**. No Rust toolchain is needed to run
the prebuilt binaries. Downloads are published on the
[GitHub Releases page](https://github.com/Biki-hacker/seadive/releases/latest):

| Download | What it is |
|---|---|
| [**Desktop app — `seadive-gui.exe`**](https://github.com/Biki-hacker/seadive/releases/latest/download/seadive-gui.exe) | Standalone native GUI |
| [**Command line — `seadive.exe`**](https://github.com/Biki-hacker/seadive/releases/latest/download/seadive.exe) | CLI and interactive terminal UI |
| [**Portable bundle — `seadive-portable.zip`**](https://github.com/Biki-hacker/seadive/releases/latest/download/seadive-portable.zip) | Both executables, example config, documentation, and license |
| [**Installer — `SeadiveSetup.exe`**](https://github.com/Biki-hacker/seadive/releases/latest/download/SeadiveSetup.exe) | Per-user installer with Start Menu shortcuts and optional CLI `PATH` entry |
| [SHA-256 checksums](https://github.com/Biki-hacker/seadive/releases/latest/download/SHA256SUMS.txt) | Verify downloaded release assets |

If a direct link is unavailable, open the
[latest release](https://github.com/Biki-hacker/seadive/releases/latest) and select
the asset you need. The portable ZIP and installer include both applications.

## Quick start

### 1. Install or extract

- **Installer:** download and run `SeadiveSetup.exe`. It installs per-user and does
  not require administrator privileges.
- **Portable:** extract `seadive-portable.zip` to a folder you own.
- **Standalone:** place `seadive.exe` and/or `seadive-gui.exe` in a convenient
  folder. Keep `seadive.exe` available if you want to use terminal commands.

Open the desktop app with `seadive-gui.exe`, or check the CLI from PowerShell:

```powershell
.\seadive.exe --version
.\seadive.exe doctor
```

### 2. Choose a provider

Seadive can inspect and control the local desktop without a cloud model, but
natural-language planning requires a configured compatible provider. You can use
a hosted provider or a local server such as Ollama/LM Studio.

The sample configuration is at
[`config.example.toml`](config.example.toml). To create a per-user configuration
without overwriting an existing one:

```powershell
$configDir = Join-Path $env:APPDATA "Seadive"
$configPath = Join-Path $configDir "config.toml"
New-Item -ItemType Directory -Force $configDir | Out-Null
if (-not (Test-Path $configPath)) {
    Copy-Item .\config.example.toml $configPath
}
```

Store provider credentials in **Windows Credential Manager**, not in the TOML
file. For example, enter an OpenAI-compatible API key at the prompt:

```powershell
$secureKey = Read-Host "Provider API key" -AsSecureString
try {
    $apiKey = [System.Net.NetworkCredential]::new("", $secureKey).Password
    $apiKey | .\seadive.exe credentials set-stdin --provider openai
}
finally {
    Remove-Variable apiKey, secureKey -ErrorAction SilentlyContinue
}
```

Then discover models and choose one:

```powershell
.\seadive.exe provider list
.\seadive.exe provider models openai
.\seadive.exe provider use openai --model "<model-id>"
.\seadive.exe credentials status --provider openai
```

Replace `<model-id>` with a model returned by `provider models`. See
[Configuration and providers](#configuration-and-providers) for local and custom
endpoints.

### 3. Preview a task, then run it

Use `--dry-run` to request and inspect a plan without executing its actions:

```powershell
.\seadive.exe ask "Open Notepad and tell me its window title" --dry-run
```

When the plan looks right, run the task in the default confirmation mode:

```powershell
.\seadive.exe ask "Open Notepad"
```

For the interactive terminal dashboard:

```powershell
.\seadive.exe ui
```

For the native desktop interface:

```powershell
.\seadive-gui.exe
```

## Interfaces and common commands

### CLI

| Command | Purpose |
|---|---|
| `seadive doctor` | Check configuration and runtime readiness |
| `seadive setup` | Run the interactive first-time setup wizard |
| `seadive windows` | List visible desktop windows |
| `seadive observe --capture` | Inspect the active window and optionally capture a frame |
| `seadive benchmark [--iterations N] [--capture]` | Measure native Windows operation latencies (P50/P95/P99) |
| `seadive ask "<instruction>" --dry-run` | Preview a structured plan without executing it |
| `seadive ask "<instruction>"` | Run an iterative task with the selected approval mode |
| `seadive ui` | Start the interactive terminal dashboard |
| `seadive provider list` / `provider models <provider>` | List providers and discover models |
| `seadive models [provider]` | List compatible chat/planning models from the active or specified provider |
| `seadive history` | Inspect recent tasks and action records |
| `seadive workflow list` | List saved workflows |
| `seadive vision status` / `vision download` | Inspect built-in Windows OCR and install optional `OmniParser-icon_detect` (`~3.08 MiB`) |
| `seadive voice status` / `download` / `transcribe <wav>` | Manage and benchmark the local CPU Moonshine model |
| `seadive update [--check]` | Check GitHub Releases and self-update `seadive.exe` |
| `seadive --help` | Show all commands and options |

Add `--json` to supported commands for machine-readable output. `ask` and `ui`
accept `--vision`, `--no-vision`, `--no-som`, `--cdp-port`, `--max-turns`, and
`--mode` (omitting `--mode` uses your last saved approval mode from
`config.toml`); `ui` also accepts `--hands-free` and `--setup`. The default turn
limit is `0` (unlimited); conservative no-progress guards remain active.

### Interactive TUI controls

| Key | Action |
|---|---|
| `Enter` | Submit a task; during a running task, provide steering input |
| `Up` / `Down` | Recall command history |
| `Y` / `N` | Approve or deny a pending action |
| `F1` | Open the first-run setup wizard |
| `F2` / `Ctrl+R` | Toggle push-to-talk recording |
| `F3` | Open Settings (approval/thinking mode, vision, STT, runtime, updates) |
| `F4` | Toggle visual screenshot capture |
| `F5` | Cancel the active task |
| `F6` | Cycle approval modes (saved automatically) |
| `F7` | Toggle hands-free voice mode |
| `F8` | Clear the screen annotation overlay |
| `F9` / `Ctrl+P` | Open the provider and model selector |
| `Esc` | Clear typed input, or exit when idle and input is empty |
| `Ctrl+Q` | Exit |

### Global overlay & notch shortcuts (work while unfocused / minimized)

| Shortcut | Active when | Action |
|---|---|---|
| `Ctrl+Alt+X` | Annotation overlay visible | Turn off annotation overlay |
| `Ctrl+Alt+Y` | Yes/No confirmation overlay visible | Approve (Yes) |
| `Ctrl+Alt+N` | Yes/No confirmation overlay visible | Deny (No) |
| `Ctrl+Alt+M` | Hands-Free notch visible | Toggle Mute |
| `Ctrl+Alt+P` | Hands-Free notch visible | Toggle Pause / Resume |
| `Ctrl+Alt+S` | Hands-Free notch visible | Stop active task / Hands-Free |
| `Ctrl+Alt+T` | Hands-Free notch visible | Toggle inline Type input |

Voice recognition uses the CPU-based `moonshine-medium-streaming-en` model
(paired with `silero_vad.onnx`, `~2.10 MiB`, downloaded automatically when
Hands-Free starts). It is not bundled with the executable; the Moonshine
download is about `192 MB` (`~289 MiB` unpacked on disk, `~336–338 MiB` RAM
delta while loaded; download/preload from `F3` Settings or `seadive voice
download`). Hands-free mode keeps the microphone active while explicitly
enabled—use `F7` or `Ctrl+Alt+S` to turn it off.

## Approval modes

The default mode on first launch is **Confirm**. Both CLI and GUI remember your
last selected mode in `%APPDATA%\Seadive\config.toml` under `[preferences]`.
You can override it per run with `--mode` for `ask` or `ui`, change it in `F3`
Settings, or cycle modes with `F6`.

| Mode | Behavior |
|---|---|
| `confirm` | Default. Prompts before modifying or consequential actions |
| `auto-ui` | Auto-approves UI/browser interactions; still prompts for file and process actions |
| `full-auto` | Skips confirmation prompts, but keeps validation, scope restrictions, audit records, and cancellation |
| `guide` | Shows an on-screen guide/overlay without injecting desktop input |

For example:

```powershell
.\seadive.exe ask "Open Notepad" --mode confirm
.\seadive.exe ask "Show me how to find Downloads" --mode guide
```

`full-auto` removes a human confirmation step; use it only when you understand the
task and its effects. No mode grants access to protected system or credential
locations.

## Configuration and providers

The default configuration file is `%APPDATA%\Seadive\config.toml`. Use
`--config <path>` to select another file. Non-secret settings include the active
provider, model, base URL, `thinking_mode` (`auto`, `off`, `minimal`, `low`,
`medium`, `high`, `xhigh` — filtered per provider and model), logging
preferences, data directory, optional additional filesystem roots, and shared
`[preferences]` (`approval_mode` and `auto_check_updates`).

Built-in provider presets include:

`openai` · `google` · `anthropic` · `openrouter` · `groq` · `deepseek` · `mistral`
· `xai` · `together` · `ollama`

Custom OpenAI-compatible providers can use remote **HTTPS** endpoints or local
loopback HTTP endpoints. Example for a local LM Studio-compatible server:

```powershell
.\seadive.exe provider add "LM Studio" `
  --base-url http://localhost:1234/v1 --no-auth --use
.\seadive.exe provider models "LM Studio"
```

Provider keys are read from Windows Credential Manager. Environment-variable
fallbacks are available for providers that need them, including `OPENAI_API_KEY`,
`GEMINI_API_KEY`, `ANTHROPIC_API_KEY`, and `SEADIVE_API_KEY`. Avoid putting
credentials in config files, shell history, screenshots, logs, or issue reports.

## Architecture

Seadive is a **single-process, modular Rust workspace**. The GUI and CLI/TUI share
`seadive-session`, the same orchestration and safety layers, and the same native
Windows integrations. There is no frontend-to-backend subprocess or IPC hop.
The desktop UI is built with `eframe`/`egui` using the `wgpu` renderer
(DirectX 12 native on Windows with Vulkan/GL/WARP fallback) and automatic `glow`
OpenGL fallback (`SEADIVE_GUI_RENDERER=wgpu|glow` overrides); its Console,
Activity, Workflows, Providers, and Settings views receive shared session events
and repaint on demand rather than polling continuously.

```mermaid
flowchart LR
    User[User]
    CLI[CLI and Ratatui TUI]
    GUI[Native desktop GUI]
    Session[seadive-session<br/>shared session controller]
    Agent[seadive-agent<br/>plan, execute, recover]
    Runtime[seadive-runtime<br/>schedule, cancel, timeout]
    Safety[seadive-safety<br/>validate, authorize, audit]
    Intelligence[seadive-intelligence<br/>provider adapters and plans]
    Perception[seadive-perception<br/>desktop observations]
    Windows[seadive-windows<br/>Win32, UIA, audio, OCR]
    Capture[seadive-capture<br/>Windows Graphics Capture]
    Actuation[seadive-actuation<br/>mouse, keyboard, verification]
    Browser[seadive-browser<br/>loopback CDP]
    Memory[seadive-memory<br/>SQLite history and workflows]

    User --> CLI
    User --> GUI
    CLI --> Session
    GUI --> Session
    Session --> Agent
    Agent --> Runtime
    Agent --> Safety
    Agent --> Intelligence
    Agent --> Perception
    Agent --> Actuation
    Agent --> Browser
    Agent --> Memory
    Perception --> Windows
    Perception --> Capture
    Actuation --> Windows
```

### Task lifecycle

1. **Observe:** gather pruned UIA/window state and loopback CDP DOM (with
   persistent `element_id`s); send anchored diffs when eligible and re-anchor
   periodically or on window/URL/error transitions. Capture pixels via DXGI/WGC
   only when needed, skipping unchanged PNGs and supporting `look_at_region`
   high-res crops.
2. **Plan:** optionally ask the configured provider for a typed, structured plan
   using static-prefix caching (`cache_control` / `prompt_cache_key`). Provider
   output is untrusted input.
3. **Validate and authorize:** validate action schemas, verification specs,
   targets, URLs, and filesystem scope; apply the selected approval policy.
4. **Execute:** run disjoint lanes in parallel and keep desktop/barrier steps
   ordered; capture lightweight pre-action baselines for `assert_dom_change`,
   `assert_screen_change`, and `assert_focus_changed`, halting sequential chains
   immediately on mismatch.
5. **Verify and record:** check post-conditions using task-scoped WinEvent/CDP
   hooks where applicable, recover within bounded safety limits, and persist
   task/action history locally.

### Measured performance snapshot

From [`docs/benchmarks/M6-baseline.md`](docs/benchmarks/M6-baseline.md)
(Windows 11 x64 release build, `Intel Core Ultra 7 255H`):

| Metric | Measured |
|---|---|
| Idle RAM (without local model) | `8.28 MiB` Working Set (`1.57 MiB` Private) |
| Idle CPU | `0.00%` (no background capture polling) |
| Local action dispatch | `P50 = 0.41 ms`, `P95 = 0.68 ms` |
| UIA shallow tree (`IUIAutomationCacheRequest`) | `P50 = 11.96 ms`, `P95 = 15.13 ms` |
| Primary monitor capture (DXGI / WGC reuse) | `P50 = 117.65 ms` |
| Moonshine Medium streaming finish (CPU-only) | `513 ms` post-speech (`716 ms` cold CLI / `0.094` RTF on `7.6 s` speech) |
| Silero VAD (`32 ms` frame, 1-thread CPU) | `138 µs` avg |

### Workspace crates

| Crate | Responsibility |
|---|---|
| `seadive-core` | Domain types, configuration, action/assertion validation, and typed errors |
| `seadive-telemetry` | Structured logging and tracing |
| `seadive-windows` | Win32 integration, UIA, task-scoped `WinEventWatcher`, Credential Manager, audio, virtual cursor, OCR, and `Esc×2` abort |
| `seadive-capture` | Persistent DXGI Desktop Duplication with Windows Graphics Capture fallback |
| `seadive-perception` | Desktop observations, screen analysis, and tight bbox frame diffing |
| `seadive-actuation` | Validated `SendInput` mouse/keyboard input and post-action verification |
| `seadive-safety` | Permissions, approval policies, action fingerprints, redaction, and audit records |
| `seadive-runtime` | Single-active-task scheduling, timeouts, cancellation, and in-process `EventBus` (`broadcast` + `watch`) |
| `seadive-intelligence` | Provider adapters, prefix caching, `ElementAnchorState` diffs, schema validation, SoM, and local Moonshine/Silero VAD |
| `seadive-browser` | Pooled loopback-only CDP client with `MutationObserver` and `Network.enable` idle tracking |
| `seadive-memory` | Bundled SQLite database, migrations, history, icon labels, and workflow storage |
| `seadive-agent` | Lane-parallel orchestration, execution, assertion baselines, ROI vision, recovery, and workflow replay |
| `seadive-session` | UI-independent session, provider, credential, voice (with local speculative pre-warm), and persistence services |
| `seadive-cli` | `seadive` commands and Ratatui terminal interface |
| `seadive-gui` | `seadive-gui`, the native desktop interface |

Further design rationale is documented in [`SPEC.md`](SPEC.md),
[`docs/ADR/`](docs/ADR/), and
[`docs/benchmarks/M6-baseline.md`](docs/benchmarks/M6-baseline.md).
The GUI's visual language, motion, component library, and screen structure are
documented in [`docs/design/`](docs/design/).

## Safety and privacy

Seadive can read visible UI information and perform desktop actions within its
configured scope. Keep these points in mind:

- **Preview first:** use `--dry-run` and the default `confirm` mode for new tasks.
- **Review provider data:** when a remote model is selected, relevant compact UI
  or browser context—and screenshots when vision is enabled—may be sent to that
  provider. Check the provider's privacy terms before use.
- **Credentials stay local:** provider secrets are stored in Windows Credential
  Manager or supplied through supported environment variables; they should not
  be placed in TOML or SQLite.
- **Protected paths:** operating-system, program-installation, boot, credential,
  and Seadive data/model locations are blocked from filesystem operations.
- **No unrestricted shell:** process execution uses a selected executable and
  validated argument list rather than expanding model-generated shell text.
- **Local browser debugging:** CDP connects to loopback addresses only. Do not
  expose a browser debugging port to the network.
- **Stop when needed:** use `F5` in the TUI, double-tap `Esc` (`Esc×2`) while a
  task runs, or cancel the task from the GUI.

These safeguards reduce risk; they do not make automated desktop use risk-free.

## Build from source

### Requirements

- Windows 11 x64
- The stable MSVC Rust toolchain configured by [`rust-toolchain.toml`](rust-toolchain.toml)
- Visual Studio 2022 Build Tools with **Desktop development with C++**
- Windows 11 SDK
- Inno Setup 6 only if you want to build the installer

### Build, check, and test

```powershell
git clone https://github.com/Biki-hacker/seadive.git
Set-Location seadive

cargo build --release --workspace
.\scripts\check.ps1
.\scripts\test.ps1
```

Package the portable archive and installer into the ignored `dist\` directory:

```powershell
.\scripts\package.ps1
```

If Inno Setup is not installed, build only the portable archive:

```powershell
.\scripts\package.ps1 -SkipInstaller
```

The test suite includes Windows-specific integration tests. Tests that require
live provider credentials, optional local models, audio hardware, or an
interactive desktop are gated and are not required for the default test run.

## Project documentation

- [`SPEC.md`](SPEC.md) — product and technical specification
- [`docs/ADR/README.md`](docs/ADR/README.md) — architecture decision records
- [`docs/RELEASE_NOTES.md`](docs/RELEASE_NOTES.md) — current release notes
- [`docs/benchmarks/M6-baseline.md`](docs/benchmarks/M6-baseline.md) — performance methodology and results
- [`PLAN.md`](PLAN.md) — development milestones and project handover history
- [`AGENT.md`](AGENT.md) — engineering and automated-contributor guidance
- [`config.example.toml`](config.example.toml) — sample configuration

## Contributing

Bug reports, thoughtful feature proposals, and pull requests are welcome. Read
[`CONTRIBUTING.md`](CONTRIBUTING.md) before making a change. Please do not include
API keys, personal screenshots, database files, or unredacted logs in public
issues.

## License

Seadive is licensed under the [Apache License 2.0](LICENSE).
Copyright © 2026 Souvik Dhara. Third-party dependencies and model assets may have
their own licenses and terms.
