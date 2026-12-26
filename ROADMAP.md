# Seadive Roadmap

Current release: **v0.2.0** (Windows 10 1903+ / Windows 11 x64). Priorities below track concrete gaps verified against the codebase and [`SPEC.md`](SPEC.md) §19 deferred items. No dates are promised.

## Done (through v0.2.0)

- Native Rust single-process runtime shared by CLI/TUI (`seadive.exe`) and desktop GUI (`seadive-gui.exe`, `wgpu` with `glow` fallback).
- UI Automation (`IUIAutomationCacheRequest`), DXGI Desktop Duplication + WGC fallback, built-in Windows OCR, optional `OmniParser-icon_detect` SoM, `SendInput` + virtual cursor, and 100% CPU-only sparse multi-surface overlays (`Direct2D` software + `DirectWrite` + sanitized static `resvg` SVG, vector primitives, spotlight cutouts, TTL expiry, `SetWinEventHook` window anchors, selective `WDA_EXCLUDEFROMCAPTURE` verification unmasking, and bottom-right drawing controls pill).
- Anchored hybrid UIA/DOM diffs, unchanged-frame skipping, `look_at_region` ROI zoom, lane-parallel waves, local post-condition assertions, prompt prefix caching.
- Top 10 provider presets + custom OpenAI-compatible endpoints, native Gemini SSE streaming, DPAPI-encrypted multi-key store (`keys.dpapi`).
- Pooled loopback-only CDP integration, scoped filesystem operations, bounded non-shell process execution.
- Local CPU Moonshine STT + Silero VAD hands-free mode with local speculative pre-warm and floating notch.
- SQLite task/action history, workflow storage and precondition-checked replay, `seadive-bench` evaluation suite, SHA-256 self-updater, and per-user Inno Setup installer with user-data uninstall prompt.

## Near-term priorities

### 1. Security, privacy & supply-chain hardening
- Check native `UIA_IsPasswordPropertyId` and mask password fields / desktop password-manager windows in outgoing screenshots; add `excluded_apps`.
- Add redaction for arbitrary typed text in audit logs / SQLite (length + kind placeholder) and adopt `zeroize` for in-memory key buffers.
- Pin GitHub Actions to immutable 40-char commit SHAs in `ci.yml` / `release.yml`; add `cargo-deny`, `gitleaks`, and `actionlint` / `zizmor`.
- Align `README.md` / `config.example.toml` credential documentation with `keys.dpapi` (or re-evaluate Credential Manager fallback).
- Evaluate Authenticode code signing (e.g., SignPath Foundation for OSS) and pinned SHA-256 checksums for `OmniParser-icon_detect` and Moonshine downloads.
- Add explicit `redirect::Policy::none()` checks where appropriate and evaluate approval `400 ms` click guard, auto-deny countdown, and optional physical takeover pause.

### 2. Interoperability & distribution
- Add **`seadive mcp`** (stdio MCP server exposing `observe`, `act`, `annotate`, `status`, `stop` gated behind local confirmation) plus agent setup docs.
- Add one-line PowerShell installer script (`install.ps1` with SHA-256 verification).
- Add system tray icon, optional open-at-login entry, and always-ready global summon shortcut.

### 3. UX & everyday speed
- Expand zero-LLM `FastPathIntent` commands (`scroll`, `click`/`double`/`right`, `type`, arbitrary `press`, `screenshot` to clipboard) and standalone voice `"Stop"`.
- Add interactive user-driven numbered overlay (`show numbers` -> `click N`).
- Add zero-key practice / **Demo** mode in onboarding and first-run data-egress disclosure screen.
- Add parameterized workflow learning (`learn workflow`) with editable templates and `checked`/`selected`/`expanded` state guards.
- Publish demo GIF/video and benchmark summary table directly in root `README.md`.

## Later / deferred (see also `SPEC.md` §19)

- Realtime full-duplex audio + screen streaming (e.g., Gemini Live / OpenAI Realtime) and optional dedicated fast decision model / pointer lane.
- On-device local VLM download helper (one-click offline reasoning model).
- Optional spoken replies (TTS) and wake-word detection.
- Local screen recording and per-app custom notes / profile memory.
- Multilingual UI, commands, and multilingual local STT (beyond English Moonshine).
- Native Windows ARM64 builds, macOS, and Linux (X11/Wayland) ports.
- Screen-reader live-region support for overlays and NVDA/Narrator hardware audit.
