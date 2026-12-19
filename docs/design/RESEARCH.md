# Seadive — Desktop UI/UX Research Report

**Status:** Baseline complete (Stage B)  
**Scope:** Native Windows 11 desktop computer-use agent (`crates/seadive-gui`, `eframe 0.38.1` + `seadive-windows` DWM)  
**Last updated:** 2026-12-19

---

## 1. Research Objective

Before redesigning Seadive's desktop interface, we investigated official platform design systems, modern desktop utility applications, motion specifications, typography/icon licensing, and Rust desktop GUI frameworks to synthesize one coherent visual language: **quiet precision, soft depth, and intelligent clarity**.

---

## 2. Design Systems Investigated

### Microsoft Fluent 2 (`fluent2.microsoft.design`, `learn.microsoft.com/en-us/windows/apps/`)
- **Elements studied:** Material taxonomy (`Mica`, `Acrylic`, `Solid`, `Smoke`), motion principles (functional, natural, consistent, appealing), Windows 11 `DwmSetWindowAttribute` APIs (`DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMWA_WINDOW_CORNER_PREFERENCE`, `DWMWA_CAPTION_COLOR`, `DWMWA_BORDER_COLOR`, `DWMWA_TEXT_COLOR`, `DWMWA_SYSTEMBACKDROP_TYPE`).
- **Why it works:** Mica samples the desktop wallpaper once at initialization for negligible steady-state GPU cost while clearly separating active and unfocused windows. Smoke dimming creates unmistakable focus isolation for safety modals.
- **Applicable to Seadive:** Use Mica selectively for long-lived shell chrome (sidebar / title backdrop) where compositor alpha works cleanly with OpenGL; use matched `DWMWA_CAPTION_COLOR` / `DWMWA_BORDER_COLOR` / `DWMWCP_ROUND` for native Windows 11 Snap Layouts and resize frames; use Smoke scrim behind Approval modals; honor `SPI_GETCLIENTAREAANIMATION` for reduced motion.
- **Do not copy:** Heavy multi-layer ribbon/toolbar clutter or bright Windows system blue everywhere.
- **Performance / accessibility concerns:** Acrylic live blur adds GPU cost and disables under battery saver; avoid Acrylic on scrolling or frequently updated panels. Fallback cleanly to solid shell tint when Mica or transparency is unavailable.

### Apple Human Interface Guidelines (`developer.apple.com/design/human-interface-guidelines/`)
- **Elements studied:** macOS spatial calm, title/toolbar restraint, sidebar hierarchy, and Motion guidance (purposeful, fast, interruptible, never solely conveying state through animation, honoring Reduce Motion).
- **Why it works:** Desktop tools stay open for hours; generous breathing room and restrained chrome reduce fatigue and keep focus on user work.
- **Applicable to Seadive:** Generous internal padding, calm sidebar proportion (208 pt expanded, collapsible to icon rail), clear typographic distinction between primary task text and metadata, paired text + icon + color + motion state communication.
- **Do not copy:** macOS traffic-light window controls, Aqua gloss, or non-native menu conventions on Windows 11.

### Material Design 3 (`m3.material.io`)
- **Elements studied:** Easing and duration token pairing (`emphasized`: `cubic-bezier(0.2, 0.0, 0.0, 1.0)`, `emphasized.decelerate`: `cubic-bezier(0.05, 0.7, 0.1, 1.0)`, `emphasized.accelerate`: `cubic-bezier(0.3, 0.0, 0.8, 0.15)`), asymmetric enter/exit durations (exits ~40–50% faster than enters).
- **Why it works:** Asymmetric easing produces crisp take-offs and calm landings; faster exits prevent dialogs and popovers from lingering when dismissed.
- **Applicable to Seadive:** Adopt M3-style asymmetric decelerate-on-enter / accelerate-on-exit curves compressed into desktop-snappy durations (80–260 ms instead of mobile 400–500 ms).
- **Do not copy:** Oversized rounded pill cards, floating action buttons, or mobile-scale 500 ms transitions that feel sluggish on a mouse/keyboard desktop.

### Rive (`rive.app`, `rive.app/docs/`)
- **Elements studied:** State-machine-driven motion architecture and **settling** optimization (halting frame advancement completely when a state reaches equilibrium).
- **Why it works:** Expressive interactive transitions cost ~0% CPU/GPU when idle because the runtime sleeps until an input or state change occurs.
- **Applicable to Seadive:** Apply the *settling* principle directly in `seadive-gui/src/motion.rs` — request repaint frames ONLY while a transition tween or active recording/execution state is in flight; once settled, stop calling `request_repaint()` entirely so idle CPU stays near `0%`.
- **Do not copy / defer:** Do not embed the C++ Rive runtime dependency — pure `egui::Painter` vector paths + cubic-bezier state machines achieve zero extra binary size and 100% `#![forbid(unsafe_code)]`.

---

## 3. Reference Applications Studied

| Reference Application | Specific Elements Studied | Why It Works | Principles Applicable to Seadive | Do Not Copy | Implementation Technique / Notes |
|---|---|---|---|---|---|
| **Linear** | Deep slate-charcoal dark surfaces (`#08090a`–`#16191f` family), luminance-ladder layering, single restrained accent, tight heading tracking, `⌘K` palette, calm status glyphs | Zero visual noise; status and priority remain instantly scannable at high density | Layered neutral surfaces with hairline borders, subtle top-edge highlight, single calm accent (`mineral sea-teal`), `Ctrl+K` quick jump | Linear's purple/indigo brand hue, issue-tracker kanban structure | Custom `ColorTokens` luminance ladder + `egui::Painter` 1px highlight lip |
| **Raycast** | Command-first central anchor, crisp inline shortcut keycaps, recessed search/input bar, instantaneous keyboard navigation | Eliminates menu hunting; trains power users naturally via subtle keycap labels | Prominent recessed command bar on Command Center, keycap chips (`F2`, `F5`, `Ctrl+K`), instant focus return | Raycast's coral-red accent, floating launcher-only form factor | `components::recessed_input_frame` + `keycap()` component |
| **Things 3** | Warm, spacious light-mode hierarchy, effortless completion satisfaction, quiet metadata placement | Feels calm and trustworthy for all-day desktop use | Warm alabaster light palette (`#EFECE6` / `#F5F3EF` / `#FBFBF9`), generous vertical rhythm, calm check/status glyphs | Consumer to-do metaphors, playful rounded checkboxes | Light `ColorTokens` tuned away from sterile `#FFFFFF` |
| **Craft** | Editorial typography, crisp paper-on-stone layering, gentle shadows distinguishing document cards from canvas | Content reads cleanly without heavy borders dividing every block | Elevated ivory/slate cards over subtle tinted canvas; whitespace before dividers | Document-block editor chrome, decorative cover imagery | `elevation_card` frame with 1px stroke + soft ambient shadow |
| **1Password** | Trust-oriented confirmation & vault surfaces, unmistakable security state communication, credential masking | High-stakes actions look visibly serious without inducing panic | Approval modal separates `READ`/`REVERSIBLE`/`MODIFYING`/`CONSEQUENTIAL`, masks API keys, displays BLAKE3 fingerprint clearly | Vault categories, bright blue branding | Dedicated `modals::render_approval_modal` with danger/warn hierarchy |
| **Superhuman** | Zero-latency keyboard feedback, short micro-transitions, decisive focus ring clarity | Speed builds trust; every keypress acknowledges immediately | 80–120 ms press/hover feedback, instant focus ring, interruptible transitions | Email triage layout, aggressive dark neon gradients | `MotionState` interruptible lerp/bezier helpers |
| **Arc** | Clean sidebar proportions, contextual spatial separation between navigation rail and primary canvas | Navigation stays anchored and quiet while content takes center stage | Collapsible sidebar rail with animated active pill indicator and subtle section spacing | Playful consumer themes, vertical browser tab folders, heavy gradients | Animated vertical indicator bar + tinted selected pill |
| **Notion** | Progressive disclosure (clean default surface, expandable details on demand) | Beginners stay calm; experts can inspect technical depth when needed | Execution timeline expands individual actions to show target, auth, outcome, fingerprint; raw logs stay collapsed behind toggle | Infinite block document canvas, slash-menu clutter | Collapsible `TimelineRow` + optional Raw Log drawer |
| **macOS System Settings** | Flat, scannable grouped settings rows with label left / control right and concise descriptions | Complex settings remain instantly navigable without nested dialogs | Grouped Settings sections (`Appearance`, `General & Safety`, `Intelligence Runtime`, `Voice & Vision`, `Diagnostics`, `About`) | macOS grouped rounded inset chrome verbatim | `settings_row()` component inside `card_frame` groups |
| **Apple Shortcuts** | Visual sequential step timeline connecting discrete actions with clear status | Multi-step automation becomes legible at a glance | Vertical rail connecting `Observation → Planning → Action → Verification → Completion` nodes | Colorful jigsaw puzzle blocks | `components::timeline_rail` + semantic node icons |
| **Microsoft PowerToys** | Native Windows 11 utility ergonomics, dark/light system theme sync, clear status toggles | Feels built for Windows 11 rather than ported from a web app | Windows dark/light detection, `DWMWA_*` caption/corner sync, honest hardware/capability readouts | Dense checkbox grids or heavy WinUI XAML chrome | `seadive_windows::dwm` safe wrapper |
| **Windows Terminal** | Dense technical data (logs, benchmarks, targets, latencies) rendered in crisp monospace with tabular alignment | Monospace alignment lets engineers scan numbers and timestamps rapidly | `Cascadia Mono` for targets, fingerprints, timestamps, benchmark tables, and expandable raw logs | Terminal-only chrome or glowing CRT effects | `FontFamily::Monospace` loading `CascadiaMono.ttf` |

---

## 4. Swiss Modernism + Subtle Neumorphism + WCAG Accessibility Synthesis

- **Conflict identified:** Classic neumorphism uses low-contrast dual shadows on monochrome backgrounds, routinely failing WCAG 2.2 AA (`4.5:1` normal text, `3:1` non-text UI boundaries). Classic Swiss style demands high-contrast flat structure and mathematical grids.
- **Resolution ("Tactile Swiss"):**
  - Keep **all text, icons, focus rings, and critical action borders strictly high-contrast** (verified automatically by contrast unit tests in `crates/seadive-gui/src/tokens.rs`: `>= 4.5:1` for primary/secondary/muted text on canvas and surface fills).
  - Apply **subtle neumorphism strictly to surface tactility**: recessed input wells (`bg_recessed` + subtle top inner shadow border), delicately raised panels/buttons (`bg_surface` + 1px light top lip + soft ambient drop shadow + hairline perimeter stroke).
  - Anchor every surface to a **4 pt base grid** (`4 / 8 / 12 / 16 / 20 / 24 / 32`) with flush-left alignment and disciplined corner radii (`4 / 6 / 8 / 10 / 12` — never giant 24+ px bubble cards).

---

## 5. Framework & Runtime Evaluation Summary

Existing `docs/ADR/ADR-011-desktop-gui-and-installer.md` already selected `eframe 0.38.1` (`glow` OpenGL + `accesskit` + `system_fonts` + `clipboard`) linking `seadive-session` in-process. We re-evaluated WinUI 3, Tauri v2, Slint, Iced, and `eframe`/`egui` against Seadive's constraints (`SPEC.md` §14.1, zero IPC overhead, `#![forbid(unsafe_code)]`, license, maintenance):

- **Preserving `eframe 0.38.1` (`glow`) + thin `seadive-windows::dwm` wrapper** is the optimal decision (full trade-off matrix in `docs/design/DESIGN_DECISIONS.md` D-001).
- Key technical discoveries verified directly in Cargo cache (`eframe-0.38.1`, `epaint-0.38.1`, `windows-0.101.0`):
  - `epaint 0.38.1` ships `skrifa` and supports runtime-loaded system TTF fonts (`segoeui.ttf`, `seguisb.ttf`, `segoeuib.ttf`, `CascadiaMono.ttf`), giving true Regular/SemiBold/Bold/Mono weights with **zero bundled font bloat** and zero Microsoft font redistribution.
  - `eframe::CreationContext` implements `raw_window_handle::HasWindowHandle`, letting us apply native Windows 11 `DwmSetWindowAttribute` (`DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMWA_WINDOW_CORNER_PREFERENCE`, `DWMWA_CAPTION_COLOR`, `DWMWA_BORDER_COLOR`, `DWMWA_TEXT_COLOR`, `DWMWA_SYSTEMBACKDROP_TYPE`) cleanly inside `seadive-windows::dwm` while keeping `seadive-gui` 100% `#![forbid(unsafe_code)]`.
  - `SPI_GETCLIENTAREAANIMATION` and `HKCU\...\Personalize\AppsUseLightTheme` are available natively via `seadive-windows` with zero new dependencies.

---

## 6. Performance & Accessibility Risks Identified

1. **Perpetual animation drain:** Mitigated by settling-based `motion.rs` (only calls `request_repaint()` while an active tween or mic recording runs; `0` timed repaints when idle).
2. **OpenGL + Mica compositing artifacts:** Tested empirically on Windows 11 Build 26200 (`with_transparent(true)` + `DWMSBT_MAINWINDOW` vs opaque matched `DWMWA_CAPTION_COLOR`); keep automatic clean fallback to solid matched caption/border chrome.
3. **Large SQLite history lists:** Mitigated via bounded fetch + `ScrollArea::show_rows` / lightweight row layout with zero per-frame allocations where avoidable.
4. **Drop shadow overdraw in `egui_glow`:** Limit soft ambient shadows to top-level elevated surfaces (cards, popovers, modals) — avoid multi-layer blurred shadows on every list item or badge.
5. **Contrast regression on dark/light themes:** Mitigated via automated WCAG luminance contrast unit tests in `tokens.rs`.

---

## 7. Sources & Attribution

- Microsoft Fluent 2 Design System — <https://fluent2.microsoft.design/>
- Fluent 2 Materials — <https://fluent2.microsoft.design/material>
- Fluent 2 Motion — <https://fluent2.microsoft.design/motion/>
- Windows App Design & DWM API — <https://learn.microsoft.com/en-us/windows/apps/> & <https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmsetwindowattribute>
- Apple Human Interface Guidelines (macOS & Motion) — <https://developer.apple.com/design/human-interface-guidelines/>, <https://developer.apple.com/design/human-interface-guidelines/designing-for-macos/>, <https://developer.apple.com/design/human-interface-guidelines/motion>
- Material Design 3 Motion — <https://m3.material.io/>
- Rive Documentation (State Machines & Settling) — <https://rive.app/docs/>
- Open-source icon grammar reference: Lucide (ISC License) — <https://lucide.dev/>
