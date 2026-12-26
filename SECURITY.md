# Security and Privacy Policy

Seadive is a native Windows computer-use runtime that can observe visible windows, capture screenshots when enabled, listen to microphone input when voice modes are explicitly started, read/write scoped local files, run bounded child processes, connect to local Chromium debugging ports, and send compact context to an AI provider you configure. Because desktop control carries real local consequences, any bug that lets Seadive act beyond its validated boundary or expose private data is a security issue even without a remote attacker.

> [!IMPORTANT]
> Start with `seadive ask "<task>" --dry-run`, keep the default **Confirm** approval mode while learning a workflow, and supervise active tasks. Validation reduces risk; it does not make automated desktop control risk-free.

---

## Reporting a vulnerability

Report suspected vulnerabilities privately rather than publishing exploit details in a public issue, pull request, or discussion:

- **Preferred:** use **Security → Report a vulnerability** on the repository if GitHub private vulnerability reporting is enabled.
- **Fallback:** contact the maintainer through the repository owner's GitHub profile (`Biki-hacker`) and request a private reporting channel.

Include:

- Seadive version (or commit SHA), Windows version/build, and interface used (`seadive.exe` CLI/TUI or `seadive-gui.exe`).
- Minimal reproduction steps using synthetic data only.
- What Seadive did, what it should have done, and the expected impact.

Remove API keys, personal screenshots, `seadive.db*`, `keys.dpapi`, `gui-crash.log`, and unredacted logs before sharing diagnostics. If you believe an API key was exposed, revoke it directly at the provider. Security reports are reviewed on a best-effort basis; please allow time for triage and coordinated disclosure.

What counts as a security report:

- An action executes without required approval, bypasses `confirm` / `auto-ui` / `guide`, or continues after `Esc×2`, `F5`, or **Stop**.
- Filesystem validation allows escape outside configured roots, through symlinks/junctions/ADS, or into protected Windows/program/credential/Seadive paths.
- A non-loopback CDP endpoint or disallowed remote `http://` provider URL is accepted.
- Secret values (`keys.dpapi` plaintext, API keys, Bearer tokens) leak into logs, SQLite history, UI/JSON output, or unintended hosts.
- Self-updater accepts a mismatched SHA-256 or swaps an unintended binary.

---

## Three separate privacy statements

Do not conflate these guarantees:

1. **No built-in background analytics or crash uploader.** Seadive has no telemetry beacon or automatic crash-report upload. Optional network activity occurs only for configured AI providers, explicit model downloads, optional GitHub Releases update checks (`[preferences].auto_check_updates`, default `true`), and URLs/browser navigation requested by a task.
2. **Operational logs and redaction.** Seadive applies prefix/assignment redaction (`redact_secrets_cow` in `crates/seadive-safety/src/lib.rs`) for recognized markers (`Bearer ...`, `sk-...`, `api_key`, `apikey`, `secret`, `secret_key`, `private_key`, `token`, `password`, `passwd`) before storing audit/history text and before formatting several tool outputs. This does **not** strip arbitrary unlabelled sensitive text (for example, a bare password, card number, or private message typed via `TypeText`).
3. **Local persistence.** Task history, action records, workflow definitions, icon labels, GUI preferences, DPAPI-encrypted keys, optional downloaded models, a Chrome automation profile, and crash logs may remain on disk until deleted (see [Where data lives on disk](#where-data-lives-on-disk)).

---

## What leaves your computer?

### By command and mode

| Command / mode | Outbound destination | Payload | When sharing stops / fallback |
| --- | --- | --- | --- |
| `doctor`, `windows`, `observe`, `benchmark`, `history`, `workflow list/show/delete` | None | Local desktop, SQLite, and config inspection only | Strictly local (no network calls) |
| `ask --dry-run` | Configured AI provider endpoint | Instruction, compact UIA/window/CDP context, optional screenshot (if vision enabled) | Stops after returning the validated plan; executes zero desktop actions |
| `ask`, `ui`, `seadive-gui.exe` (task execution) | Configured AI provider endpoint | Instruction, anchored UIA/DOM diffs or snapshots, recent action results, optional DXGI/WGC screenshots / `look_at_region` ROI crops (when vision enabled), and Set-of-Marks metadata | Stops on completion, error, `F5`, `Esc×2`, **Cancel/Stop**, or turn budget limit. No silent failover to another provider |
| `ui --hands-free` / Push-to-Talk (`F2`, `Ctrl+R`, `F7`) | Audio stays **local** (CPU Moonshine + Silero VAD); final transcript goes to configured AI provider | Microphone PCM never leaves the machine; only the finalized utterance text (plus desktop context) is sent to the active LLM after speech ends | Speculative pre-warm on speech onset performs local cache/TLS warming only (zero LLM calls until utterance end). Stop with `F7`, `Ctrl+Alt+S`, or closing the app |
| `provider models <p>` / `models [p]` | Selected provider's `/models` endpoint | Authenticated HTTP GET (uses stored key if required; omits auth for no-auth/loopback servers) | One-shot request with timeout |
| `voice download` / Hands-Free VAD auto-download | `https://download.moonshine.ai/model/...` and `https://raw.githubusercontent.com/snakers4/silero-vad/...` | HTTPS GET only (no user data; CDN/GitHub sees your IP address) | Stops on completion or cancel. Silero VAD verifies pinned SHA-256; Moonshine checks file completeness and minimum byte sizes |
| `vision download` | `https://huggingface.co/onnx-community/OmniParser-icon_detect/...` | HTTPS GET only (Hugging Face sees your IP address) | One-shot download; size-checked (no pinned SHA-256 yet) |
| `update [--check]` / startup auto-check | `https://api.github.com/repos/Biki-hacker/seadive/releases/latest` and GitHub Release asset URLs | HTTPS GET with `User-Agent: seadive/<version>` (no prompts, keys, settings, or screenshots; GitHub sees your IP address) | Disable auto-check via `[preferences].auto_check_updates = false`. Installed binaries are verified against `SHA256SUMS.txt` |
| CDP browser integration (`--cdp-port`, default `9222`) | Loopback only (`http://127.0.0.1:<port>`, `ws://` loopback) | Reads/controls pages in the attached Chrome instance. Page data read for planning may then be sent to your configured AI provider | Non-loopback CDP endpoints are rejected (`crates/seadive-browser/src/lib.rs`). Set `--cdp-port 0` to disable |
| `guide` approval mode | Configured AI provider endpoint (same observation/plan context) | Draws local click-through overlays only; injects zero desktop input | Stops on completion, `F8`, `Ctrl+Alt+X`, `F5`, or `Esc×2` |

### Built-in provider endpoints and transport rules

| Preset ID | Default base URL | Native transport note |
| --- | --- | --- |
| `openai` | `https://api.openai.com/v1` | OpenAI-compatible HTTP (`rustls`) |
| `google` | `https://generativelanguage.googleapis.com/v1beta/openai` | Also uses native Gemini SSE streaming (`.../v1beta/models/{model}:streamGenerateContent?alt=sse`) |
| `anthropic` | `https://api.anthropic.com/v1` | Uses `https://api.anthropic.com/v1/messages` |
| `openrouter` | `https://openrouter.ai/api/v1` | Routes to upstream provider selected by model ID (OpenRouter + upstream receive context) |
| `groq` | `https://api.groq.com/openai/v1` | OpenAI-compatible HTTP (`rustls`) |
| `deepseek` | `https://api.deepseek.com/v1` | OpenAI-compatible HTTP (`rustls`) |
| `mistral` | `https://api.mistral.ai/v1` | OpenAI-compatible HTTP (`rustls`) |
| `xai` | `https://api.x.ai/v1` | OpenAI-compatible HTTP (`rustls`) |
| `together` | `https://api.together.xyz/v1` | OpenAI-compatible HTTP (`rustls`) |
| `ollama` | `http://localhost:11434/v1` | Loopback local HTTP by default (no data leaves host if server is local) |
| Custom provider | User-supplied | Remote endpoints **must** use `https://`. Plain `http://` is accepted **only** for `localhost`, `127.0.0.1`, or `[::1]` |

Transport caveats (verified against current code):

- TLS uses `reqwest` with `rustls` (no `danger_accept_invalid_certs`).
- **Redirects:** `shared_http_client()`, `download_http_client()`, and `updater_client()` currently use `reqwest`'s default redirect policy rather than `redirect::Policy::none()`. Only CDP discovery sets `.no_proxy()`.
- **No realtime voice/screen streaming:** Seadive is currently turn-based; it does not stream live microphone audio or continuous video to Gemini Live or OpenAI Realtime.
- **Credentials discrepancy (documented honestly):** `seadive-session`'s runtime key resolver (`resolve_keys_for_provider_at` in `crates/seadive-session/src/providers.rs`) reads enabled API keys **strictly from `keys.dpapi`** beside `config.toml` and does **not** fall back to Windows Credential Manager or environment variables. Legacy `seadive-windows/src/credentials.rs` (`CredWriteW`/`CredReadW`) and older docs in `README.md`/`config.example.toml` still reference Credential Manager / env vars; treat `keys.dpapi` as the active runtime credential store.

---

## Where data lives on disk

Paths use Windows per-user folders unless overridden with `--config <path>` or `--data-dir <path>` (`[paths].data_dir`).

| Path | Contents | Protection / ACL / encryption |
| --- | --- | --- |
| `%APPDATA%\Seadive\config.toml` | Active provider, preset, model ID, `base_url`, `timeout_ms`, `max_retries`, `vision_enabled`, `thinking_mode`, `fs_roots`, `approval_mode`, `auto_check_updates`, custom provider metadata | Plaintext TOML (no API keys stored here). Protected from agent filesystem actions by `is_protected_system_path` |
| `%APPDATA%\Seadive\keys.dpapi` | Named API keys per provider in priority order (enabled/disabled flags) | Encrypted for the current Windows user via **DPAPI** (`CryptProtectData` / `CRYPTPROTECT_UI_FORBIDDEN` in `crates/seadive-windows/src/dpapi.rs`). Replaced atomically via `.dpapi.tmp.<pid>`. Inherits Windows user-profile ACLs (no custom explicit DACL rewrite) |
| `%APPDATA%\Seadive\gui-prefs.json` | Theme, motion mode, sidebar state, raw-log toggle, Mica flag, onboarding completion, `wgpu` fallback version | Plaintext JSON (presentation preferences only) |
| `%APPDATA%\Seadive\seadive.db` (`-wal`, `-shm`) | Sessions, tasks, action records, approvals, workflows, workflow steps, icon dHash labels, telemetry counters | Bundled SQLite (`WAL` mode, `foreign_keys = ON`, parameterized queries, `PRAGMA integrity_check` helper). No screenshots stored by default. Secret marker redaction applied on recorded strings, **not** full typed-text stripping |
| `%LOCALAPPDATA%\Seadive\hw_profile.json` | CPU brand string, total RAM, ISA feature flags, thread counts, measured decoder speed, recommended Moonshine tier | Plaintext JSON (local hardware telemetry only; never uploaded) |
| `%LOCALAPPDATA%\Seadive\gui-crash.log` | GUI panic / crash diagnostics | Plaintext log file (falls back to `%TEMP%\seadive-gui-crash.log` if `LOCALAPPDATA` is unset) |
| `%LOCALAPPDATA%\Seadive\chrome-profile\` | Persistent Chrome profile directory used when Seadive launches a browser for CDP automation | Standard Chromium profile storage (cookies, sessions, history for that automation profile) |
| `%LOCALAPPDATA%\Seadive\models\` (or `<data_dir>\models\`) | Optional `moonshine-medium-streaming-en` / `small`, `silero_vad_16k_op15.onnx`, `OmniParser-icon_detect/model_int8.onnx` | Local read-only ONNX weights. Overridable via `SEADIVE_MOONSHINE_MODEL_DIR`, `SEADIVE_SILERO_VAD_MODEL`, `SEADIVE_ICON_DETECT_MODEL` |
| `%TEMP%\seadive-bench-sandbox\` | Disposable benchmark sandbox and `_chrome-profile` created only when running `seadive-bench` | Temporary local test data |
| Windows Credential Manager (`Seadive/<Provider>/api_key`) | Legacy generic credential API (`CRED_PERSIST_LOCAL_MACHINE`) in `crates/seadive-windows/src/credentials.rs` | OS-managed per-user vault (not read by `seadive-session`'s `keys.dpapi` resolver) |

Both `%APPDATA%\Seadive` and `%LOCALAPPDATA%\Seadive` are blocked from Seadive's own agent filesystem tools (`is_protected_system_path` in `crates/seadive-agent/src/system.rs`). On uninstall, `scripts/installer/seadive.iss` prompts whether to **Keep user data** (safe default for silent uninstalls) or **Delete everything**.

### Memory clearing

Seadive does **not** currently depend on `zeroize`. API keys decrypted from `keys.dpapi` remain in ordinary Rust `String`/`Vec<u8>` heap allocations until dropped and reclaimed by the allocator. `LocalFree` frees Win32 DPAPI output buffers promptly via `LocalAllocGuard` (`crates/seadive-windows/src/dpapi.rs`).

---

## Stop rules, approval modes & safety boundaries

| Control | Behavior |
| --- | --- |
| `confirm` (default) | Prompts before every `Modifying` and `Consequential` action; `Read` and `Reversible` run automatically (`crates/seadive-safety/src/lib.rs`) |
| `auto-ui` | Auto-approves UI and browser actions; still prompts for `FsWrite`, `FsMove`, `FsCopy`, `FsDelete`, `EditFile`, and `RunProcess` |
| `full-auto` | Skips confirmation prompts while keeping schema validation, filesystem scope, protected-path blocks, CDP loopback checks, audit records, and cancellation active |
| `guide` | Draws click-through overlays only (excluded from capture by default); injects zero desktop input |
| Emergency stop | Double-tap `Esc` (`600 ms` window, `crates/seadive-windows/src/abort.rs`), `F5` in TUI, `Ctrl+Alt+S` when Hands-Free notch is visible, or **Stop/Cancel** in GUI |
| Overlay hotkeys | `Ctrl+Alt+Y` (approve), `Ctrl+Alt+N` (deny), `Ctrl+Alt+X` (dismiss annotation), `Ctrl+Alt+M` (mute), `Ctrl+Alt+P` (pause/resume), `Ctrl+Alt+T` (inline type) |
| Protected filesystem paths | Blocks `\Windows` (except `\Windows\Temp`), `\Program Files`, `\Program Files (x86)`, `\ProgramData\Microsoft\Windows`, `\System Volume Information`, `\$Recycle.Bin`, `\Recovery`, `\Boot`, root paging/boot files, `.ssh`, `.gnupg`, `\AppData\Roaming\Microsoft\Protect`, `\AppData\Local\Microsoft\Credentials`, `\AppData\Roaming\Seadive`, `\AppData\Local\Seadive`, trailing dots/spaces, and alternate data streams (`:`) |
| Process execution | Uses explicit executable path + argument array (`tokio::process::Command`), rejects NUL bytes, captures bounded stdout/stderr, enforces timeouts, and sets `kill_on_drop(true)` (`crates/seadive-agent/src/system.rs`). Never interpolates untrusted text into a shell |
| Overlay capture exclusion | Selective `WDA_EXCLUDEFROMCAPTURE`: floating notch + 4 buttons, virtual agent cursor, controls strip (`AI Overlay · Turn Off [Ctrl+Alt+X]`, `Yes`/`No`), and sensitive `ConfirmYesNo` / `UserQuestion` / centered cards stay permanently excluded. Freeform annotation and spotlight surfaces default to excluded, unmask (`WDA_NONE` + `DwmFlush()`) only during explicit local verification capture, re-mask immediately via RAII drop guard before any LLM call, and hide behind `ConfirmYesNo` for anti-spoofing (`crates/seadive-windows/src/overlay/`, `crates/seadive-windows/src/window.rs`) |
| Overlay SVG sanitization | Static SVG renders purely on CPU via `resvg` with `raster-images`, `svgz`, and `memmap-fonts` disabled; blocks `<!DOCTYPE`/`<!ENTITY`, `<script>`, `<foreignObject>`, embeds, media, `<image>`/`<feImage>`, animations, `on*=`/`src=`, external/`data:` URLs, and non-`#id` `url()`; hard-rejects image hrefs; caps `32 KiB`, `512` elements, depth `24`, and `2048×2048` px (`crates/seadive-windows/src/overlay/svg.rs`) |

### Honest current limits (not yet implemented)

- **No physical mouse/keyboard takeover pause:** `EscAbortGuard` intentionally skips mouse-cursor polling to avoid accidental trackpad pauses; stopping requires `Esc×2`, `F5`, `Ctrl+Alt+S`, or UI Cancel.
- **Keyboard approval allowed & no countdown timeout:** Approval can be granted via keyboard (`Y` / `Enter` in GUI modal, `Y` in TUI, `Ctrl+Alt+Y` globally on overlays). There is currently no click-only hardware-origin enforcement, no `400 ms` anti-accidental-click delay, and no auto-deny countdown timer.
- **No UIA `IsPassword` check or visual screenshot blackout:** CDP DOM extraction clears `value` on HTML `<input type="password">` and `autocomplete="password|cc-*"` fields (`crates/seadive-browser/src/lib.rs`), **but** native UI Automation does not check `UIA_IsPasswordPropertyId`, screenshots do **not** mask password fields or password-manager desktop windows (e.g., 1Password, Bitwarden, KeePassXC, Credential Manager), and there is no `excluded_apps` capture-exclusion list.
- **No arbitrary typed-text redaction in logs/DB:** `redact_secrets_cow` redacts recognized prefixes/assignments only; bare typed secrets are not replaced with length-only placeholders.
- **No single-window / ephemeral sandboxed browser mode:** CDP attaches to a persistent Chrome profile rather than an isolated per-origin incognito sandbox, and capture covers the target display/window rather than a strict fail-closed "Private mode" mask.
- **Unsigned Windows binaries:** Release assets are published with `SHA256SUMS.txt` only (no Authenticode signature yet).
- **Mutable CI tags & no supply-chain scanners:** `.github/workflows/ci.yml` and `.github/workflows/release.yml` currently reference `@v4`/`@stable` tags and do not yet run `cargo-deny`, `gitleaks`, `actionlint`, or `zizmor`.

---

## Threat model & OWASP Agentic (`ASI01–ASI10`) mapping

No LLM-driven computer-use agent is immune to indirect prompt injection from web pages, documents, or UI labels. Seadive limits blast radius in local Rust runtime code. Counts below reflect direct `#[test]` / `#[tokio::test]` declarations verified in source (315 total across the workspace, 10 `#[ignore]` hardware/live-desktop tests).

| OWASP Agentic category | Controls in Seadive | Honest limits | Primary anchors & tests |
| --- | --- | --- | --- |
| **ASI01 Agent Goal Hijack** | Model output is treated as untrusted data; every proposed step passes typed schema and safety validation before execution. `confirm` defaults to prompting on modifying/consequential steps | Indirect steering through visible webpage/UI text remains possible, especially under `auto-ui` or `full-auto` | `crates/seadive-core/src/task.rs`, `crates/seadive-intelligence/src/schema.rs` · `crates/seadive-agent/tests/security_tests.rs` (4), `crates/seadive-intelligence/tests/intelligence_tests.rs` (39, 2 ignored) |
| **ASI02 Tool Misuse & Exploitation** | Typed `ActionKind` validation, `PermissionClass` authorization (`Read`, `Reversible`, `Modifying`, `Consequential`), BLAKE3 action fingerprinting, canonical `FilesystemScope` + reparse/ADS checks | Semantic risk depends on action category rather than natural-language button-label risk classification across apps | `crates/seadive-safety/src/lib.rs`, `crates/seadive-agent/src/system.rs` · `crates/seadive-safety/tests/safety_tests.rs` (4), `crates/seadive-agent/tests/security_tests.rs` (4) |
| **ASI03 Identity & Privilege Abuse** | Runs as the current unprivileged user (no automatic UAC elevation); DPAPI user-scoped `keys.dpapi`; loopback-only CDP enforcement; protected OS/credential paths blocked | `keys.dpapi` inherits default user-profile ACLs; no `zeroize`; no explicit per-app exclusion list | `crates/seadive-windows/src/dpapi.rs`, `crates/seadive-session/src/key_store.rs`, `crates/seadive-browser/src/lib.rs` · `crates/seadive-session/src/key_store.rs` (1), `crates/seadive-windows/src/dpapi.rs` (1), `crates/seadive-browser/tests/browser_tests.rs` (10) |
| **ASI04 Agentic Supply Chain** | Single static Rust workspace (`unsafe_code = "deny"`), `SHA256SUMS.txt` verification in self-updater, pinned `SILERO_VAD_SHA256`, HTTPS-only remote custom endpoints | Release EXEs are unsigned; `OmniParser-icon_detect` and Moonshine verify byte-size only (no pinned SHA-256); CI lacks `cargo-deny`/`gitleaks`/SHA-pinned actions | `crates/seadive-session/src/updater.rs`, `crates/seadive-intelligence/src/vad.rs`, `crates/seadive-intelligence/src/som.rs` · `crates/seadive-session/src/updater.rs` (1) |
| **ASI05 Unexpected Code Execution** | No unrestricted shell tool; `run_controlled_process` invokes explicit executable + argv array, rejects NUL bytes, validates `working_dir`, bounds output, applies timeouts, and sets `kill_on_drop(true)` | An authorized `RunProcess` under `full-auto` executes whatever explicit executable the user allowed | `crates/seadive-agent/src/system.rs` · `crates/seadive-agent/tests/system_integration_tests.rs` (6), `crates/seadive-agent/tests/security_tests.rs` (4) |
| **ASI06 Memory & Context Poisoning** | Parameterized SQLite queries, workflow validation rejects embedded secret leaves and rechecks preconditions before replay, secret-marker redaction on stored summaries | Workflows and history store plain descriptions; semantic poisoning of saved workflow names/labels or unlabelled typed text is not prevented | `crates/seadive-memory/src/lib.rs` · `crates/seadive-memory/tests/memory_tests.rs` (10) |
| **ASI07 Insecure Inter-Agent Comm** | Single-process modular architecture (no local daemon socket, IPC server, or MCP listener exposed to other processes); CDP restricted strictly to loopback | Attached Chrome tabs can host untrusted web content; no isolated sandboxed browser window yet | `crates/seadive-browser/src/lib.rs`, `crates/seadive-runtime/src/lib.rs` · `crates/seadive-browser/tests/browser_tests.rs` (10), `crates/seadive-runtime/tests/runtime_tests.rs` (7) |
| **ASI08 Cascading Failures** | Single-active-task scheduler, `CancelToken` propagation, bounded retries/timeouts, no-progress guards, WAL SQLite concurrency handling, `wgpu` -> `glow` crash fallback | Default `max_turns` is `0` (unlimited) unless overridden; relies on conservative no-progress guards to halt loops | `crates/seadive-runtime/src/lib.rs`, `crates/seadive-agent/src/loop_runner.rs` · `crates/seadive-agent/tests/orchestration_tests.rs` (31), `crates/seadive-runtime/tests/runtime_tests.rs` (7) |
| **ASI09 Human-Agent Trust Exploitation** | Action-fingerprint-bound approvals, redacted overlay text, explicit `CONSEQUENTIAL` vs `MODIFYING` visual styling, `guide` mode never injects input, freeform surfaces hidden behind `ConfirmYesNo`, sanitized static SVG | Keyboard approval (`Y`/`Enter`, `Ctrl+Alt+Y`) is allowed; no `400 ms` click guard or auto-deny timeout yet | `crates/seadive-safety/src/lib.rs`, `crates/seadive-windows/src/overlay/` · `crates/seadive-windows/tests/overlay_tests.rs` (6), `crates/seadive-safety/tests/safety_tests.rs` (4) |
| **ASI10 Rogue Agents** | `Esc×2` (`600 ms`) watchdog, `F5` TUI cancel, `Ctrl+Alt+S` notch stop, GUI Cancel, `CancelToken` cancellation of child processes and pending approvals | No physical mouse-move/keypress takeover pause; `SendInput` already delivered to an app cannot be undone | `crates/seadive-windows/src/abort.rs`, `crates/seadive-session/src/controller.rs` · `crates/seadive-windows/src/abort.rs` (1), `crates/seadive-session/src/controller.rs` (8), `crates/seadive-windows/tests/notch_tests.rs` (5) |

---

## CI posture & self-verification

- `.github/workflows/ci.yml` runs `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `cargo build --release` on `windows-latest`.
- `.github/workflows/release.yml` validates the tag against `seadive-cli` version, runs `scripts/check.ps1`, `scripts/test.ps1`, Inno Setup packaging, `SHA256SUMS.txt` generation, and publishes GitHub Releases using `contents: write`.
- Release signing is not yet configured; verify downloaded assets against `SHA256SUMS.txt` before running.

Verify Seadive's security, safety, browser, memory, and DPAPI suites locally:

```powershell
cargo test -p seadive-safety
cargo test -p seadive-browser
cargo test -p seadive-memory
cargo test -p seadive-runtime
cargo test -p seadive-agent --test security_tests
cargo test -p seadive-agent --test system_integration_tests
cargo test -p seadive-windows --lib dpapi::
cargo test -p seadive-session --lib key_store::
```
