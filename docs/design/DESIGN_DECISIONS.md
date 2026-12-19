# Seadive — Design Decision Records (ADR-style)

**Document:** `docs/design/DESIGN_DECISIONS.md`  
**Last updated:** 2026-12-19

---

## D-001 — Retain `eframe 0.38.1` (`glow`) + Safe `seadive-windows::dwm` Shell

- **Decision:** Keep the existing `eframe 0.38.1` (`glow` OpenGL, `accesskit`, `clipboard`, `system_fonts`) GUI architecture established in `ADR-011`, enhanced with a small safe-wrapped native DWM module in `crates/seadive-windows/src/dwm.rs`.
- **Context:** Seadive requires native Windows 11 polish, high responsiveness, low idle memory/CPU (`SPEC.md` §14.1), `#![forbid(unsafe_code)]` in UI code, zero IPC overhead with `seadive-session`, and MIT/Apache-compatible licensing.
- **Alternatives Considered:**
  1. **WinUI 3 (via `windows-rs` or C++/C#):** Best first-class Mica/XAML, but awkward/verbose COM authoring from Rust, C++/WinRT build/deployment weight, and would rewrite the entire working GUI from scratch.
  2. **Tauri v2 (WebView2 + React/HTML/CSS):** Rich web styling and CSS transitions, but adds Chromium/WebView2 process overhead (~35–80+ MB separate process), IPC serialization boundary, JS/Node build toolchain, and drifts from `ADR-011`.
  3. **Slint:** Clean declarative `.slint` UI, but GPLv3 / royalty-free attribution constraints and full rewrite of existing views.
  4. **Iced (`wgpu`):** Pure Rust Elm-style, but `wgpu` increases idle RAM/VRAM and cold startup compared to `glow`, and introduces another full rewrite.
- **Rationale:** `eframe 0.38.1` links `seadive-session` in-process with zero IPC, keeps binary/RAM footprint lean, already has AccessKit UIA accessibility, uses `skrifa` for crisp fonts, and supports native Win32 DWM attributes via `HasWindowHandle` without leaving Rust.
- **Trade-offs:** Requires custom reusable components (`components.rs`), vector icons (`icons.rs`), and explicit motion engine (`motion.rs`) instead of inheriting browser CSS or XAML control templates.
- **Consequences:** Single pure-Rust workspace, `#![forbid(unsafe_code)]` preserved in `seadive-gui`, zero Node/WebView2 runtime dependency.

---

## D-002 — Mineral Sea-Teal Accent & Dual Warm-Light / Slate-Dark Themes

- **Decision:** Replace the previous high-saturation neon cyan (`#22D3EE`) dark-only theme with **Mineral Sea-Teal** (`#4FB3B8` dark / `#0F6E75` light) across **Obsidian Slate** (dark) and **Warm Alabaster** (light).
- **Context:** Seadive must feel calm for all-day use, connect naturally to `assets/seadive-icon.png`, and avoid neon cyberpunk / generic AI purple clichés.
- **Alternatives Considered:** Pure `#000000` black + cyan; Linear-style indigo/violet; pure `#FFFFFF` white + system blue.
- **Rationale:** Neutral blue-slate dark (`#171A21`) and warm limestone light (`#F4F2ED`) reduce eye strain while allowing delicate 1 px top highlights and soft shadows to read cleanly. Mineral sea-teal delivers `>= 5.5:1` / `7.9:1` contrast without glare.
- **Trade-offs:** Dual themes require every component to read exclusively from `ColorPalette` and be visually tested in both modes.
- **Consequences:** Automated WCAG contrast unit tests protect both palettes from accidental regressions.

---

## D-003 — Matched Native Windows 11 Title Bar vs Custom Frameless Chrome

- **Decision:** Retain the native Windows 11 frame (`with_decorations(true)`) and tint it seamlessly using `DwmSetWindowAttribute` (`DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND`, `DWMWA_CAPTION_COLOR`, `DWMWA_BORDER_COLOR`, `DWMWA_TEXT_COLOR`). Evaluate `DWMSBT_MAINWINDOW` (Mica) empirically with live screenshots.
- **Context:** Frameless custom title bars in `winit`/`eframe` frequently lose Windows 11 Snap Layouts flyouts, native shadow animations, and crisp 8-edge DPI resize hit-testing.
- **Alternatives Considered:** `with_decorations(false)` with manual `egui` caption buttons and drag zone.
- **Rationale:** Matched native DWM chrome gives 100% genuine Windows 11 behavior while blending seamlessly with the app's sidebar/header color — identical to VS Code, Windows Terminal, and 1Password. Empirical testing on Windows 11 Build 26200 (`eframe::Renderer::Glow`) showed `Solid` DWM-matched chrome renders razor-sharp across every resize (`1280×720`, `1366×768`, `1480×940`, `1920×1080`) with zero compositor glitches, while `with_transparent(true)` + `DWMSBT_MAINWINDOW` (Mica) remains selectable in Settings → Appearance → Window Material (taking full effect on restart).
- **Trade-offs:** Standard Windows caption height (`~32 px` at 100% DPI) sits above the client area rather than overlaying sidebar content inside the caption band; `Mica` defaults to `off` (`Solid`) for rock-solid OpenGL compositor reliability.
- **Consequences:** Zero broken Snap Layouts, zero custom resize-drag bugs, rock-solid multi-monitor DPI behavior.

---

## D-004 — Runtime System Fonts (`Segoe UI` + `Cascadia Mono`)

- **Decision:** Load `segoeui.ttf`, `seguisb.ttf`, `segoeuib.ttf`, and `CascadiaMono.ttf` dynamically from `%WINDIR%\Fonts` at startup (with fallback to `egui`'s bundled default fonts).
- **Context:** Bundling TTF font files inflates `seadive-gui.exe` and requires redistribution license tracking; Microsoft `Segoe UI` cannot be redistributed.
- **Alternatives Considered:** Bundling static `Inter` / `Geist` TTF files (~1.2–2 MB extra binary size); keeping default `Ubuntu-Light` / `Hack`.
- **Rationale:** `Segoe UI` (Regular/SemiBold/Bold) + `Cascadia Mono` are preinstalled on Windows 11, offer crisp native optical readability and tabular numerals, add `0` bytes to the binary, and comply cleanly with licensing.
- **Trade-offs:** On non-Windows or stripped environments, layout falls back cleanly to `egui`'s bundled default fonts.
- **Consequences:** Distinct visual authority matching native Windows 11 applications with zero binary bloat.

---

## D-005 — Pure Vector `egui::Painter` Icon Set (No Font Icon Atlas)

- **Decision:** Build `crates/seadive-gui/src/icons.rs` with original 24×24 normalized vector stroke paths following Lucide's uniform 1.5–1.65 pt outline grammar.
- **Context:** Mixing Unicode glyphs (`▸`, `✓`, `×`) and emojis yields uneven optical sizing, missing glyphs, and broken stroke harmony across DPI scales.
- **Alternatives Considered:** Embedding a Fluent/Lucide icon TTF font (~300–600 KB) or raster PNGs (`egui_extras` + `image` crate).
- **Rationale:** Vector `egui::Painter` primitives add zero dependencies, stay razor-sharp at 100%–200% DPI, tint dynamically with any `Color32`, and keep identical stroke weight across every view.
- **Trade-offs:** Adding a new icon requires authoring a short geometric path helper function.
- **Consequences:** Completely unified visual weight and zero blurry bitmap assets.

---

## D-006 — Settling Motion Engine (`motion.rs`) & Zero Idle CPU

- **Decision:** Implement an interruptible easing/tween engine modeled on M3 curves + Rive settling, honoring `SPI_GETCLIENTAREAANIMATION` and a persisted `MotionMode` override.
- **Context:** Smooth desktop microinteractions must never violate `SPEC.md` §14.1 idle CPU `< 1%`.
- **Alternatives Considered:** Continuous `request_repaint()` loop at 60 FPS; integrating C++ Rive runtime.
- **Rationale:** Computing O(1) cubic-bezier transitions and requesting repaints solely while `needs_repaint == true` (or recording/running) achieves fluid 60 FPS transitions and `0` FPS idle rest.
- **Trade-offs:** Subtle ambient animations are restricted exclusively to active states (`OBSERVING`, `PLANNING`, `EXECUTING`, `AWAITING APPROVAL`, mic recording).
- **Consequences:** Responsive tactile feel with negligible idle power/CPU cost.

---

## D-007 — Standalone `gui-prefs.json` for Pure UI Preferences

- **Decision:** Store pure desktop UI preferences (`theme_mode`, `motion_mode`, `sidebar_collapsed`, `show_raw_logs`) in `%APPDATA%\Seadive\gui-prefs.json`, separate from `%APPDATA%\Seadive\config.toml`.
- **Context:** `AppConfig` uses `#[serde(deny_unknown_fields)]` and is shared by CLI/TUI/core crates.
- **Alternatives Considered:** Adding GUI-only fields into `seadive-core::AppConfig`.
- **Rationale:** Keeps `seadive-core` and CLI completely clean and backwards-compatible with existing `config.toml` files; runtime settings (`timeout_ms`, `max_retries`, `log_level`, `vision_enabled`) still persist directly to `config.toml` via `save_config`.
- **Trade-offs:** Two small config files under `%APPDATA%\Seadive\` (`config.toml` for runtime, `gui-prefs.json` for GUI appearance).
- **Consequences:** Zero churn in `seadive-core` and clean separation of concerns.
