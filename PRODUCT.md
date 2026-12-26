# Seadive Product Guide

Concise map of what Seadive v0.2.0 does, its non-negotiable invariants, and what is not built yet. Deeper rationale lives in [`SPEC.md`](SPEC.md) and [`docs/ADR/`](docs/ADR/README.md).

## Feature matrix

| Capability | CLI (`seadive.exe`) | TUI (`seadive ui`) | GUI (`seadive-gui.exe`) | Notes |
| --- | :---: | :---: | :---: | --- |
| Window list & UIA observe | Yes | Yes | Yes (via tasks) | Native Windows 10/11 x64 |
| Natural-language task execution | Yes (`ask`) | Yes | Yes | Turn-based observe -> plan -> validate -> act -> verify |
| Dry-run plan preview | Yes (`--dry-run`) | — | — | Requests plan without executing actions |
| Approval modes (`confirm`, `auto-ui`, `full-auto`, `guide`) | Yes (`--mode`) | Yes (`F6`, Settings) | Yes (Settings, Console) | Shared via `%APPDATA%\Seadive\config.toml` |
| Vision screenshots & `look_at_region` ROI | Yes (`--vision`/`--no-vision`) | Yes (`F4`, Settings) | Yes (Settings) | DXGI Desktop Duplication + WGC fallback |
| Built-in Windows OCR + optional `OmniParser-icon_detect` | Yes (`vision`) | Yes (Setup, `F3`) | Yes (Setup, Settings) | SoM tagging for AI vision (`--no-som` disables) |
| CPU-only screen annotation & SVG overlays | Yes (`ask`) | Yes | Yes | Sparse Direct2D/DirectWrite + sanitized `resvg` primitives, spotlight cutouts, TTL, window anchors |
| Local CPU voice (Moonshine + Silero VAD) | Yes (`voice`) | Yes (`F2`/`F7`) | Yes (Setup, Settings) | English-only; microphone stays local |
| Pooled loopback CDP browser automation | Yes (`--cdp-port`) | Yes (`--cdp-port`) | Yes | Loopback only; `0` disables |
| Scoped filesystem & bounded process tools | Yes | Yes | Yes | No unrestricted shell; protected paths blocked |
| Providers & DPAPI multi-key store (`keys.dpapi`) | Yes (`provider`, `models`, `credentials`) | Yes (`F9`/`Ctrl+P`) | Yes (Providers) | 10 presets + custom OpenAI-compatible |
| Persistent SQLite history & workflow replay | Yes (`history`, `workflow`) | Yes | Yes (Activity, Workflows) | Local `seadive.db` (WAL) |
| Diagnostics & native latency benchmark | Yes (`doctor`, `benchmark`) | Yes | Yes (Settings) | Local only |
| SHA-256 self-updater | Yes (`update [--check]`) | Yes (`F3`) | Yes (Settings, auto-check) | Verifies against `SHA256SUMS.txt` |

## CLI subcommands (15)

`doctor` · `windows` · `observe` · `benchmark` · `ask` · `credentials` · `provider` · `models` · `history` · `workflow` · `ui` · `setup` · `voice` · `vision` · `update`

Most read/report commands accept `--json`. Global flags: `--config <PATH>`, `--data-dir <PATH>`, `--log-level <LEVEL>`, `--log-format <FORMAT>`.

## Numbered product invariants

### Execution (`RUN`)
- **RUN-1:** Only one desktop-control task runs at a time (`seadive-runtime`).
- **RUN-2:** Deterministic `FastPathIntent` checks (overlay clear, settings pages, known folders, web search, window controls, close tab/window/app, system keys) run before calling any LLM.
- **RUN-3:** Model output is untrusted input; every action step must pass typed schema validation (`seadive-core`) before reaching authorization or actuation.
- **RUN-4:** Disjoint lanes execute in parallel where safe; desktop/barrier steps stay strictly ordered with post-condition verification (`assert_dom_change`, `assert_screen_change`, `assert_focus_changed`).
- **RUN-5:** Task cancellation (`Esc×2`, `F5`, `Ctrl+Alt+S`, GUI Cancel) propagates via `CancelToken` across active loops, approvals, and child processes.

### Safety (`SAFE`)
- **SAFE-1:** Default approval mode on first run is `confirm` (prompts on `Modifying` and `Consequential` actions).
- **SAFE-2:** Approvals bind to BLAKE3 action fingerprints (`seadive-safety`); changing an action invalidates prior approval.
- **SAFE-3:** `guide` mode draws click-through overlays only and never injects mouse or keyboard input.
- **SAFE-4:** Filesystem tools enforce canonical root containment, reject escaping symlinks/junctions and ADS (`:`), and block protected Windows, program, credential, and Seadive data directories.
- **SAFE-5:** Process execution uses explicit executable + argument arrays (`tokio::process::Command`), rejects NUL bytes, bounds output, enforces timeouts, and sets `kill_on_drop(true)`.
- **SAFE-6:** No mode elevates privileges automatically or disables protected-path blocks.

### Privacy & data (`PRIV` / `DATA`)
- **PRIV-1:** No built-in analytics or background crash-report uploader exists.
- **PRIV-2:** Local audio from Moonshine + Silero VAD never leaves the machine; speculative pre-warm on speech onset makes zero LLM calls until utterance end.
- **PRIV-3:** Remote custom provider URLs must use `https://`; plain `http://` is restricted to `localhost`, `127.0.0.1`, and `[::1]`.
- **DATA-1:** Runtime API keys live encrypted in `%APPDATA%\Seadive\keys.dpapi` (Windows DPAPI, current user) and are never written to `config.toml`.
- **DATA-2:** `seadive.db` does not store screenshots by default and applies `redact_secrets_cow` for recognized secret markers before persistence.
- **DATA-3:** Seadive permanently sets `WDA_EXCLUDEFROMCAPTURE` on the floating notch and its 4 buttons, virtual cursor, controls/provenance pill (`AI Overlay · Turn Off [Ctrl+Alt+X]`), and `ConfirmYesNo` / `UserQuestion` / centered cards. Annotation and spotlight surfaces default to `WDA_EXCLUDEFROMCAPTURE` and unmask (`WDA_NONE` + `DwmFlush()`) only during explicit local overlay-verification capture, restoring exclusion via RAII drop guard before any LLM call.
- **DATA-4:** Uninstall defaults safely to keeping user data; deleting data requires explicit confirmation.

### Browser (`WEB`)
- **WEB-1:** CDP connects to loopback hosts only (`127.0.0.1` / `localhost` / `[::1]`).
- **WEB-2:** Navigation URLs must be valid `http://` or `https://` without control characters.
- **WEB-3:** CDP DOM extraction blanks `value` on HTML `<input type="password">` and `autocomplete="password|cc-*"` fields.

### Voice & vision (`VOICE`)
- **VOICE-1:** Optional models (`Moonshine`, `Silero VAD`, `OmniParser-icon_detect`) are never bundled in the main executables and download on demand only.
- **VOICE-2:** `Silero VAD` downloads verify pinned `SILERO_VAD_SHA256`; update binaries verify `SHA256SUMS.txt`.
- **VOICE-3:** Hands-Free mode keeps the microphone active only while explicitly enabled (`F7` / UI toggle).

### Workflows (`FLOW`)
- **FLOW-1:** Saved workflows reject embedded secret tokens at write time (`seadive-memory`).
- **FLOW-2:** Workflow replay revalidates recorded preconditions before executing steps.
- **FLOW-3:** Deleting a workflow requires explicit user action in GUI/CLI.

### Interface (`UI`)
- **UI-1:** CLI/TUI and GUI share `seadive-session` in-process (zero frontend-to-backend subprocess or IPC hop).
- **UI-2:** Both Dark and Light palettes must pass automated WCAG 2.2 AA (`>= 4.5:1`) contrast tests in `crates/seadive-gui/src/tokens.rs`.
- **UI-3:** GUI renders real session state only (no mock tasks or placeholder controls) and falls back automatically from `wgpu` to `glow` if rendering panics.

## Not built yet

See [`ROADMAP.md`](ROADMAP.md) for priority order:

- MCP server (`seadive mcp`) and ACP uplinks
- macOS, Linux (X11/Wayland), and native Windows ARM64 support
- Authenticode code signing and SHA-pinned supply-chain CI scanners
- Physical mouse/keyboard takeover pause, click-only approval, `400 ms` click guard, auto-deny timeout
- Native UIA `IsPassword` checks, screenshot password/password-manager blackout, `excluded_apps`, `zeroize`
- Realtime streaming voice/video (Gemini Live / OpenAI Realtime), dedicated fast decider / pointer lane, TTS, wake word
- Multilingual UI / local STT, local screen recording, per-app notes, interactive `show numbers`, parameterized `learn workflow`
- System tray icon, open-at-login, global summon shortcut, isolated ephemeral browser sandbox
