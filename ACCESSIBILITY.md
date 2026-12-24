# Accessibility Statement

Seadive aims to stay operable with a keyboard, legible across display scales and themes, and respectful of Windows accessibility preferences across both its CLI/TUI (`seadive.exe`) and native desktop GUI (`seadive-gui.exe`).

## Keyboard navigation

### Desktop GUI (`seadive-gui.exe`)

- **View navigation:** `Ctrl+1` (Command Center), `Ctrl+2` (Activity), `Ctrl+3` (Workflows), `Ctrl+4` (Providers), `Ctrl+5` or `Ctrl+,` (Settings).
- **Quick Jump Palette:** `Ctrl+K` for keyboard-first navigation and common actions.
- **Approval modal:** `Y` or `Enter` approves; `N` or `Escape` denies.
- **Exit:** `Ctrl+Q`.

### Interactive TUI (`seadive ui`)

- `Enter` submits a task or sends steering input while running; `Up`/`Down` recalls input history.
- `Y` / `N` approves or denies pending actions.
- `F1` Setup Wizard, `F2`/`Ctrl+R` push-to-talk, `F3` Settings, `F4` toggle vision screenshots, `F5` cancel task, `F6` cycle approval mode, `F7` hands-free voice, `F8` clear annotation overlay, `F9`/`Ctrl+P` provider & model picker.
- `Esc` clears typed input or exits when idle; `Ctrl+Q` exits.

### Global overlay and notch shortcuts (when visible)

- **Annotation overlay:** `Ctrl+Alt+X` dismisses.
- **Confirmation overlay:** `Ctrl+Alt+Y` approves; `Ctrl+Alt+N` denies.
- **Hands-Free notch:** `Ctrl+Alt+M` mute, `Ctrl+Alt+P` pause/resume, `Ctrl+Alt+S` stop, `Ctrl+Alt+T` toggle inline type input.
- **Emergency stop (while a task runs):** double-tap `Esc` (`600 ms` window).

## Contrast, DPI scaling, motion & assistive APIs

- **WCAG 2.2 AA contrast:** Both Dark (*Obsidian Slate*) and Light (*Warm Alabaster*) palettes in `crates/seadive-gui/src/tokens.rs` are verified by automated unit tests (`>= 4.5:1` across text/surface and semantic pairings).
- **Color independence:** Status states pair color with icon glyphs and explicit text labels (for example, `Confirm`, `Auto-UI`, `Full-Auto`, `Guide`, `CONSEQUENTIAL`, `MODIFYING`).
- **System theme & reduced motion:** When set to `System`, the GUI follows Windows `AppsUseLightTheme` and `SPI_GETCLIENTAREAANIMATION` (with explicit in-app overrides in Settings).
- **Per-Monitor v2 DPI scaling:** `enable_per_monitor_v2_dpi()` scales layouts cleanly across `1280×720`, `1366×768`, `1920×1080`, and `1920×1200` (100%–200% DPI), using responsive breakpoints (`< 1040 pt` compact).
- **UI Automation exposure:** `eframe` is compiled with the `accesskit` feature enabled so native Windows screen readers can query GUI widgets.
- **Non-interactive CLI:** All CLI subcommands work over stdin/stdout, and key inspection commands (`doctor`, `windows`, `observe`, `benchmark`, `ask`, `models`, `history`, `workflow`, `voice status`, `vision status`) support `--json`.

## Known limitations

- **English-only UI and local STT:** Interface strings and the `moonshine-medium-streaming-en` / `small` speech models currently support English only.
- **Visual-only click-through overlays:** Screen annotations (`guide` mode and target highlights) pass pointer events through to the underlying window and are not announced as screen-reader live regions.
- **No built-in TTS:** Seadive displays replies as text/overlays and does not synthesize spoken responses.
- **No physical mouse-takeover pause or assistive pointer tolerance mode:** Stopping relies on keyboard (`Esc×2`, `F5`, `Ctrl+Alt+S`) or clicking **Cancel/Stop**.
- **TUI `NO_COLOR` / legacy `conhost` ASCII fallback:** Not systematically audited or guaranteed.
- **Screen-reader hardware testing:** End-to-end verification with NVDA, Narrator, and JAWS is still pending.

## Reporting accessibility barriers

Open a GitHub issue with:

1. Windows version/build, display resolution, DPI scale, and interface (`seadive.exe ui` or `seadive-gui.exe`).
2. Theme/motion setting and assistive technology used (if any).
3. Reproduction steps and `seadive doctor --json` output (redacting personal paths or identifiers).
