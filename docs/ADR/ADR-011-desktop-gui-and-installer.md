# ADR-011: Native Desktop GUI (`seadive-gui`), Shared Session Core, and Single-File Installer

- **Status:** Accepted
- **Milestone:** Post-M6 Desktop GUI & Installer Upgrade (user-approved override of deferred GUI clause)

## Context

Seadive started strictly terminal-first (`ADR-003`), with interactive session logic, provider/model management, voice/hands-free orchestration, diagnostics, and SQLite persistence living inside `seadive-cli`. The user requested:
1. Auditing and fixing bugs across the entire codebase first.
2. Adding a native Windows desktop GUI app sharing the **exact same working principle** as the CLI/TUI with **zero speed, latency, or accuracy compromise**.
3. Packaging both the GUI and CLI in a **single-file installer** (`.exe` or `.msi`).

Spawning `seadive.exe` as a subprocess behind a GUI would add process/JSON IPC latency, duplicate state machines, and risk behavioral drift. Shipping a heavy GPU framework (`wgpu` / WebView2 / Electron) would violate `SPEC.md` §14.1 memory/startup/VRAM targets.

## Decision

1. **Shared UI-Agnostic Core (`crates/seadive-session`):**
   Extract runtime session state (`SessionState`), cancellable approval bridging (`ChannelApprovalHandler`), provider/credential mutations, `/models` discovery, Moonshine/Silero Hands-Free voice pipeline (`MicRecorder::start_stream_only`), diagnostics (`doctor`, `voice status`, `vision status`, benchmarks), and SQLite persistence into `seadive-session` (`#![forbid(unsafe_code)]`, zero `ratatui`/`crossterm`/`clap`/`eframe` dependencies). Both `seadive.exe` and `seadive-gui.exe` link it directly in-process.
2. **Native GUI (`crates/seadive-gui` — `eframe 0.38.1` with `glow` OpenGL):**
   - Chosen over `wgpu` (high idle RAM/VRAM and slower startup), WebView2/Electron (browser runtime bloat), and Slint (GPLv3 or mandatory attribution for royalty-free use).
   - MIT/Apache-2.0 licensed, `#![forbid(unsafe_code)]`, `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`, AccessKit UIA accessibility, system fonts, clipboard support, and smoked-obsidian dark styling matching the floating Hands-Free notch.
   - Event-driven idle CPU: `egui::Context::request_repaint()` is invoked only by the `SessionEvent` wakeup bridge when background events arrive (plus a 100 ms timer solely while actively recording audio).
   - Full parity across Console, Providers & Models, History, Workflows, Diagnostics, keyboard shortcuts (`F2`–`F9`, `Ctrl+P`, `Ctrl+Q`), and Safety Approval modal.
   - `seadive-gui` sets `rust-version = "1.95"` locally so core library crates retain their `1.85` MSRV.
3. **Single-File Installer (Inno Setup 6.7.3 — `SeadiveSetup-<version>-x64.exe`):**
   - `PrivilegesRequired=lowest` (per-user install under `%LOCALAPPDATA%\Programs\Seadive`, no UAC prompt, no .NET dependency).
   - `Compression=lzma2/max` with `SolidCompression=yes`, deduplicating shared static runtimes across `seadive-gui.exe` and `seadive.exe`.
   - Start Menu shortcuts for both Desktop GUI and Terminal TUI, optional Desktop shortcut, optional user `PATH` registration for `seadive.exe` (cleanly removed on uninstall), silent install support (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`), and embedded multi-size `assets/seadive.ico`.

## Consequences

- CLI, TUI, and Desktop GUI execute the identical orchestrator, safety engine, UIA/WGC/CDP stack, and voice pipeline in-process with zero IPC overhead.
- Bug fixes in `seadive-session` immediately benefit both frontends.
- One compact `.exe` installs both apps cleanly and ships alongside the portable `.zip` archive in `scripts/package.ps1`.
