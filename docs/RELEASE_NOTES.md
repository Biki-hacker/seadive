# Seadive v0.1.7

Release **v0.1.7** adds dense token-lean prompt formatting, native WinRT WIC
JPEG vision encoding, persisted SQLite v3 task telemetry (tokens, cache hits,
stage timings, and payload sizes), a full TUI multi-key manager for
`keys.dpapi`, startup Uninstall registry sync, hardened model downloads,
cached ONNX icon detection, paced ink dragging, and a tighter default provider
timeout (`30 s`).

## What's new in v0.1.7

- **Dense token-lean prompt formatting (`format_compact_prompt_context`):**
  Formats `CompactContext` into a compact line-oriented representation (~4–6×
  fewer tokens than verbose nested JSON) while preserving exact element IDs,
  rects, selectors, pre-resolved hints, and prefix-cache ordering. Adds
  `ElementAnchorState::assign_persistent_ids` for stateless single-turn calls.
- **Native WinRT WIC JPEG encoding (`seadive-windows::image`):** Encodes
  vision screenshots via `Windows.Graphics.Imaging.BitmapEncoder` with zero
  extra crate dependencies (`EncodedFrameImage`), significantly shrinking
  vision upload payloads.
- **Persisted task telemetry (SQLite schema v3):** Adds `TurnUsage` reporting
  across `IntelligenceProvider` and migrates `tasks` to schema v3 to persist
  `turns_executed`, `model_name`, prompt/cached/completion/reasoning tokens,
  LLM/observe/SoM/encode timings, and wire/image byte totals.
- **TUI multi-key manager (`keys.dpapi`):** Expands the terminal provider
  modal with full `ManageKeys` support — list masked keys, add, rename, toggle
  enabled/disabled, reorder priority, and confirm delete — matching the GUI
  and CLI.
- **Startup Uninstall registry sync:** Calls `sync_current_install_version()`
  on startup to repair stale Control Panel / Settings version entries when the
  running binary lives inside a matching Inno Setup install directory, skipping
  writes when already in sync.
- **Hardened model downloads & validation:** Validates minimum file sizes on
  `model_int8.onnx` and Moonshine Streaming assets (`is_valid_model_file`,
  `min_moonshine_file_bytes`), retries HTTP `503`/transient errors with
  per-chunk idle timeouts and content-length verification, and retries
  `fs::rename` briefly against Windows Defender/indexer locks.
- **Runtime reliability & responsiveness:**
  - Caches the loaded ONNX `icon_detect` session globally across runs in
    `observer.rs`.
  - Paces `drag_path` mouse batches (`4` points / `1 ms`, `8 ms` down/up dwell)
    so WinUI 3 and Chromium ink pipelines do not coalesce away strokes.
  - Rejects incompatible `assert_dom_change` specs attached to non-browser
    actions (such as native New Tab button clicks) before timeout recovery can
    misfire.
  - Adds `resolve_direct_start_app_executable` for faster direct Win32 Start
    Menu launches.
  - Lowers the default provider timeout from `120 s` to `30 s`.
  - Adds a `perf_xray` example under `crates/seadive-session/examples/`.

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
