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
  <a href="#onboarding--screenshots">Onboarding &amp; Screenshots</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="CONTRIBUTING.md">Contributing</a> ·
  <a href="SECURITY.md">Security</a>
</p>

<p align="center">
  <img src="assets/onboarding-gui.gif" alt="Seadive desktop GUI first-run onboarding walkthrough: Welcome & Safety, Connect Provider, Local Components, and Command Center" width="880">
</p>
<p align="center">
  <sub>Real Windows capture of <code>seadive-gui.exe</code> first-run onboarding (Step 1 → Step 2 → Step 3 → Command Center) running on an isolated blank profile.</sub>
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
- **Safety controls & CPU-only overlays:** confirmation by default (persisted
  across restarts), typed and validated actions, sparse multi-surface
  click-through overlays (`Direct2D` software + `DirectWrite` + sanitized static
  `resvg` SVG primitives, spotlight cutouts, TTL expiry, and window anchors)
  with selective `WDA_EXCLUDEFROMCAPTURE` isolation, a bottom-right
  **AI Overlay · Turn Off** pill for drawing tasks, **Yes / No / Turn Off**
  buttons and global hotkeys, `Esc×2` runtime abort, protected filesystem
  locations, cancellation, and an inspectable action history.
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
- **MCP server *(under development)*:** stdio MCP server (`seadive mcp`) is
  actively being built to connect Seadive directly with Claude Code, Codex,
  Cursor, and other MCP hosts.

### Why Seadive?

Seadive is **not** trying to clone OpenAI Skydive. Its bet is simple: a
purpose-built, native Rust Windows runtime with smarter perception and token
discipline delivers **high speed, high accuracy, and tiny operating cost**—even
on modest hardware and budget models.

- **Engineered to run circles around brute-force loops:**
  - `8.28 MiB` idle RAM (`1.57 MiB` private) and `0.00%` idle CPU—zero
    background capture polling.
  - `0.41 ms` P50 local action dispatch, `11.96 ms` P50 UIA prefetch, and
    `117.65 ms` P50 DXGI/WGC primary capture.
  - Anchored hybrid UIA/DOM diffs + unchanged-frame gating skip
    **`61.4%–64.9%`** of screenshots, while static-prefix caching hits
    **`79.4%–79.7%`** on Sarvam `deepseekv4.1-flash-1214`—delivering
    **`100.0%` Smoke Clean Pass@1** (`12/12`) and **`73.3%` Full Clean Pass@1**
    (`44/60`) on a free-tier budget model (see [`BENCHMARKS/README.md`](BENCHMARKS/README.md)).

- **Why turn-based instead of Realtime / full-duplex audio + screen streaming?**
  Continuous live streaming bills you for microphone audio and video frames
  *even during silence*, while keeping encoders and sockets permanently warm.
  Published live-streaming estimates run **`$0.63–$3.08/hr`** (`$5.04–$24.63`
  per 8-hour day) for Gemini Live and **`~$1.33/hr`** (`~$10.61` per 8-hour
  day) for OpenAI Realtime 2.1. On Seadive's turn-based cached loop, an **entire
  60-task real-world benchmark suite** cost **`$0.2511` (Clean) / `$0.2604`
  (STT)**—just **`$0.0093` per passed STT task**—with far lower CPU, battery,
  and network overhead.

- **Why Windows-first?**
  Worldwide desktop/laptop OS market share stands at **76% Windows**, **16.10%
  macOS**, **6.12% Linux**, and **1.78% ChromeOS** (StatCounter late-2026
  baseline). macOS already has OpenAI Skydive and several open-source options,
  so Seadive focuses first on getting Windows deeply native and fast—with
  **Linux**, **macOS**, and **Android** planned next.

- **Why English-only UI & STT—and why Moonshine Medium?**
  English is the universal cross-country working language, and OS controls,
  website/app names, DOM labels, CLI tools, and system diagnostics are
  overwhelmingly English-first—maximizing both STT accuracy and LLM grounding.
  **Moonshine Medium Streaming (`en`)** uses a true 50 Hz streaming encoder with
  linear `O(T)` compute (no fixed 30-second padding chunks like Whisper),
  beating **Whisper Large-v3 (1.5B)** on published Open ASR English WER at **6×
  fewer parameters** and a fraction of Parakeet's footprint:

| Model | Params | Footprint (disk) | Avg English WER | Architecture |
| --- | ---: | --- | ---: | --- |
| **Moonshine Medium Streaming (`en`)** | **245M** | **`~192 MB` dl** (`289 MiB` ONNX) | **6.65%** | **True streaming 50 Hz, zero 30 s padding** |
| Whisper Small | 244M | `~480 MB` FP16 / `~960 MB` FP32 | ~8.59% | Fixed 30 s padded chunks |
| Whisper Large-v3 Turbo | 809M | `~1.6 GB` FP16 | ~7.0–7.8% | Fixed 30 s padded chunks |
| Whisper Large-v3 | 1.5B | `~3.0 GB` FP16 | ~7.44% | Fixed 30 s padded chunks |
| NVIDIA Parakeet TDT 0.6B | ~600M | `~1.2 GB` FP16 / `~2.3 GB` FP32 | ~4.5–6.5% | FastConformer TDT (larger RAM/disk) |

  Inside Seadive, Moonshine is tuned specifically for **Intel (hybrid P+E), AMD
  (Zen / Dual-CCD / X3D), and x86 CPUs** via `GetSystemCpuSetInformation`
  LLC-domain thread pinning, MMCSS audio thread elevation, `Level3` ORT pooling
  with spin control, and adaptive `hw_profile.json` tiering—achieving **`513 ms`
  post-speech finish** (`0.094` RTF), **`138 µs` Silero VAD**, `~336 MiB` active
  RAM delta, and **`0.00%` idle CPU** so low-end through high-end PCs stay
  responsive. *(Note: Parakeet TDT 0.6B posts lower batch WER at ~2.5× the
  parameters and ~4–6× the download size; WER figures reflect published Open ASR
  / model-card benchmarks.)*

## Onboarding & Screenshots

Both `seadive-gui.exe` and `seadive.exe ui` share the same 3-step first-run onboarding flow and the same DPAPI-encrypted `keys.dpapi` credential store. No API keys, user data, or telemetry are bundled.

### Desktop GUI (`seadive-gui.exe`)

| Step | Screen | What you configure |
| :---: | --- | --- |
| **1 of 3** | **Privacy, Theme & Safety** ([screenshot](assets/screenshots/gui-onboarding-1-welcome.png)) | Review local-first guarantees (`keys.dpapi`, never written to `config.toml`), choose **System / Light / Dark** theme, and pick the default approval mode (**Confirm** recommended). |
| **2 of 3** | **Connect an AI Provider** ([screenshot](assets/screenshots/gui-onboarding-2-provider.png)) | Pick from 10 built-in presets (OpenAI, Google Gemini, Anthropic, OpenRouter, Groq, DeepSeek, Mistral, xAI, Together, Ollama) or add a **+ Custom URL**, enter an API key (saved via Windows DPAPI), choose a model or click **Fetch /models**, or pick **Configure Later**. |
| **3 of 3** | **Voice, Vision & Ready** ([screenshot](assets/screenshots/gui-onboarding-3-ready.png)) | Verify your active configuration, inspect **Windows OCR** (built-in, Ready), optionally download **Moonshine Medium STT** (`~257 MiB` offline CPU voice) and **Icon Detection ONNX** (`~3 MiB` Set-of-Marks), then click **Start Using Seadive**. |

<table>
  <tr>
    <td colspan="2" align="center">
      <img src="assets/screenshots/gui-console.png" alt="Seadive GUI Command Center maximized in Warm Alabaster light theme"><br>
      <sub><strong>Command Center</strong> (Light — Warm Alabaster, full screen)</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="assets/screenshots/gui-providers.png" alt="Seadive GUI Providers view in light theme"><br>
      <sub><strong>Providers</strong> — presets, custom endpoints, multi-key store</sub>
    </td>
    <td width="50%" align="center">
      <img src="assets/screenshots/gui-settings.png" alt="Seadive GUI Settings view in light theme"><br>
      <sub><strong>Settings</strong> — theme, motion, approval mode, vision, voice</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="assets/screenshots/gui-history.png" alt="Seadive GUI Activity history view in light theme"><br>
      <sub><strong>Activity</strong> — searchable SQLite task timeline</sub>
    </td>
    <td width="50%" align="center">
      <img src="assets/screenshots/gui-workflows.png" alt="Seadive GUI Workflows view in light theme"><br>
      <sub><strong>Workflows</strong> — precondition-checked replay</sub>
    </td>
  </tr>
</table>

### Terminal UI (`seadive.exe ui`)

Run `seadive.exe ui --setup` (or press `F1` anytime inside the dashboard) for the keyboard-driven 3-step setup wizard:

<p align="center">
  <img src="assets/onboarding-tui.gif" alt="Seadive TUI first-run setup wizard animation: Step 1 safety mode, Step 2 provider selection, Step 3 API key and local components, and main dashboard" width="880">
</p>

| Step | Screen | Keys |
| :---: | --- | --- |
| **1 of 3** | **Default Safety Approval Mode** ([screenshot](assets/screenshots/tui-setup-1.png)) | `1–4` / `Up`/`Down` to choose `Confirm`, `Auto-UI`, `Guide`, or `Full-Auto`; `Enter` to continue; `Esc` to skip. |
| **2 of 3** | **Select Provider** ([screenshot](assets/screenshots/tui-setup-2.png)) | `Up`/`Down` through the 10 presets, `Ollama (Local)`, or `+ Add Custom`; `Enter` to advance. |
| **3 of 3** | **API Key, Model ID & Local Components** ([screenshot](assets/screenshots/tui-setup-3.png)) | `Tab`/`Up`/`Down` between API key (saved to `keys.dpapi`), Model ID, **Windows OCR**, **Moonshine Medium STT**, and **Icon Detection ONNX**; `Enter` saves or downloads. |

<table>
  <tr>
    <td width="50%" align="center">
      <img src="assets/screenshots/tui-dashboard.png" alt="Seadive TUI idle dashboard in Windows Terminal"><br>
      <sub><strong>Interactive Dashboard</strong> (<code>seadive ui</code>)</sub>
    </td>
    <td width="50%" align="center">
      <img src="assets/screenshots/tui-settings.png" alt="Seadive TUI F3 Settings modal"><br>
      <sub><strong>Settings Modal</strong> (<code>F3</code>) — approval, thinking, vision, voice</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center">
      <img src="assets/screenshots/tui-providers.png" alt="Seadive TUI F9 Providers modal" width="65%"><br>
      <sub><strong>Providers Modal</strong> (<code>F9</code> / <code>Ctrl+P</code>) — presets, key management, custom URLs</sub>
    </td>
  </tr>
</table>

---

## Benchmarks

Seadive tracks **two separate benchmark layers** — end-to-end model evaluation via `seadive-bench` and native Windows runtime latency:

### 1. Real-world model benchmark (`seadive-bench` v1)

<p align="center">
  <a href="BENCHMARKS/README.md">
    <img src="BENCHMARKS/assets/fig1-headline-accuracy.svg" alt="Seadive-Bench v1 Headline Accuracy: Sarvam deepseekv4.1-flash-1214 vs Google gemini-3.5-flash-lite" width="100%">
  </a>
</p>

- **[`BENCHMARKS/README.md`](BENCHMARKS/README.md)** — Full 8-run head-to-head publish report (`smoke` `n=12` and `full` `n=60`, both Clean and `stt_realistic` speech-to-text tracks) comparing **Sarvam AI `deepseekv4.1-flash-1214`** vs **Google AI `gemini-3.5-flash-lite`** (free tier, peak hours over mobile hotspot, Dec 24, 2026), covering Pass@1, SBI, STT robustness retention, domain/tier heatmaps, live web resilience, prompt caching, cost-per-success, TTFA/retries, and failure taxonomy.
- **[`BENCHMARKS/TEST_CASES.md`](BENCHMARKS/TEST_CASES.md)** — Complete 60-task benchmark catalog across 6 workforce domains (`fin`, `dev`, `web`, `win`, `adm`, `vis`), 4 difficulty tiers (`T1`–`T4`), 48 offline + 12 live public web tasks, and **94 weighted deterministic assertions** executed by `evaluator.rs` with zero LLM-as-a-judge calls.

### 2. Native Windows runtime baseline

See [`docs/benchmarks/M6-baseline.md`](docs/benchmarks/M6-baseline.md) and the [Measured performance snapshot](#measured-performance-snapshot) below for idle RAM/CPU, UIA prefetch, DXGI/WGC capture, and Moonshine/Silero VAD timings.

---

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

> [!NOTE]
> **Windows code signing is in progress.** Until Authenticode signing is
> finalized, Windows SmartScreen may show a **“Windows protected your PC”**
> prompt with a **Don't run** button on fresh downloads:
> 1. Verify the file's SHA-256 hash against [`SHA256SUMS.txt`](https://github.com/Biki-hacker/seadive/releases/latest/download/SHA256SUMS.txt).
> 2. Click **More info** inside the SmartScreen dialog.
> 3. Confirm the app name matches the official Seadive release asset, then click **Run anyway**.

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

- [`PRODUCT.md`](PRODUCT.md) — feature matrix, CLI commands, and numbered product invariants
- [`SECURITY.md`](SECURITY.md) — outbound data matrix, local storage/ACLs, OWASP Agentic (`ASI01–ASI10`) mapping, and honest limits
- [`DESIGN.md`](DESIGN.md) — GUI design tokens, WCAG contrast guarantees, and automated token checks
- [`ACCESSIBILITY.md`](ACCESSIBILITY.md) — keyboard navigation, DPI/motion/UIA support, and known limitations
- [`ROADMAP.md`](ROADMAP.md) — completed baseline and prioritized next steps
- [`SPEC.md`](SPEC.md) — product and technical specification
- [`docs/ADR/README.md`](docs/ADR/README.md) — architecture decision records
- [`docs/RELEASE_NOTES.md`](docs/RELEASE_NOTES.md) — current release notes
- [`BENCHMARKS/README.md`](BENCHMARKS/README.md) — `seadive-bench` v1 model & provider publish report (8-run head-to-head scorecard)
- [`BENCHMARKS/TEST_CASES.md`](BENCHMARKS/TEST_CASES.md) — complete 60-task `seadive-bench` catalog and deterministic pass criteria
- [`docs/benchmarks/M6-baseline.md`](docs/benchmarks/M6-baseline.md) — native Windows performance methodology and results
- [`PLAN.md`](PLAN.md) — development milestones and project handover history
- [`AGENTS.md`](AGENTS.md) / [`AGENT.md`](AGENT.md) — engineering and automated-contributor guidance
- [`GOVERNANCE.md`](GOVERNANCE.md) — review model and maintainer roles
- [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) — community standards
- [`llms.txt`](llms.txt) · [`SKILL.md`](SKILL.md) — AI-readable project index and agent skill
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
