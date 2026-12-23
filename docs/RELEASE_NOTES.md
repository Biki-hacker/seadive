# Seadive v0.1.8

Release **v0.1.8** adds native Gemini API support with SSE streaming step
execution, tool-gated JSON schemas, dirty-rect screen capture, pooled CDP
browser automation, new zero-pixel file/clipboard/window actions, major
on-device Moonshine STT & Silero VAD v6.3 upgrades (causal AGC, keyterm Trie
biasing, speculative tail decoding, zero-copy mmap model loading, LLC CPU
pinning, and Turbo CPU hardware profiling), and the new `seadive-bench`
benchmark workspace crate.

## What's new in v0.1.8

- **Native Gemini provider & streaming step execution (`seadive-intelligence`):**
  - Adds native Gemini `generateContent` / `streamGenerateContent` request
    building and SSE line handling (`build_gemini_native_request_body`,
    `apply_gemini_sse_data_line`) with status-based cooldown fallback to the
    OpenAI-compatible endpoint (`gemini_native_cooldown_for_status`), explicit
    `thinkingConfig` resolution (`resolve_effective_thinking_mode`), and
    `prior_turn_messages` KV prefix-cache reuse.
  - Adds `StreamingStepsScanner` to extract completed step JSON snippets
    incrementally from streamed responses, plus `ToolGateFlags` and
    `turn_plan_response_format_gated` to prune unused action schemas per turn.
  - Defaults vision uploads to low detail unless `high_detail_vision` is set.
- **New deterministic desktop actions (`seadive-core`, `seadive-agent`, `seadive-windows`, `seadive-actuation`, `seadive-safety`):**
  - Adds `FsMove`, `FsCopy`, `EditFile` (scoped UTF-8 search-and-replace),
    `ClipboardRead`, `ClipboardWrite`, and `WindowArrange`
    (`move_resize_window` / `arrange_window`), wired into `ApprovalMode` and
    TUI/GUI action labels.
  - Adds safe Win32 clipboard helpers with `ClipboardSwapGuard` history/cloud
    exclusion flags so keyboard typing can swap text via `Ctrl+V` for inputs
    of 25+ characters while restoring the previous clipboard.
  - Adds hardware scancode population (`MapVirtualKeyW`) and `KeyReleaseGuard`
    reverse key-up cleanup in `keyboard.rs`.
- **Faster perception & capture (`seadive-capture`, `seadive-perception`, `seadive-windows`, `seadive-intelligence`):**
  - Adds `PrimaryMonitorFrame` with `capture_primary_monitor_with_dirty_rects`
    and `capture_primary_monitor_shared` to skip CPU readback when pixels are
    unchanged and copy only dirty regions; adds `compute_frame_diff_dirty_rects`,
    `recognize_frame_region_shared`, UIA cache epoch invalidation
    (`bump_uia_cache_epoch`), and richer UIA element metadata (`value`,
    `toggle_state`, `is_selected`, `expand_collapse_state`, `help_text`,
    `accelerator_key`).
  - Updates SoM badge rendering to translucent fills with outside placement
    and collision avoidance on small icons, and hides dense UIA overlays when
    `marks.len() > 20`.
- **Pooled CDP browser automation (`seadive-browser`):**
  - Reuses WebSocket CDP connections with reconnect-on-drop, completes
    navigation via `Page.loadEventFired` / loader ID instead of eval polling,
    tracks shadow DOM and form-value change markers, adds network-idle waiting,
    and rejects Playwright pseudo-selectors while supporting AX extract/select.
- **On-device Voice / STT upgrades (`seadive-intelligence`, `seadive-session`, `seadive-windows`):**
  - Adds `stt_dsp.rs` (80 Hz Butterworth HPF, pre-roll-seeded causal `SpeechAgc`
    with soft-knee `tanh` limiter, `SpeakerRmsEma`, speech-only token budgets,
    and O(1) n-gram repetition detection) and `stt_bias.rs` (active-window
    prefix `KeytermTrie` shallow fusion).
  - Adds speculative tail finalization with rollback/commit on resumed speech,
    zero-copy read-only memory-mapped model loading (`seadive-windows::MappedFile`),
    LLC/P-core hybrid CPU topology detection (`ort_llc_thread_config`),
    SHA-256 verified downloads (`seadive_core::sha256_hex`, Silero VAD v6.3
    verification), and persistent `hw_profile.json` (`HardwareProfile`) for
    adaptive `Medium` vs `Small` (Turbo CPU Mode) recommendations.
  - Adds `cache_hit_ratio`, `ms_per_turn`, and `estimated_cost_usd` helpers on
    persisted v3 task telemetry (`seadive-memory`).
- **Benchmark suite (`crates/seadive-bench`):**
  - Adds the `seadive-bench` workspace crate with a 60-task catalog across 6
    workforce domains (`finance`, `dev`, `web`, `windows`, `admin`, `visual`),
    sandboxed task runner, evaluator, scoring, telemetry, side-by-side report
    comparison, and Markdown/HTML report generation.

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
