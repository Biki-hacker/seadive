# Seadive — Reference Library & Attribution

**Document:** `docs/design/REFERENCE_LIBRARY.md`  
**Last updated:** 2026-12-19

---

## 1. Official Design Systems & Platform Documentation

| Resource | URL | Relevance |
|---|---|---|
| Microsoft Fluent 2 Design System | https://fluent2.microsoft.design/ | Windows 11 design language, spacing, elevation, typography |
| Fluent 2 Materials | https://fluent2.microsoft.design/material | Mica vs Acrylic vs Solid vs Smoke taxonomy and battery-saver behavior |
| Fluent 2 Motion | https://fluent2.microsoft.design/motion/ | Natural, functional, consistent desktop motion principles |
| Windows App Design Guidelines | https://learn.microsoft.com/en-us/windows/apps/ | Native windowing, Snap Layouts, DPI, keyboard access |
| Win32 `DwmSetWindowAttribute` | https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmsetwindowattribute | Dark caption, corner preference, caption/border color, Mica backdrop |
| Apple HIG — General | https://developer.apple.com/design/human-interface-guidelines/ | Clarity, calm hierarchy, accessibility fundamentals |
| Apple HIG — Designing for macOS | https://developer.apple.com/design/human-interface-guidelines/designing-for-macos/ | Refined desktop chrome, sidebars, toolbars, keyboard shortcuts |
| Apple HIG — Motion | https://developer.apple.com/design/human-interface-guidelines/motion | Purposeful, fast, interruptible motion & Reduce Motion accessibility |
| Material Design 3 | https://m3.material.io/ | Easing curves (`emphasized`, `decelerate`, `accelerate`) and enter/exit asymmetry |
| Rive Documentation | https://rive.app/docs/ | State-machine motion architecture and **settling** optimization |

---

## 2. Reference Applications Studied

| App | Official URL | Design Aspect Referenced |
|---|---|---|
| Linear | https://linear.app/ | Deep neutral luminance ladder, single restrained accent, `⌘K` palette, crisp status glyphs |
| Raycast | https://www.raycast.com/ | Command-first recessed input well, inline keycaps, keyboard-first flow |
| Things 3 | https://culturedcode.com/things/ | Calm warm-light hierarchy, quiet spacing, uncluttered completion feel |
| Arc | https://arc.net/ | Clear navigation rail vs primary canvas separation |
| Craft | https://www.craft.do/ | Refined paper-on-stone warmth and gentle card elevation |
| Notion | https://www.notion.so/ | Progressive disclosure for technical detail |
| macOS System Settings | https://developer.apple.com/design/human-interface-guidelines/designing-for-macos/ | Flat, grouped, scannable settings rows |
| Apple Shortcuts | https://support.apple.com/guide/shortcuts-mac/welcome/mac | Sequential vertical automation step timeline |
| Microsoft PowerToys | https://learn.microsoft.com/en-us/windows/powertoys/ | Windows 11 native utility UX and theme sync |
| Windows Terminal | https://github.com/microsoft/terminal | Crisp monospace technical logs and tabular numbers |
| 1Password | https://1password.com/ | Trust-oriented confirmation surfaces and clear secret masking |
| Superhuman | https://superhuman.com/ | Zero-latency keyboard feedback and snappy micro-transitions |

---

## 3. Fonts, Iconography & Asset Attribution

| Asset / Resource | Source / License | Usage in Seadive | Redistributed in Binary? |
|---|---|---|---|
| **Segoe UI** (`segoeui.ttf`, `seguisb.ttf`, `segoeuib.ttf`) | Microsoft Windows 11 system font (proprietary OS component) | Loaded directly from `%WINDIR%\Fonts` at runtime for crisp native UI typography | **No** (runtime OS load only; falls back to `egui` defaults if absent) |
| **Cascadia Mono** (`CascadiaMono.ttf`) | Microsoft Windows 11 / Cascadia Code (SIL Open Font License 1.1) — https://github.com/microsoft/cascadia-code | Loaded from `%WINDIR%\Fonts` at runtime for tabular numerals, fingerprints, endpoints, logs | **No** (runtime OS load only) |
| **Geist / Inter** *(researched alternative)* | SIL OFL 1.1 (https://github.com/vercel/geist-font, https://rsms.me/inter/) | Evaluated as bundled fallback; deferred to keep `seadive-gui.exe` lean | **No** |
| **Vector Stroke Icons** (`crates/seadive-gui/src/icons.rs`) | Original Rust `egui::Painter` geometric paths following Lucide 24×24 outline grammar (Lucide reference: ISC License, https://lucide.dev/) | Uniform 1.5–1.65 pt monochrome vector icons across all views | Original code (MIT/Apache-2.0 workspace) |
| **Fluent System Icons** *(researched alternative)* | MIT License — https://github.com/microsoft/fluentui-system-icons | Evaluated; custom vector painter avoids font atlas bloat and keeps exact stroke harmony | **No** |
| **Seadive App Icon** (`assets/seadive-icon.png`, `assets/seadive.ico`) | Existing repository original asset | Window icon, taskbar icon, installer icon, brand anchor | Yes (existing asset) |

---

## 4. Rust Framework & Crate References

- `eframe` / `egui` `0.38.1` (MIT / Apache-2.0) — https://github.com/emilk/egui
- `raw-window-handle` `0.6.2` (MIT / Apache-2.0 / Zlib) — https://github.com/rust-windowing/raw-window-handle (already locked via `eframe`)
- `windows` `0.101.0` (MIT / Apache-2.0) — https://github.com/microsoft/windows-rs
- `serde` / `serde_json` (MIT / Apache-2.0) — already workspace dependencies

No external raster images or unverified web downloads were bundled into the application.
