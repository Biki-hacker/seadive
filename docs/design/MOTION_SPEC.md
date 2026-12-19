# Seadive — Motion & Microinteraction Specification

**Document:** `docs/design/MOTION_SPEC.md`  
**Implementation Module:** `crates/seadive-gui/src/motion.rs`  
**Last updated:** 2026-12-19

---

## 1. Motion Philosophy

Motion in Seadive communicates **state, continuity, and responsiveness** — never spectacle. Inspired by Fluent 2 (functional, natural, consistent), Apple HIG (fast, interruptible, respects Reduce Motion), Material 3 (asymmetric enter/exit curves), and Rive (state **settling** so idle CPU stays at `0%`).

Core rules:
1. Every animation must answer a question: *What changed? Where did it come from? Is Seadive still working?*
2. Never delay or block user input waiting for an animation to finish.
3. All transitions are immediately interruptible — changing targets re-interpolates smoothly from the current visual value.
4. Exiting elements leave **faster** (~30–40% shorter) than entering elements.
5. **Zero perpetual idle animations:** When idle and all transitions settle, `motion.rs` schedules zero additional repaint frames.

---

## 2. Duration Tokens

| Token | Duration | Target Range | Usage |
|---|---:|---:|---|
| `DUR_FEEDBACK` | `100 ms` | 80–140 ms | Button hover/pressed tint, icon hover, keycap flash |
| `DUR_CONTROL` | `135 ms` | 100–160 ms | Toggle switch, focus border glow, segmented control thumb, checkbox |
| `DUR_POPOVER` | `150 ms` | 120–180 ms | Tooltip / small dropdown / toast enter |
| `DUR_POPOVER_EXIT` | `105 ms` | 90–130 ms | Tooltip / popover / toast exit |
| `DUR_NAV` | `180 ms` | 150–220 ms | Sidebar active pill slide, view content crossfade + 6 pt vertical settle |
| `DUR_PANEL` | `210 ms` | 180–250 ms | Expandable timeline row, drawer/inline form reveal, sidebar collapse |
| `DUR_MODAL_IN` | `190 ms` | 160–220 ms | Approval modal / `Ctrl+K` entrance (fade + subtle 0.97→1.0 scale) |
| `DUR_MODAL_OUT` | `130 ms` | 110–150 ms | Approval modal / `Ctrl+K` dismissal |
| `DUR_THEME` | `200 ms` | 180–240 ms | Smooth Light ↔ Dark palette crossfade |
| `DUR_LAYOUT` | `240 ms` | 200–280 ms | Larger layout transitions (Home empty → Timeline transition) |

---

## 3. Easing Curves

Evaluated analytically via fast cubic-bezier / Hermite polynomials in `motion.rs` (zero heap allocation):

| Token | Curve Definition | Usage |
|---|---|---|
| `EASE_STANDARD` | `cubic-bezier(0.20, 0.00, 0.00, 1.00)` | General in-place transitions, sidebar pill slide, theme blend |
| `EASE_ENTER` | `cubic-bezier(0.05, 0.70, 0.10, 1.00)` | Entering modals, toasts, panels, navigation views (fast launch, calm landing) |
| `EASE_EXIT` | `cubic-bezier(0.30, 0.00, 0.80, 0.15)` | Dismissing modals, toasts, popovers (accelerates away cleanly) |
| `EASE_EMPHASIZED` | `cubic-bezier(0.16, 1.00, 0.30, 1.00)` | Agent lifecycle stage shift, approval attention settle |
| `SPRING_SMOOTH` | Critically damped exponential settle (`k = 18.0`, no bounce) | Continuous pointer-reactive targets & sidebar indicator slide |

---

## 4. Signature Interaction: Agent Lifecycle State Indicator

The most important animated element in Seadive communicates real backend state transitions cleanly without decorative spinners:

`IDLE` → `OBSERVING` → `PLANNING` → `EXECUTING` → `VERIFYING` → `COMPLETED` (plus `AWAITING APPROVAL`, `PAUSED`, `RETRYING`, `FAILED`, `CANCELLED`).

- **IDLE:** Solid calm neutral dot (`border_strong` / `text_muted`). **0 repaints/sec.**
- **OBSERVING:** Soft expanding concentric ring (`info` blue, 1.6 s smooth sine pulse).
- **PLANNING:** Slow rhythmic 2-arc orbital sweep (`accent` sea-teal, crisp 1.2 s cycle).
- **EXECUTING:** Active directional progress bar / crisp pulsing core (`accent` sea-teal).
- **VERIFYING:** Tight crisp sweep transitioning to `success` tick when verified.
- **AWAITING APPROVAL:** Gentle steady amber/red breathing border ring (`warning`/`error`, ~1.8 s calm cycle — **never flashing**).
- **COMPLETED / FAILED / CANCELLED:** Short 220 ms morph to static checkmark / cross / stop glyph, then **settles immediately to 0 repaints/sec**.

Every state is **also** conveyed with an explicit text label and distinct icon shape.

---

## 5. Animated Interaction Catalog

| # | Interaction | Mechanism | Duration / Easing | Reduced-Motion Fallback |
|---|---|---|---|---|
| 1 | Sidebar selection transition | Smooth sliding accent pill (`y` position + `accent_subtle` fill) | `180 ms` `EASE_STANDARD` | Instant jump to selected item |
| 2 | Navigation content transition | Opacity `0→1` + vertical settle `+6 pt → 0` | `180 ms` `EASE_ENTER` | Instant swap (or `60 ms` fade) |
| 3 | Button hover & pressed feedback | Background tint + top lip + subtle border shift; micro 0.5 pt press settle | `100 ms` `EASE_STANDARD` | Instant color change |
| 4 | Input focus transition | Recessed well border blends `border_subtle → accent` + soft outer halo | `135 ms` `EASE_STANDARD` | Instant border color change |
| 5 | Search interaction | Live filter count fade + subtle clear (`×`) reveal when non-empty | `135 ms` `EASE_ENTER` | Instant visibility |
| 6 | Popover entrance & dismissal | Fade + `4 pt` slide | `150 ms` in / `105 ms` out | Instant show/hide |
| 7 | Modal entrance & dismissal | Smoke scrim fade + card fade + `6 pt` rise / subtle scale | `190 ms` in / `130 ms` out | Instant show/hide |
| 8 | Toast entrance & dismissal | Slide in from right (`18 pt → 0`) + fade; slide out faster | `150 ms` in / `105 ms` out | Instant fade |
| 9 | Expandable execution timeline | Chevron rotate `0°→90°` + animated height/alpha reveal | `210 ms` `EASE_ENTER` | Instant expand/collapse |
| 10 | Task status transitions | Color + glyph crossfade on badge & state beacon | `160 ms` `EASE_EMPHASIZED` | Instant swap |
| 11 | Loading / processing indicator | Smooth thin progress arc or shimmer stripe during real active requests only | Active request only | Static label + dot indicator |
| 12 | Success & error feedback | Status icon morph + toast confirmation + subtle tint flash | `220 ms` settle | Static semantic badge + toast |
| 13 | Approval-required attention | Calm breathing outline ring + modal scrim entry (never flashing) | `1.8 s` gentle sine | Static highlighted border |
| 14 | Empty-state appearance | Gentle fade + restrained stagger (`0, 40, 80 ms`) on view entry | `220 ms` `EASE_ENTER` | Instant visible |
| 15 | Theme transition | Smooth `ColorPalette::lerp` across Light ↔ Dark (`0.0→1.0`) + DWM sync at midpoint/end | `200 ms` `EASE_STANDARD` | Instant theme switch |
| 16 | Window resize adaptation | Fluid layout breakpoints (`Compact` / `Standard` / `Wide`), sidebar snap when narrow | Immediate responsive | Immediate responsive |

---

## 6. Reduced Motion & Accessibility

- `MotionMode` enum persisted in `%APPDATA%\Seadive\gui-prefs.json`:
  - `System` *(default)*: queries Win32 `SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION)`.
  - `Full`: enables all documented motion.
  - `Reduced`: collapses spatial slides, pulses, staggers, and scale transforms; snaps transitions immediately (or ultra-brief subtle color updates).
- No flashing (`> 3 Hz`) anywhere in the application.
- No information communicated solely via animation — every pulsing beacon pairs with a text stage label and icon.

---

## 7. Performance Constraints

- All animations run inside `egui::Painter` using O(1) float math (zero textures regenerated per frame, zero blur shaders on animated widgets).
- `MotionEngine::step()` returns `bool` (`needs_repaint`). Only when `needs_repaint == true` (or while mic recording or active agent execution heartbeat is running) does `SeadiveGuiApp` call `ctx.request_repaint_after(Duration::from_millis(16))` (~60 FPS target).
- When `needs_repaint == false` and idle, repaint rate drops to **0 FPS** (`~0%` CPU/GPU).
