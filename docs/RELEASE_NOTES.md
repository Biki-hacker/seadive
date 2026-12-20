# Seadive v0.1.2

Release **v0.1.2** adds an independent custom agent cursor, provider- and
model-specific thinking modes across all 10 built-in providers, clickable
always-on-top overlays with global hotkeys, global notch shortcuts, persisted
approval mode, primary Chrome profile launching, GUI/CLI GitHub self-updates,
and stability hardening across Intel, AMD, and ARM64 Windows PCs.

## What's new in v0.1.2

- **Independent custom agent cursor (`assets/cursor.png`):** Seadive renders its
  own click-through pointer with a click ripple and dispatches background mouse
  messages (`PostMessageW`) so your physical OS cursor stays unbothered.
- **Provider- and model-specific thinking modes:** Supports `auto`, `off`,
  `minimal`, `low`, `medium`, `high`, and `xhigh` mapped accurately for OpenAI,
  Google Gemini, Anthropic Claude, OpenRouter, Groq, DeepSeek, Mistral AI, xAI
  (Grok), Together AI, and local Ollama, with automatic fallback if a model
  rejects thinking fields.
- **Interactive always-on-top overlays & global hotkeys:** Annotation overlays
  and centered Yes/No confirmation cards stay strictly topmost, include
  clickable **Turn Off**, **Yes**, and **No** buttons on a non-click-through
  sibling control bar (keeping highlight shapes click-through), and work while
  Seadive is unfocused or minimized (`Ctrl+Alt+X` turn off, `Ctrl+Alt+Y` yes,
  `Ctrl+Alt+N` no).
- **Global notch shortcuts:** All four floating Hands-Free notch buttons now
  have global shortcuts while visible: `Ctrl+Alt+M` (Mute), `Ctrl+Alt+P`
  (Pause/Resume), `Ctrl+Alt+S` (Stop), and `Ctrl+Alt+T` (Toggle Type input).
- **Remembered approval mode:** Both CLI (`seadive` / `seadive ui` /
  `seadive ask`) and GUI now persist and restore your last selected approval
  mode in `%APPDATA%\Seadive\config.toml` (`[preferences].approval_mode`).
- **Primary logged-in Chrome profile:** Launching Chrome (or other Chromium
  browsers) now reads `Local State` to open the requested profile—or the
  primary logged-in profile—instead of guest mode or a blank Seadive profile.
- **GitHub Releases self-updater (GUI & CLI) + CLI `F3` Settings:**
  - Checks `Biki-hacker/seadive` releases with SHA-256 verification against
    `SHA256SUMS.txt` and safe Windows `.new`/`.old` binary replacement.
  - GUI Settings includes auto-check on startup, manual check/install, updates
    `seadive.exe` alongside the GUI when installed, and displays a **Restart
    App** button in the top header bar left of the model name card.
  - `seadive update [--check]` provides CLI updates directly, and **`F3`** now
    opens **Settings** (including Moonshine STT download/preload, thinking mode,
    approval mode, runtime tuning, and updater controls) in both TUI and GUI.
- **Stability & Intel/AMD/ARM64 hardening:** Moved lazy COM/UIA initialization
  off the GUI thread, stopped worker-thread panics from freezing the UI with a
  modal dialog, gated transparent `wgpu` Mica to Windows 11 (build 22000+), and
  hardened ONNX Runtime thread spinning and CPU affinity fallback across Intel,
  AMD, and ARM64 hosts.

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
- Desktop GUI uses `eframe/wgpu` (DirectX 12 native on Windows with
  Vulkan/GL/WARP fallback) and automatically falls back to `glow` (OpenGL) if
  needed (`SEADIVE_GUI_RENDERER=wgpu|glow` overrides).
- Pure background `PostMessageW` mouse dispatch avoids moving your physical
  cursor; elevated/UIPI apps or raw-input canvases that ignore synthetic
  `WM_MOUSE*` messages cannot be driven without a kernel virtual pointer driver
  or moving the OS cursor.
- Chrome 136+ blocks `--remote-debugging-port` on the default `User Data`
  directory, so launching your logged-in profile uses UIA/vision fallback
  unless CDP is already running on a custom profile.
- The Moonshine speech model is downloaded separately on demand via `F3`
  Settings (`seadive voice download`); it is not bundled with the executables.
- Review the repository's [safety and privacy guidance](https://github.com/Biki-hacker/seadive#safety-and-privacy)
  before enabling automated actions or sending context to a remote provider.

For source-build requirements and verification commands, see the
[README](https://github.com/Biki-hacker/seadive#build-from-source) and
[contributor guide](https://github.com/Biki-hacker/seadive/blob/main/CONTRIBUTING.md).
