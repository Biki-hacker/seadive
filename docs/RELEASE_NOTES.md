# Seadive v0.1.5

Release **v0.1.5** delivers faster startup and UI responsiveness, lower CPU
and IPC overhead across Windows/UIA/CDP observation, tighter race-free task
control, Windows resource metadata for `seadive.exe`, and automatic Control
Panel / Settings version sync after in-app GUI updates.

## What's new in v0.1.5

- **In-app updater syncs Windows Uninstall version:** After updating the GUI
  from an Inno Setup installation, Seadive updates the matching `HKCU`/`HKLM`
  Uninstall entry (`DisplayName`, `DisplayVersion`, `MajorVersion`/
  `MinorVersion`, `VersionMajor`/`VersionMinor`) only when the recorded install
  directory matches, leaving portable copies untouched.
- **CLI executable icon & version metadata (`crates/seadive-cli/build.rs`):**
  Embeds `assets/seadive.ico` and Windows file/product metadata into
  `seadive.exe` via `winresource`.
- **Single-pass startup & UI responsiveness:**
  - Introduces `SessionState::new_with_runtime_env` so GUI and TUI resolve
    `keys.dpapi` and construct `OpenAiProvider` once at startup.
  - Adds `list_all_provider_keys` so provider summaries decrypt and parse
    `keys.dpapi` once instead of once per provider row.
  - Reuses a shared `MemoryStore` handle in the GUI across Home, History, and
    Workflows views, virtualizes the model picker with `ScrollArea::show_rows`,
    and avoids redundant `refresh_system_metrics()` calls during transcription.
- **Faster Windows, UIA, perception & actuation paths:**
  - Adds lightweight `active_window_id()` and `window_bounds_state()` helpers
    and reorders `IsWindowVisible` / `WS_EX_TRANSPARENT` checks ahead of DWM
    cloaked queries.
  - Filters offscreen UIA descendants in-tree, uses `read_cache` for leaf BFS
    nodes, propagates UIA timeout HRESULTs cleanly, and enforces per-command
    deadlines.
  - Switches `observe_desktop` to shared capture buffers and reuses the active
    window inspection when IDs match.
  - Dispatches single non-chord key taps in one atomic `SendInput` call with a
    thread-local `HighResTimer` for chords.
  - Parallelizes desktop icon and taskbar enumeration with word-boundary intent
    matching, and skips unnecessary post-annotation sleeps when overlays/vision
    are inactive.
- **CDP, LLM & runtime reliability:**
  - Drains unrelated CDP events cleanly during navigation waits (preventing
    `Runtime.evaluate` storms), reuses pooled WebSockets in
    `execute_pooled_target_command`, and preserves pooled sessions on
    target/argument errors.
  - Adds `connect_timeout(5s)` to the shared HTTP client, checks cancellation
    before serializing requests, extends strict-schema compact prompts to
    `AgentPlan` and `RecoveryPlan`, enables Anthropic `cache_control` for
    OpenRouter Claude models with tighter downgrade matching, and uses
    `serde::de::IgnoredAny` for truncation checks.
  - Pins and enables `tokio::sync::Notify` waiters in `TaskControl` to prevent
    lost wakeups under concurrent pause/resume/interrupt races, and sets the
    PTT stream abort flag if the audio ring buffer drops chunks.

## Download assets

The GitHub Release publishes:

- `SeadiveSetup.exe` — per-user installer for both applications
- `seadive-portable.zip` — portable bundle with both executables and documentation
- `seadive.exe` — standalone CLI/TUI
- `seadive-gui.exe` — standalone desktop GUI
- `SHA256SUMS.txt` — SHA-256 checksums for the release assets

## Platform and notes

- Target platform: Windows 10 (1903+) / Windows 11 x64 (compatible with Intel,
  AMD, and Windows ARM64 x64 emulation) with Microsoft Visual C++ 2015–2022
  Redistributable (x64).
- API keys stored in `keys.dpapi` are encrypted for the current Windows user
  account via DPAPI (`CryptProtectData`); they are never written to
  `config.toml` or printed in full by the UI/CLI.
- Desktop GUI uses `eframe/wgpu` (preferring DirectX 12 integrated GPU, then
  discrete DX12, Vulkan, GL, and WARP) and automatically falls back to `glow`
  (OpenGL) if needed (`SEADIVE_GUI_RENDERER=wgpu|glow` overrides).
- The Moonshine speech model is downloaded separately on demand via `F3`
  Settings (`seadive voice download`); it is not bundled with the executables.
- Review the repository's [safety and privacy guidance](https://github.com/Biki-hacker/seadive#safety-and-privacy)
  before enabling automated actions or sending context to a remote provider.

For source-build requirements and verification commands, see the
[README](https://github.com/Biki-hacker/seadive#build-from-source) and
[contributor guide](https://github.com/Biki-hacker/seadive/blob/main/CONTRIBUTING.md).
