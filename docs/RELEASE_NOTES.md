# Seadive v0.1.3

Release **v0.1.3** focuses on agent execution speed, targeting reliability, and
Windows GUI GPU stability—adding parallel wave execution, unified `element_id`
targeting, native `SendInput` mouse actuation, event-driven browser navigation
and window waiting, faster UIA tree queries, and automatic `wgpu` → `glow`
crash recovery.

## What's new in v0.1.3

- **Parallel wave execution & faster turn loop:** Independent plan steps (such
  as app launches, non-conflicting filesystem operations, and distinct browser
  tabs) now run in concurrent waves while preserving safety checks, barriers,
  and output order. Start Menu app lookups overlap with observation, screenshot
  downscaling overlaps with OCR/ONNX Set-of-Marks grounding, and stuck-loop
  thresholds are tightened (`3` repeated plans, `3` consecutive failures, `2`
  vision-only retries).
- **Unified `element_id` targeting:** Assigns non-overlapping integer IDs
  across Set-of-Marks detections, UIA elements, and CDP DOM elements
  (expanded from `32` to `96` DOM elements). Actions targeting a DOM
  `element_id` automatically route to CDP browser actions, and UIA/SoM IDs
  resolve cleanly in execution and annotation overlays.
- **Native `SendInput` mouse actuation & UIA Invoke-first clicks:** Switches
  mouse clicking, dragging, and scrolling to native `SendInput` with
  multi-monitor virtual-desktop absolute coordinates
  (`MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_ABSOLUTE`) and shorter key-combo
  dwell (`15 ms`). Left-clicks on `UiaElement` targets try UIA `Invoke` (then
  `Select`) before falling back to screen coordinates.
- **Faster Windows observation & event-driven waits:** UIA tree walks use a
  single cross-process `FindAllBuildCache` query for interactive controls before
  falling back to BFS, secondary-monitor windows skip unnecessary primary
  monitor captures, launched app waits use `SetWinEventHook` instead of blind
  sleep polling, and executable lookup checks Windows `App Paths` registry keys.
- **Event-driven CDP navigation & Chrome 136+ profile handling:** Subscribes to
  `Page.enable` load events (`Page.loadEventFired`,
  `Page.domContentEventFired`, `Page.frameStoppedLoading`) instead of tight
  `Runtime.evaluate` polling. When CDP is enabled, Chromium launches with
  Seadive's persistent automation `--user-data-dir` and
  `--remote-debugging-port` (required on Chrome 136+), while still stripping
  `--guest` and falling back to the primary logged-in profile when CDP is off.
- **Non-fatal `run_process` exit codes:** Returns `exit_code`, `stdout`, and
  `stderr` directly to the planner so commands with meaningful non-zero codes
  (such as `findstr`, `rg`, and `robocopy`) no longer trigger false fatal turn
  failures.
- **GUI GPU adapter selection & automatic `glow` fallback:** Prefers DirectX 12
  integrated GPUs first (then discrete DX12, Vulkan, GL, and WARP) to avoid
  hybrid-GPU Vulkan device-lost errors. Logs `wgpu` device-lost diagnostics and
  records `wgpu_fallback_version` in GUI preferences so future `Auto` launches
  on the same version switch to `glow` after a `wgpu` renderer panic.
- **LLM latency, prompt caching & parser ergonomics:** Streams chat request JSON
  directly without cloning screenshot bytes into a `serde_json::Value` tree,
  offloads PNG encoding with `tokio::task::block_in_place`, adds Anthropic
  ephemeral `cache_control` for system prompts (with automatic downgrade if
  rejected), adds a compact strict-schema turn prompt, and normalizes common
  model shorthands (`keys` strings, bare `{x,y}` targets, `element_id`, and
  action aliases).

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
