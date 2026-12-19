# Seadive — Component Catalog

**Document:** `docs/design/COMPONENT_CATALOG.md`  
**Implementation Modules:** `crates/seadive-gui/src/components.rs`, `icons.rs`, `modals.rs`  
**Last updated:** 2026-12-19

---

Every reusable component consumes `ColorPalette` tokens from `tokens.rs`, honors reduced motion from `motion.rs`, and uses vector icons from `icons.rs`.

| Component | Purpose | Variants | States | Key Spacing & Geometry | Accessibility |
|---|---|---|---|---|---|
| **Elevated Card** (`surface_card`) | Group related controls or content above canvas | Default (`bg_surface`), Subtle (borderless tint), Emphasized (`border_strong`) | Rest, Selected (`accent` hairline) | `RADIUS_MD` (8 pt), padding `14–16 pt`, `1 pt` border + `1 pt` top lip + micro shadow | High-contrast text tokens inside |
| **Recessed Well** (`recessed_well`) | Command input, search fields, monospace targets, fingerprints | Input, Code/Read-only | Rest, Hovered, Focused (`accent` border + soft halo), Error | `RADIUS_SM`/`MD` (6–10 pt), `bg_recessed` + subtle top inner edge | Explicit focus border `>= 3:1` |
| **Button** (`btn`) | Trigger actions cleanly | `Primary` (solid `accent`), `Secondary` (raised `bg_surface_elevated`), `Ghost` (transparent), `Danger` (error outline/solid), `Warning` (amber solid for Modifying approval) | Rest, Hover, Pressed, Focused, Disabled | Height `28–32 pt`, padding `12 × 6 pt`, `RADIUS_SM` (6 pt) | Label + optional icon + shortcut hint; `enabled=false` dim + cursor |
| **Icon Button** (`icon_btn`) | Compact toolbar/titlebar actions | Ghost, Subtle Raised | Rest, Hover, Active, Disabled | `28 × 28 pt` hit target, `16 pt` icon | Mandatory tooltip (`on_hover_text`) |
| **Sidebar Nav Item** (`nav_item`) | Top-level view navigation | Expanded (icon + label + shortcut), Collapsed (icon + tooltip) | Rest, Hover, Active (sliding pill indicator + left accent mark) | Height `34 pt`, `RADIUS_SM` (6 pt), icon `16 pt`, gap `10 pt` | Tooltip on collapse, `Ctrl+1..5` shortcuts |
| **Status Badge** (`badge`) | Communicate discrete status or permission | Neutral, Accent, Info, Success, Warning, Error | Static | `RADIUS_XS` (4–5 pt), padding `7 × 2.5 pt`, `11 pt` SemiBold | Paired text label (never color-only) |
| **Keycap Chip** (`keycap`) | Teach keyboard shortcuts subtly | Compact | Static | `RADIUS_XS` (4 pt), `bg_recessed` + `border_subtle`, `10.5 pt` Mono | Readable `text_muted` (`>= 4.5:1`) |
| **Segmented Control** (`segmented`) | Mutually exclusive short choices (`System`/`Light`/`Dark`, filter pills) | Compact (filters), Standard (settings) | Rest, Hover, Selected (raised thumb surface) | `RADIUS_SM` (6 pt) outer track (`bg_recessed`), inner padding `2 pt` | Selected state uses contrast fill + strong text |
| **Agent State Beacon** (`agent_beacon`) | Signature lifecycle indicator | Idle, Observing, Planning, Executing, Verifying, Paused, Approval, Completed, Failed, Cancelled | Animated active / Static settled | `16 pt` optical diameter + text label pill | Explicit text stage name + distinct icon shape |
| **Execution Timeline Row** (`timeline_row`) | Show typed agent step with progressive disclosure | Observation, Planning, Action, Verification, Completion, Retry, Question, Steered, Approval, Failure | Collapsed, Expanded (animated height/alpha), Selected | `8 pt` left rail + `18 pt` semantic node + `12 pt` padding | Expandable via click; shows auth/outcome/target clearly |
| **Settings Row** (`settings_row`) | Flat left-label / right-control setting line | Control row, Read-only info row | Rest, Disabled, Dirty | Horizontal `16 pt`, vertical `10 pt`, hairline separator | Concise title + description linking directly to control |
| **Toast Stack** (`render_toasts`) | Non-blocking confirmation / error alerts | Info, Success, Warning, Error | Entering, Visible, Hover-paused, Exiting | Max width `340 pt`, `RADIUS_LG` (10 pt), shadow level 4 | Click or auto-dismiss; semantic icon + message |
| **Approval Modal** (`render_approval_modal`) | High-trust authorization prompt | `MODIFYING` (amber), `CONSEQUENTIAL` (error red) | Entering, Active (attention ring), Exiting | Width `520 pt` (clamped on compact), `RADIUS_XL` (12 pt), Smoke scrim | `Y`/`Enter` approve, `N`/`Esc` deny; distinct button weights |
| **Quick Jump Palette** (`render_command_palette`) | `Ctrl+K` keyboard-first navigation & actions | Search + grouped actions | Entering, Filtering, Active | Width `500 pt`, max height `380 pt`, `RADIUS_XL` (12 pt) | Arrow keys + `Enter` + `Esc` |
| **Empty State** (`empty_state`) | Calm guidance when no items exist | Home ready, No history, No workflows, No search match | Settled with brief entrance fade | Centered vertical rhythm, `32 pt` icon stroke | Clear heading + factual 1-line subtitle + optional CTA |
| **Inline Confirm Bar** (`confirm_delete`) | Guard destructive actions (delete workflow, remove custom provider) | Confirm / Cancel | Rest | Compact inline row replacing delete trigger | Explicit red `Confirm` vs neutral `Cancel` |
