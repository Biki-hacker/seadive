# Seadive Design Guide

Root design contract for Seadive's native Windows desktop GUI (`seadive-gui.exe`, `eframe`/`egui`). The authoritative token definitions live in [`crates/seadive-gui/src/tokens.rs`](crates/seadive-gui/src/tokens.rs), and deeper rationale/history lives under [`docs/design/`](docs/design/DESIGN.md).

## Aesthetic & rules

"Tactile Swiss" — quiet precision, soft depth, calm clarity:

1. **No chatbot bubbles:** Tasks render as a structured command anchor + vertical execution timeline (`Observe -> Plan -> Act -> Verify`).
2. **Real state only:** Zero mock tasks, zero fake graphs, zero placeholder toggles.
3. **Tokens over raw literals:** Colors, spacing, radii, and type sizes come from `crates/seadive-gui/src/tokens.rs`. An automated ratchet test blocks introducing new raw `Color32` literals outside `tokens.rs`.
4. **High-impact safety visibility:** `CONSEQUENTIAL` actions use `error` semantics; `MODIFYING` actions use `warning`; `READ`/`REVERSIBLE` stay quiet. Never disguise risk behind a neutral button.
5. **Color independence:** Pair every semantic status color with an icon glyph and explicit text label.
6. **WCAG 2.2 AA contrast:** All primary, secondary, muted, accent, and semantic text pairings must maintain `>= 4.5:1` contrast in both themes (verified automatically by unit tests).
7. **Native Windows 11 chrome:** Keep the native Win32 frame for Snap Layouts, resize handles, and system menu; sync `DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMWCP_ROUND`, caption/border/text colors, `AppsUseLightTheme`, and `SPI_GETCLIENTAREAANIMATION`.

## Color tokens (`crates/seadive-gui/src/tokens.rs`)

> Note: Exact values below are copied from `crates/seadive-gui/src/tokens.rs` (source of truth, overriding older hex drafts in `docs/design/DESIGN_SYSTEM.md`).

| Token | Dark (*Obsidian Slate*) | Light (*Warm Alabaster*) | Purpose |
| --- | --- | --- | --- |
| `bg_window` | `#111317` | `#EDEAE3` | Base shell & DWM caption match |
| `bg_sidebar` | `#14171C` | `#E9E5DD` | Navigation rail |
| `bg_canvas` | `#171A21` | `#F4F2ED` | Primary content canvas |
| `bg_surface` | `#1C2028` | `#FBFBF8` | Elevated card/panel surface |
| `bg_surface_elevated` | `#232833` | `#FFFFFF` | Hovered control / popover |
| `bg_recessed` | `#101318` | `#E8E4DC` | Input wells, search, code/fingerprint wells |
| `bg_modal` | `#1E232C` | `#FCFCFA` | Approval modal & `Ctrl+K` palette |
| `bg_scrim` | `rgba_pre(3, 4, 7, 148)` | `rgba_pre(8, 9, 11, 92)` | Modal backdrop |
| `border_subtle` | `#292F3B` | `#DAD4C8` | Default 1 pt hairline border |
| `border_strong` | `#3C4556` | `#BFB8AB` | Active/focused container border |
| `text_primary` | `#ECEEF2` | `#1C1E22` | Headings, body, active labels |
| `text_secondary` | `#ACB4C2` | `#4C515B` | Descriptions & supporting copy |
| `text_muted` | `#8A93A3` | `#5A5F68` | Metadata, timestamps, keycaps |
| `text_on_accent` | `#0B1416` | `#F8FAFA` | Labels on solid `accent` fills |
| `accent` | `#4FB3B8` | `#0F6E75` | Mineral Sea-Teal primary accent |
| `accent_hover` | `#63C2C7` | `#0C5B61` | Primary button hover |
| `accent_pressed` | `#3D9A9F` | `#094A4F` | Primary button pressed |
| `success` | `#4EB88A` | `#1C754F` | Completed / verified / OK |
| `warning` | `#DDA743` | `#8F5E00` | Modifying approval / paused / `auto-ui` |
| `error` | `#E06D6D` | `#B53535` | Consequential approval / failure / Stop |
| `info` | `#66A7D8` | `#1B5E8E` | Observing / `guide` mode |
| `disabled_fg` | `#5F6775` | `#918D85` | Disabled control foreground |

## Layout, radii & typography

- **Spacing (4 pt base):** `SPACE_2 = 8.0`, `SPACE_3 = 12.0`, `SPACE_4 = 16.0`, `SPACE_6 = 24.0`.
- **Shell dimensions:** `SIDEBAR_EXPANDED_W = 204.0`, `SIDEBAR_COLLAPSED_W = 58.0`, `HEADER_HEIGHT = 48.0`, `MAX_READING_WIDTH = 1060.0`, `COMPACT_BREAKPOINT_W = 1040.0`.
- **Radii:** `RADIUS_XS = 4`, `RADIUS_SM = 6`, `RADIUS_MD = 8`, `RADIUS_LG = 10`, `RADIUS_XL = 12`.
- **Type scale:** `TEXT_PAGE_TITLE = 20.0`, `TEXT_BODY = 13.0`, `TEXT_SECONDARY = 12.0`, `TEXT_CAPTION = 11.0`, `TEXT_MONO = 11.5`.
- **System fonts (zero redistribution):** `Segoe UI` Regular/Semibold + `Cascadia Mono` (tabular numerals for timings/IDs/durations) loaded from `%WINDIR%\Fonts` with automatic fallback to `egui`'s bundled fonts.
- **Icons:** 24×24 outline vector strokes (`crates/seadive-gui/src/icons.rs`), no Unicode emoji chrome.
- **Motion:** Controlled by `crates/seadive-gui/src/motion.rs` and `ThemeMode`/`MotionMode` preferences; respects `SPI_GETCLIENTAREAANIMATION` reduced-motion settings.

## Automated checks (run via `cargo test -p seadive-gui`)

`crates/seadive-gui/src/tokens.rs` enforces design invariants in unit tests (no extra tooling required):

| Test | What it enforces |
| --- | --- |
| `dark_palette_passes_wcag_aa_contrast` | WCAG 2.2 AA (`>= 4.5:1`) for Dark text (`primary`, `secondary`, `muted`) across `window`, `sidebar`, `canvas`, `surface`, `surface_elevated`, `recessed`, `modal`, plus `accent`, `text_on_accent`, `success`, `warning`, `error`, `info` |
| `light_palette_passes_wcag_aa_contrast` | Same WCAG 2.2 AA (`>= 4.5:1`) coverage for the Light palette |
| `typography_scale_respects_readability_floors` | Keeps `TEXT_CAPTION >= 11.0`, `TEXT_MONO >= 11.0`, `TEXT_SECONDARY >= 12.0`, `TEXT_BODY >= 13.0`, `TEXT_PAGE_TITLE >= 18.0`, and monotonic ordering |
| `gui_sources_do_not_add_raw_color_literals` | Legacy ratchet scanning every `.rs` file in `crates/seadive-gui/src/` (except `tokens.rs`) so raw `Color32::from_rgb`/`from_rgba`/`from_hex`/named color constants cannot exceed the recorded baseline (`app.rs <= 1` texture tint, `components.rs <= 10`, all other files `0`) |

```powershell
cargo test -p seadive-gui --bin seadive-gui tokens::tests
```

## Deep-dive design docs

- [`docs/design/DESIGN.md`](docs/design/DESIGN.md) — visual identity & product UX goals
- [`docs/design/DESIGN_SYSTEM.md`](docs/design/DESIGN_SYSTEM.md) — surface hierarchy & iconography notes
- [`docs/design/COMPONENT_CATALOG.md`](docs/design/COMPONENT_CATALOG.md) — shared widget specifications
- [`docs/design/MOTION_SPEC.md`](docs/design/MOTION_SPEC.md) — motion curves & reduced-motion behavior
- [`docs/design/UX_ARCHITECTURE.md`](docs/design/UX_ARCHITECTURE.md) — screen & navigation architecture
- [`docs/design/DESIGN_DECISIONS.md`](docs/design/DESIGN_DECISIONS.md) / [`DESIGN_CHANGELOG.md`](docs/design/DESIGN_CHANGELOG.md) — decision log
