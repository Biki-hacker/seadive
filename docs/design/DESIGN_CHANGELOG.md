# Seadive — Design System Changelog

All notable changes to Seadive's visual identity, design tokens, components, motion specification, and desktop shell are recorded here.

---

## 2026-12-19 — v0.2.0 Visual Identity & Tactile Swiss Redesign

### Added
- Complete design documentation suite under `docs/design/`: `RESEARCH.md`, `DESIGN.md`, `DESIGN_SYSTEM.md`, `MOTION_SPEC.md`, `UX_ARCHITECTURE.md`, `COMPONENT_CATALOG.md`, `REFERENCE_LIBRARY.md`, `DESIGN_DECISIONS.md`, and `DESIGN_CHANGELOG.md`.
- Safe-wrapped native Windows 11 DWM & accessibility helpers in `crates/seadive-windows/src/dwm.rs` (`apply_window_chrome`, `WindowBackdrop`, `system_uses_dark_mode`, `system_prefers_reduced_motion`).
- Dual theme token system (`Obsidian Slate` dark & `Warm Alabaster` light) with **Mineral Sea-Teal** accent (`#4FB3B8` dark / `#0F6E75` light) and automated WCAG 2.2 AA contrast verification tests in `crates/seadive-gui/src/tokens.rs`.
- Runtime `Segoe UI` (Regular, SemiBold, Bold) + `Cascadia Mono` typography loader (`crates/seadive-gui/src/theme.rs`) with graceful fallback to bundled `egui` fonts.
- Pure-vector 24×24 outline icon set (`crates/seadive-gui/src/icons.rs`).
- Settling interruptible motion engine (`crates/seadive-gui/src/motion.rs`) honoring `SPI_GETCLIENTAREAANIMATION` and `MotionMode` (`System` / `Full` / `Reduced`).
- Typed execution timeline model (`crates/seadive-gui/src/timeline.rs`) driven directly by real `SessionEvent` emissions (no string scraping, no raw chain-of-thought).
- Reusable design-system component library (`crates/seadive-gui/src/components.rs`).
- Global `Ctrl+K` Quick Jump command palette and Smoke-scrim Safety Approval modal (`crates/seadive-gui/src/modals.rs`).
- Persisted GUI preferences (`%APPDATA%\Seadive\gui-prefs.json`) via `crates/seadive-gui/src/prefs.rs`.
- Redesigned modular screens under `crates/seadive-gui/src/views/`: `console.rs` (Home / Command Center + Execution Timeline), `history.rs` (searchable/filterable Activity), `workflows.rs` (Saved Workflows with inline delete confirm), `providers.rs` (Providers & `/models`), and `settings.rs` (Appearance, Motion, Safety, Runtime `config.toml`, Voice/Vision models, Diagnostics & Benchmarks, About & Roadmap).

### Changed
- Replaced harsh neon cyan (`#22D3EE`) dark-only styling with calm **Mineral Sea-Teal** + neutral slate / warm alabaster surface hierarchy and subtle neumorphic top highlight lips & recessed input wells.
- Upgraded window chrome from unstyled default Win32 frame to DWM-matched dark/light caption, rounded corners (`DWMWCP_ROUND`), and subtle border color. Defaulted `use_mica` to `false` (`Solid` DWM-matched chrome) after empirical Windows 11 Build 26200 screenshot QA showed zero OpenGL compositor glitches; `Mica` remains selectable in Settings → Appearance → Window Material.
- Upgraded Approval modal to clearly separate `MODIFYING` (amber) and `CONSEQUENTIAL` (red) operations with distinct action button hierarchy and Smoke backdrop scrim.
- Upgraded Console raw log wall to structured progressive-disclosure Execution Timeline (raw log toggleable on demand).

### Fixed (Stage G/H Live Visual QA)
- Fixed `surface_card` / `surface_card_accent` vertical layout inside `ui.horizontal_top` (resolved stacked rows in Activity and Workflows).
- Fixed `centered_column` height calculation using `ui.scope_builder` so `Recent Activity` and `Execution Timeline` receive exact remaining panel height.
- Fixed `agent_state_pill`, `segmented_control`, and header `Jump [Ctrl+K]` button sizing/ordering inside `Layout::right_to_left`.
- Fixed Activity approval badge color matching `"approved"` (green) instead of only `"approve"`, suppressed `0 ms` duration noise when start/end timestamps match, added single-line pixel-exact ellipsis (`…`), fixed Quick Jump palette row spacing/height (`298 pt`, 8 complete rows), fixed sidebar bottom status card vertical sizing, added scrollbar right breathing room in Providers/Settings, made Settings Theme/Motion descriptions reflect the active choice, and stripped UTF-8 BOM when reading `gui-prefs.json`.

### Removed
- Removed ad-hoc hardcoded RGB literals and unstyled default `egui` widgets across views.

---

## 2026-12-19 — v0.1.0 Initial Desktop GUI Baseline (ADR-011)

- First working `seadive-gui` (`eframe 0.38.1`, `glow` OpenGL) with smoked-obsidian dark palette, electric cyan accent (`#22D3EE`), five basic tabs (`Console`, `Providers`, `History`, `Workflows`, `Diagnostics`), and basic Approval window.
