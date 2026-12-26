# Seadive v0.2.0

Release **v0.2.0** upgrades Seadive's screen overlay into a 100% CPU-only
sparse multi-surface drawing engine with sanitized static SVG rendering,
selective `WDA_EXCLUDEFROMCAPTURE` self-isolation, bottom-right drawing controls,
and improved annotation routing and provider resilience.

## What's new in v0.2.0

- **CPU-only sparse multi-surface overlay engine (`seadive-windows`):**
  - Replaces the single flat overlay surface with a modular
    `crates/seadive-windows/src/overlay/` engine (`Direct2D` software +
    `DirectWrite` + pure-Rust `resvg 0.45.1`, Apache-2.0/MIT, with zero GPU/D3D
    or browser-runtime dependency).
  - Supports vector and UI primitives (`box`, `circle`, `ellipse`, `line`,
    `arrow`, `polyline`, `spline`, `arc`, `bezier`, `path`, `text`, `badge`,
    `card`, `progress`, and `svg`), `#RRGGBB[AA]` colors, stroke widths, dashed
    and filled styles, opacity, font sizing, bold text, arrow head styles,
    z-ordering, rotation, self-stopping animations (`fade_in`, `draw_in`,
    `pulse`), TTL expiry, per-monitor spotlight cutouts (capped at 65% opacity),
    and debounced `SetWinEventHook` window-anchor tracking.
  - Clusters distant shapes across up to 12 compact layered HWNDs per monitor
    DPI so sparse drawings stay cheap in memory and CPU.
- **Selective capture self-isolation & anti-spoofing:**
  - Permanently enforces `WDA_EXCLUDEFROMCAPTURE` on the floating notch and its
    4 buttons, virtual cursor, controls strip (`AI Overlay · Turn Off
    [Ctrl+Alt+X]`, `Yes`/`No`), and `ConfirmYesNo` / `UserQuestion` / centered
    cards.
  - Annotation and spotlight surfaces default to excluded and unmask
    (`WDA_NONE` + `DwmFlush()`) strictly during explicit local verification
    capture, re-masking immediately via an RAII drop guard before any LLM call.
  - Hides freeform annotation and spotlight surfaces whenever `ConfirmYesNo`
    is visible so drawings cannot obscure or spoof approval controls.
- **Static SVG sanitizer (`overlay/svg.rs`):**
  - Compiles `resvg` with `raster-images`, `svgz`, and `memmap-fonts` disabled
    and hard-rejects all image hrefs.
  - Blocks `<!DOCTYPE`/`<!ENTITY`, `<script>`, `<foreignObject>`, `<iframe>`,
    `<object>`, `<embed>`, audio/video/image elements, animations, `<link>`,
    `on*=`/`src=` attributes, external/`data:` URLs, and non-`#id` `url()`
    references; caps size (`32 KiB`), elements (`512`), depth (`24`), and
    dimensions (`2048×2048` px), with a bounded 16-entry BGRA8 cache.
- **Bottom-right drawing controls (`overlay/mod.rs`):**
  - Docks drawing-task text cards and the standalone **`AI Overlay · Turn Off
    [Ctrl+Alt+X]`** pill at the bottom-right corner above the taskbar (leaving
    `guide` callouts near their targets and `ConfirmYesNo` dialogs centered).
  - Enlarges the drawing-specific **`AI Overlay · Turn Off [Ctrl+Alt+X]`** pill
    to `320 × 40 px` (`15 DIP` bold, `1.8 px` border, `20 px` capsule radius)
    for clear visibility without obscuring the scene.
- **Annotation routing, schema & provider resilience (`seadive-core`, `seadive-intelligence`, `seadive-agent`):**
  - Routes screen/overlay/SVG/`circles`/`boxes around` requests directly to
    `annotate_screen` instead of launching MS Paint unless an explicit canvas
    app is named, and adds parser aliases (`overlay`, `draw_overlay`,
    `draw_svg`).
  - Accepts `center` as a serde alias for `ScreenAnnotation::point` (matching
    `CanvasPrimitive`) and lists `rx`, `ry`, `start_deg`, and `end_deg` in
    `ACTION_SCHEMA_SPEC`.
  - Defaults `Google`, `DeepSeek`, and `*.sarvam.ai` endpoints to
    `json_object` mode and automatically downgrades strict `json_schema`
    requests to `json_object` on timeout.
  - Adds local `visible_pixels == 0` warnings, `+140 px` ROI verification crops
    when annotations cover `< 60%` of the frame without a spotlight, and a
    bounded `consecutive_observe_only_turns` guard (warns at 3, stops at 5).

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
- Overlays run strictly on CPU (`Direct2D` software + `DirectWrite` + `resvg`),
  supporting HDR monitors via SDR BGRA8 layered surfaces mapped by Windows' SDR
  white-level slider.
- API keys stored in `keys.dpapi` are encrypted for the current Windows user
  account via DPAPI (`CryptProtectData`); they are never written to
  `config.toml` or printed in full by the UI/CLI.
- Desktop GUI uses `eframe/wgpu` (preferring DirectX 12 integrated GPU, then
  discrete DX12, Vulkan, GL, and WARP) and automatically falls back to `glow`
  (OpenGL) if needed (`SEADIVE_GUI_RENDERER=wgpu|glow` overrides).
- Both the Moonshine speech model (`~257 MiB`) and the `OmniParser-icon_detect`
  ONNX model (`~3.08 MiB`) are downloaded on demand via the Setup Wizard,
  Settings, or `seadive voice download` / `seadive vision download`; neither is
  bundled with the executables.
- Review the repository's [safety and privacy guidance](https://github.com/Biki-hacker/seadive#safety-and-privacy)
  before enabling automated actions or sending context to a remote provider.

For source-build requirements and verification commands, see the
[README](https://github.com/Biki-hacker/seadive#build-from-source) and
[contributor guide](https://github.com/Biki-hacker/seadive/blob/main/CONTRIBUTING.md).
