# Seadive v0.1.6

Release **v0.1.6** introduces anchored hybrid DOM/UIA diffs with persistent
`element_id` stability, OpenAI `prompt_cache_key` prefix caching,
`look_at_region` high-resolution ROI zoom, diff-based local step assertions
(`assert_dom_change`, `assert_screen_change`, `assert_focus_changed`), a
task-scoped `EventBus` with `WinEventWatcher`, CDP `MutationObserver` /
network-idle helpers, speculative local speech-onset pre-warming, and updated
README documentation.

## What's new in v0.1.6

- **Anchored hybrid DOM/UIA diffs & persistent `element_id`s:** Introduces
  `ElementAnchorState` to keep `element_id` mappings stable across turns within
  the same window/URL scope. Subsequent turns emit compact diff payloads
  (`is_diff: true`, changed elements, and `removed_element_ids`) while keeping
  full elements locally for resolution; full snapshots refresh every 5th turn,
  on window/URL change, on failure, or when ≥30% of elements change.
- **Prefix-cache optimization (`prompt_cache_key`):** Orders `CompactContext`
  fields with task-invariant fields first and volatile state last, and sends a
  static `prompt_cache_key` on OpenAI endpoints (with automatic downgrade if an
  endpoint rejects the field).
- **High-resolution region zoom (`look_at_region`):** Adds a read-only
  `LookAtRegion { rect }` action (`>= 16x16` physical screen pixels) that crops
  and delivers a full-detail ROI vision frame on the next turn without losing
  physical coordinate alignment.
- **Diff-based local step assertions:** Adds `VerificationSpec` variants
  `assert_dom_change`, `assert_screen_change`, and `assert_focus_changed` with
  pre-action `AssertionBaseline` capture and `verify_with_baseline` execution
  in the orchestrator (supporting both serial steps and parallel waves) so
  sequential UI chains stop immediately on mismatch.
- **Task-scoped `EventBus` & `WinEventWatcher`:** Adds an in-process broadcast
  + lossless watch-revision `EventBus` in `seadive-runtime` and a Win32
  `WinEventWatcher` in `seadive-windows` for event-driven window/focus waits
  without busy polling.
- **CDP `MutationObserver` & network-idle tracking:** Adds
  `read_dom_change_marker`, `wait_for_dom_change`, and `wait_for_network_idle`
  (tracking non-streaming `Network.requestWillBeSent` / `loadingFinished` /
  `loadingFailed` events) to `CdpSession`.
- **Hands-Free local pre-warming:** Speculatively refreshes Start Menu,
  browser, and window caches on speech onset (cooldown-gated every 15 s, zero
  LLM calls, zero actuation).
- **Updated documentation:** Refreshes [README.md](https://github.com/Biki-hacker/seadive/blob/main/README.md)
  with anchored diffs, event-bus architecture, performance snapshot, and
  stop-control guidance.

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
