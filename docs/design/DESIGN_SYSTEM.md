# Seadive — Design System Specification

**Document:** `docs/design/DESIGN_SYSTEM.md`  
**Implementation Module:** `crates/seadive-gui/src/tokens.rs`, `theme.rs`, `icons.rs`, `components.rs`  
**Last updated:** 2026-12-19

---

## 1. Brand Accent Exploration & Selection

Three candidates were evaluated against Seadive's identity (a calm, precise Windows desktop diving beneath the surface to operate tools):

| Candidate | Dark / Light Hex | Evaluation |
|---|---|---|
| Electric Cyan (previous v0.1) | `#22D3EE` / — | Too harsh and cyberpunk on dark panels; overly common in neon dev tools; poor light-theme contrast |
| Violet / Indigo | `#6E7BF2` / `#4F46E5` | Too generic across modern AI wrappers; disconnects from Seadive's maritime brand icon |
| **Mineral Sea-Teal (Selected)** | **`#4FB3B8` / `#0F6E75`** | Honors `assets/seadive-icon.png` and the *Seadive* name without neon glare; calm over long workdays; `7.9:1` dark / `5.5:1` light contrast |

---

## 2. Color Tokens (Dual Theme)

### 2.1 Dark Theme — *Obsidian Slate*

| Token | Hex / Value | Purpose |
|---|---|---|
| `bg_window` | `#111317` | Base shell & DWM caption match |
| `bg_sidebar` | `#14171C` | Navigation rail (subtle 1-step luminance shift) |
| `bg_canvas` | `#171A21` | Primary main content canvas |
| `bg_surface` | `#1C2028` | Elevated panel / card surface |
| `bg_surface_elevated` | `#232833` | Hovered control / popover / dropdown surface |
| `bg_recessed` | `#101318` | Command input well, search inputs, code/fingerprint wells |
| `bg_modal` | `#1E232C` | Approval modal & `Ctrl+K` palette |
| `bg_scrim` | `rgba(6, 8, 12, 0.56)` | Smoke backdrop behind modal surfaces |
| `border_subtle` | `#282E3A` | Default 1 px structural outline |
| `border_strong` | `#394151` | Active/focused container border, emphasized dividers |
| `highlight_top` | `rgba(255, 255, 255, 0.055)` | Subtle neumorphic top inner lip on raised surfaces |
| `shadow_ambient` | `rgba(0, 0, 0, 0.34)` | Soft ambient shadow under cards/popovers/modals |
| `text_primary` | `#ECEEF2` | Titles, body text, active labels |
| `text_secondary` | `#AAB2C0` | Supporting copy, descriptions, secondary labels |
| `text_muted` | `#868F9F` | Metadata, timestamps, shortcut hints (`>= 4.5:1` on canvas/surface) |
| `text_on_accent` | `#0B1416` | Label text on solid `accent` buttons |
| `accent` | `#4FB3B8` | Active nav, primary CTA, focus ring, working indicator |
| `accent_hover` | `#63C2C7` | Primary button hover |
| `accent_pressed` | `#3D9A9F` | Primary button pressed |
| `accent_subtle` | `rgba(79, 179, 184, 0.14)` | Selected pill / active highlight tint |
| `success` | `#4EB88A` | Completed, verified, Key OK, Confirm mode |
| `warning` | `#DDA743` | Modifying approval, paused, Auto-UI mode, STT missing |
| `error` | `#E06D6D` | Consequential approval, failure, Stop, Full-Auto caution |
| `info` | `#66A7D8` | Observing / informational state, Guide mode |
| `hover_overlay` | `rgba(255, 255, 255, 0.045)` | Subtle neutral hover tint |
| `pressed_overlay` | `rgba(255, 255, 255, 0.08)` | Neutral active/pressed tint |
| `disabled_fg` | `#5F6775` | Disabled control text/icon |

### 2.2 Light Theme — *Warm Alabaster*

| Token | Hex / Value | Purpose |
|---|---|---|
| `bg_window` | `#EDEAE3` | Base shell & DWM caption match |
| `bg_sidebar` | `#E9E5DD` | Warm limestone navigation rail |
| `bg_canvas` | `#F4F2ED` | Archival off-white content canvas |
| `bg_surface` | `#FBFBF8` | Ivory paper elevated card surface |
| `bg_surface_elevated` | `#FFFFFF` | Hover control / popover / crisp focus surface |
| `bg_recessed` | `#E8E4DC` | Tactile recessed command input / search well |
| `bg_modal` | `#FCFCFA` | Approval modal & `Ctrl+K` palette |
| `bg_scrim` | `rgba(20, 22, 26, 0.34)` | Warm smoke backdrop behind modals |
| `border_subtle` | `#DAD4C8` | Default 1 px hairline outline |
| `border_strong` | `#C3BCB0` | Emphasized divider / button hover outline |
| `highlight_top` | `rgba(255, 255, 255, 0.85)` | Subtle neumorphic top inner lip |
| `shadow_ambient` | `rgba(38, 32, 24, 0.10)` | Warm soft ambient shadow |
| `text_primary` | `#1C1E22` | Titles, body text, active labels |
| `text_secondary` | `#4E535D` | Supporting copy, descriptions |
| `text_muted` | `#636871` | Metadata, timestamps, keycaps (`>= 4.5:1` on canvas/surface) |
| `text_on_accent` | `#F8FAFA` | Label text on solid `accent` buttons |
| `accent` | `#0F6E75` | Mineral petrol accent (WCAG AA on warm alabaster) |
| `accent_hover` | `#0C5B61` | Primary hover |
| `accent_pressed` | `#094A4F` | Primary pressed |
| `accent_subtle` | `rgba(15, 110, 117, 0.10)` | Selected nav / subtle active tint |
| `success` | `#1C754F` | Completed, verified, Key OK |
| `warning` | `#8F5E00` | Modifying approval, paused, Auto-UI |
| `error` | `#B53535` | Consequential approval, failure, Stop |
| `info` | `#1B5E8E` | Observing / informational, Guide mode |
| `hover_overlay` | `rgba(24, 22, 18, 0.04)` | Neutral hover tint |
| `pressed_overlay` | `rgba(24, 22, 18, 0.08)` | Neutral pressed tint |
| `disabled_fg` | `#918D85` | Disabled control text/icon |

---

## 3. Typography System

Loaded dynamically from `%WINDIR%\Fonts` at startup (zero binary bloat, zero font redistribution), with automatic fallback to `egui`'s bundled fonts if unavailable:

- **Primary UI Sans:** `Segoe UI` Regular (`segoeui.ttf`, 400)
- **Medium / SemiBold:** `Segoe UI Semibold` (`seguisb.ttf`, 600) registered as `FontFamily::Name("semibold")`
- **Bold:** `Segoe UI Bold` (`segoeuib.ttf`, 700) registered as `FontFamily::Name("bold")`
- **Monospace (tabular numerals):** `Cascadia Mono` (`CascadiaMono.ttf`, 400) registered as `FontFamily::Monospace`

| Role | Size (pt) | Weight / Family | Line / Usage |
|---|---:|---|---|
| Display / Page Title | `20.0` | SemiBold (`semibold`) | Screen heading (`Command Center`, `Activity`, `Settings`) |
| Section Title | `14.5` | SemiBold (`semibold`) | Card group headings, modal titles |
| Component Title | `13.5` | SemiBold (`semibold`) | Provider names, workflow titles, command prompt emphasis |
| Body | `13.0` | Regular (`Proportional`) | Primary readable prose, task instructions, timeline summaries |
| Secondary Body | `12.0` | Regular (`Proportional`) | Descriptions, settings hints, secondary labels |
| Caption / Badge | `11.0` | SemiBold (`semibold`) | Status badges, keycaps, section overlines (uppercase restrained) |
| Metadata | `11.0` | Regular (`Proportional`) | Timestamps, secondary status hints |
| Technical / Mono | `11.5` | Monospace (`Cascadia Mono`) | Fingerprints, endpoints, model IDs, durations, latencies, raw logs |

*Note:* Numeric counters, durations, latencies, and benchmark metrics render in `Cascadia Mono` for crisp column alignment and tabular stability during updates.

---

## 4. Spacing Scale & Layout Grid

Strict **4 pt** base increment:

| Token | Value (pt) | Typical Usage |
|---|---:|---|
| `SPACE_1` | `4.0` | Tight icon-text gaps, micro spacing, badge vertical inset |
| `SPACE_2` | `8.0` | Standard inline control gap, row inner spacing |
| `SPACE_3` | `12.0` | Compact card inner margin, inter-card gap |
| `SPACE_4` | `16.0` | Default card padding, panel horizontal padding |
| `SPACE_5` | `20.0` | Major section separation, modal inner padding |
| `SPACE_6` | `24.0` | Window canvas margins (compact: `16.0`) |
| `SPACE_8` | `32.0` | Empty-state breathing room |

Responsive layout breakpoints (logical points):
- **Compact (`< 1040 pt` wide, e.g. `1280×720` @ 125% = `1024 pt`):** Auto-tightened canvas margin (`16 pt`), master-detail split `44/56`, wrapped toolbar controls.
- **Standard (`1040–1360 pt`, e.g. `1366×768` / `1920×1080` @ 125%):** Full `208 pt` sidebar, `24 pt` canvas margins, balanced `42/58` master-detail splits.
- **Wide (`> 1360 pt`, e.g. `1920×1200` @ 100–125%):** Centered max reading width (`1120 pt`) on Command Center and Settings so lines remain comfortably scannable instead of stretching wall-to-wall.

---

## 5. Geometry & Radius Scale

Restrained architectural rounding (no oversized bubbles):

| Token | Radius (pt) | Usage |
|---|---:|---|
| `RADIUS_XS` | `4.0` | Keycaps, tiny inline pills, scrollbar thumb |
| `RADIUS_SM` | `6.0` | Buttons, inputs, sidebar nav items, badges |
| `RADIUS_MD` | `8.0` | Elevated panels, cards, timeline items |
| `RADIUS_LG` | `10.0` | Popovers, dropdowns, floating toasts |
| `RADIUS_XL` | `12.0` | Modals (`Approval`, `Ctrl+K`), command composer hero |
| Window | Native | Windows 11 `DWMWCP_ROUND` (`~8 px` hardware radius) |

Border thickness: `1.0 pt` standard hairline, `1.5 pt` active focus ring.

---

## 6. Elevation & Surface Hierarchy

| Level | Surface | Border / Lip | Shadow | Usage |
|---|---|---|---|---|
| `-1` Recessed | `bg_recessed` | `1 pt` `border_subtle` (darkens on focus to `accent`) | Subtle top inner darkening line (`1 pt`) | Command composer, search inputs, code/fingerprint wells |
| `0` Base | `bg_window` / `bg_sidebar` | `1 pt` separator vs canvas | None | App chrome, navigation rail |
| `1` Canvas | `bg_canvas` | None | None | Main scrollable content background |
| `2` Elevated | `bg_surface` | `1 pt` `border_subtle` + `1 pt` top `highlight_top` | Offset `(0, 1)`, blur `4`, spread `0`, `shadow_ambient` | Cards, settings groups, active task header, timeline container |
| `3` Control Raised | `bg_surface_elevated` | `1 pt` `border_subtle` + top highlight | None / micro `(0, 1)` blur `2` | Secondary raised buttons, segmented active thumb |
| `4` Floating | `bg_modal` | `1 pt` `border_strong` + top `highlight_top` | Offset `(0, 8)`, blur `24`, `shadow_ambient` | Toasts, popovers, dropdowns |
| `5` Modal | `bg_modal` over `bg_scrim` | `1 pt` `border_strong` + semantic accent rim when approval | Offset `(0, 14)`, blur `36`, `shadow_ambient` | Safety approval dialog, `Ctrl+K` quick jump |

---

## 7. Iconography

Single coherent vector family implemented in `crates/seadive-gui/src/icons.rs`:
- **Optical grid:** `24 × 24` normalized coordinates mapped cleanly to `14`, `16`, `18`, or `20 pt` icon slots.
- **Stroke grammar:** `1.5 pt`–`1.65 pt` uniform stroke width, rounded line joins/caps, balanced padding (2 pt inner optical margin inside 24×24 box).
- **Style inspiration:** Lucide (ISC License) clean monochrome geometric outline icons; zero mixed emojis or bitmap icons.
- **Color binding:** Inherits exact semantic foreground token (`text_primary`, `text_secondary`, `accent`, `success`, `warning`, `error`, `info`).

---

## 8. Token Naming & Rust Implementation Example

```rust
pub struct ColorPalette {
    pub bg_window: Color32,
    pub bg_sidebar: Color32,
    pub bg_canvas: Color32,
    pub bg_surface: Color32,
    pub bg_surface_elevated: Color32,
    pub bg_recessed: Color32,
    pub bg_modal: Color32,
    pub bg_scrim: Color32,
    pub border_subtle: Color32,
    pub border_strong: Color32,
    pub highlight_top: Color32,
    pub shadow_ambient: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub text_on_accent: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_pressed: Color32,
    pub accent_subtle: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub error: Color32,
    pub info: Color32,
    pub hover_overlay: Color32,
    pub pressed_overlay: Color32,
    pub disabled_fg: Color32,
}
```

All widgets pull tokens from `Palette::of(theme)` (interpolated smoothly during theme switches via `ColorPalette::lerp`), never hardcoding raw RGB literals inside screen views.
