# Seadive v0.1.1

Release **v0.1.1** improves Windows GPU compatibility, adds first-run onboarding
across GUI, TUI, and CLI, and hardens release packaging portability.

## Highlights

- **Native Windows desktop runtime:** Win32 window discovery, Per-Monitor V2 DPI
  handling, UI Automation, on-demand Windows Graphics Capture, OCR, and
  keyboard/mouse actuation with post-action verification.
- **CLI, terminal UI, and desktop GUI:** `seadive.exe` and `seadive-gui.exe` share
  the same in-process `seadive-session` and orchestration core.
- **Hybrid intelligence:** ten built-in OpenAI-compatible provider presets,
  saved custom endpoints, live model discovery, structured plan validation, and
  compact redacted context.
- **Safety and recovery:** confirmation by default, action validation,
  protected filesystem locations, task cancellation, bounded recovery, and
  persistent action audit history.
- **Browser and system integration:** loopback-only Chrome DevTools Protocol,
  scoped filesystem operations, and bounded process execution without
  model-generated shell expansion.
- **Voice and workflows:** CPU-based Moonshine speech recognition, optional
  hands-free mode, local SQLite history, and precondition-checked workflow replay.

## Download assets

The GitHub Release publishes:

- `SeadiveSetup.exe` — per-user installer for both applications
- `seadive-portable.zip` — portable bundle with both executables and documentation
- `seadive.exe` — standalone CLI/TUI
- `seadive-gui.exe` — standalone desktop GUI
- `SHA256SUMS.txt` — SHA-256 checksums for the release assets

## Platform and notes

- Target platform: Windows 10 (1903+) / Windows 11 x64 with Microsoft Visual C++ 2015–2022 Redistributable (x64).
- Desktop GUI uses `eframe/wgpu` (DirectX 12 native on Windows with Vulkan/GL/WARP fallback) and automatically falls back to `glow` (OpenGL) if needed (`SEADIVE_GUI_RENDERER=wgpu|glow` overrides).
- Both `seadive-gui.exe` and `seadive.exe` (`seadive ui` / `seadive setup`) include a first-run onboarding wizard and ship with zero bundled API keys, credentials, or user data.
- A compatible AI provider is required for model-assisted natural-language
  planning. Local deterministic commands do not require a cloud provider.
- The Moonshine speech model is downloaded separately on first use; it is not
  bundled with the executables.
- Live cloud-provider, microphone, and interactive visual checks depend on
  external credentials or hardware and are not part of the default test run.
- Review the repository's [safety and privacy guidance](https://github.com/Biki-hacker/seadive#safety-and-privacy)
  before enabling automated actions or sending context to a remote provider.

For source-build requirements and verification commands, see the
[README](https://github.com/Biki-hacker/seadive#build-from-source) and
[contributor guide](https://github.com/Biki-hacker/seadive/blob/main/CONTRIBUTING.md).
