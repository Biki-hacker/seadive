# Seadive — Product Design & Visual Identity

**Document:** `docs/design/DESIGN.md`  
**Philosophy:** Quiet precision. Soft depth. Intelligent clarity.  
**Target Platform:** Windows 11 x64 (`seadive-gui`, native desktop)  
**Last updated:** 2026-12-19

---

## 1. Product Design Goals

Seadive is a standalone Windows computer-use agent — a computer-control runtime with hybrid intelligence, not a chatbot wrapped in a window. The interface must:

1. Make it effortless to issue natural-language instructions (by keyboard or voice) and immediately understand what Seadive is doing.
2. Render task execution as a transparent, verifiable sequence of real events (observe → plan → act → verify → complete/recover) without exposing raw internal chain-of-thought.
3. Make permission and approval decisions unmistakable, separating safe/reversible steps from modifying and consequential actions.
4. Keep power-user workflows fast and keyboard-first (`F2`–`F9`, `Ctrl+K`, `Ctrl+P`, `Y`/`N`/`Esc`).
5. Remain calm, comfortable, and unobtrusive when left open throughout an entire workday.

---

## 2. Visual Personality

| Trait | How It Shows Up |
|---|---|
| **Calm intelligence** | Neutral layered surfaces, restrained motion, mineral sea-teal accent used sparingly for active states and primary actions |
| **Precision** | Strict 4 pt spatial grid, tabular numerals for timings/latencies/durations, flush-left typography, razor-sharp vector stroke icons |
| **Reliability** | Explicit verification badges, immutable BLAKE3 approval fingerprints, honest distinction between active and unimplemented features |
| **Control** | Prominent Pause/Stop/Mode controls, inline confirmation before destructive deletes, immediate Escape/F5 cancellation |
| **Craftsmanship** | Subtle 1 px top highlights, recessed input wells, warm alabaster light theme, deep slate dark theme, native Windows 11 frame integration |

---

## 3. Synthesis of Five Design Pillars

### 3.1 Swiss / International Typographic Style
- Strict 4 pt spacing scale (`4, 8, 12, 16, 20, 24, 32`) aligned on vertical and horizontal axes.
- Flush-left alignment for headings, body copy, and data rows; right-aligned numeric/action columns where scanning benefits.
- Typography establishes hierarchy before borders do — whitespace and subtle tonal shifts replace dense boxed dividers.
- Single restrained primary accent (**Mineral Sea-Teal**) + muted semantic tones; no decorative gradients or rainbow badges.

### 3.2 Minimalism
- Remove every non-functional ornament, fake chart, marketing tagline, or telemetry wall.
- Keep the default Command Center serene: command bar, concise controls strip, and either calm recent-activity glance (when idle) or structured execution timeline (during/after tasks).
- Use progressive disclosure for technical metadata (fingerprints, raw activity logs, model JSON parameters, diagnostic paths).

### 3.3 Subtle Neumorphism ("Tactile Swiss")
- **Used:** Recessed input wells (darker fill + delicate inner top edge), gently raised cards/controls (1 px top highlight lip + soft low-alpha drop shadow + hairline perimeter stroke), tactile hover/pressed elevation shifts.
- **Avoided:** Low-contrast monochrome buttons disappearing into backgrounds, bloated 24 px blurred drop shadows, soft embossing on text or badges, identical raised styling on every element.
- **Accessibility rule:** Conventional hairline borders and high-contrast focus rings always win over soft shadows whenever state recognition or WCAG contrast requires them.

### 3.4 macOS-Inspired Refinement
- Spacious padding, serene sidebar proportions, clear typographic breathing room, and disciplined single-accent highlight treatment.
- Subtle, interruptible, physics-informed microinteractions that confirm actions without slowing down expert workflows.

### 3.5 Native Windows 11 Integration
- Native Win32 frame retained for **100% genuine Snap Layouts, resize handles, Alt+Space system menu, taskbar previews, and drop shadow**.
- `DwmSetWindowAttribute` synchronizes `DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMWA_WINDOW_CORNER_PREFERENCE` (`DWMWCP_ROUND`), `DWMWA_CAPTION_COLOR`, `DWMWA_TEXT_COLOR`, and `DWMWA_BORDER_COLOR` seamlessly with the active Light/Dark theme (plus optional Mica tinting evaluated visually).
- Respects Windows theme preference (`AppsUseLightTheme`) when Theme is set to `System`, and Windows reduced-motion (`SPI_GETCLIENTAREAANIMATION`) when Motion is set to `System`.
- Full Per-Monitor v2 DPI scaling (`enable_per_monitor_v2_dpi()`) across `1280×720`, `1366×768`, `1920×1080`, and `1920×1200` (100%–200% DPI).

---

## 4. Screen Architecture Overview

| View | Purpose | Primary Backend Source |
|---|---|---|
| **Command Center** (`Console`) | Natural-language/voice task entry, live agent state beacon, compact runtime controls, structured execution timeline, recent tasks glance when idle | `SessionState`, `AgentEvent`, `MemoryStore::list_recent_tasks` |
| **Activity** (`History`) | Searchable, filterable task history with computed duration, timestamps, expandable action timeline, authorization & verification records | `MemoryStore::list_recent_tasks`, `get_task_detail` |
| **Workflows** | Saved reusable workflows, precondition metadata, step-by-step permission inspection, replay & safe delete | `MemoryStore::list_workflows`, `delete_workflow`, `start_workflow_replay` |
| **Providers** | Top 10 presets + custom OpenAI-compatible endpoints, Credential Manager key entry, live `/models` browser with filter & manual ID | `SessionState` provider methods, `build_provider_summaries` |
| **Settings** | Appearance (Theme, Motion), General & Safety (Approval mode, Vision, SoM), Intelligence Runtime (`timeout_ms`, `max_retries`, `log_level`), Voice/Vision Models, Diagnostics & Benchmarks, About & Planned features | `gui-prefs.json`, `AppConfig` + `save_config`, `DoctorReport`, `VoiceStatusReport`, `VisionStatusReport`, `run_native_benchmarks` |

Global transient surfaces:
- **Approval / Permission Modal:** Centered over Smoke scrim; displays operation, target, permission class, consequences, fingerprint, `Y/Enter` approve & `N/Esc` deny.
- **Quick Jump Palette (`Ctrl+K`):** Keyboard-first modal for navigation and instant actions.
- **Toast Notifications:** Non-blocking bottom-right status confirmations (auto-dismiss, click-to-dismiss).

---

## 5. Key UX Decisions

1. **No chatbot bubble layout:** Tasks appear as a structured command anchor + vertical execution timeline (`Observe → Plan → Act → Verify`), matching Seadive's identity as a computer-control runtime.
2. **Real state only:** Zero mock tasks, zero fake graphs, zero placeholder toggles. Settings distinguish active controls from read-only session values and `SPEC.md` §19 deferred items.
3. **High-impact safety visibility:** `CONSEQUENTIAL` actions display explicit red/error semantics; `MODIFYING` actions display amber/warning semantics; `READ`/`REVERSIBLE` stay quiet. Approve buttons never disguise consequential risk as an ordinary action.
4. **Honest progressive disclosure:** Concise human summaries by default; raw activity log lines, action fingerprints, and model endpoints remain one click away when diagnosing issues.
5. **Dual-theme parity:** Both Light (*Warm Alabaster*) and Dark (*Obsidian Slate*) are first-class designs with independently calibrated surface ladders, shadows, highlights, and WCAG-verified text contrast.

---

## 6. Design Anti-Patterns (Explicitly Rejected)

- Generic SaaS dashboards overloaded with KPI tiles and sparklines.
- Neon cyberpunk cyan/magenta glow, pitch-black `#000000` canvases, or purple AI gradients.
- Glassmorphism blur plastered over every card and scrolling pane.
- Giant 20–28 px pill-rounded containers everywhere.
- Fake settings or stubbed controls pretending to work.
- Decorative perpetual animations running when Seadive is idle.
- Mixing unrelated icon styles or Unicode emojis as UI icons.
- Exposing raw internal chain-of-thought reasoning.

---

## 7. Accessibility Goals

- **Contrast:** WCAG 2.2 AA minimum (`>= 4.5:1` normal/muted text on canvas and surfaces; `>= 3:1` interactive borders and focus rings) enforced by automated unit tests in `crates/seadive-gui/src/tokens.rs`.
- **Keyboard access:** Complete navigation and primary workflows operable without a mouse (`Ctrl+K`, `Ctrl+1..5`, `F2`–`F9`, `Ctrl+P`, `Y`/`Enter`/`N`/`Esc`, `Ctrl+Q`), visible focus rings on active inputs/buttons.
- **Screen readers:** `eframe` `accesskit` feature remains enabled for Windows UI Automation accessibility exposure.
- **Motion:** Respects Windows `SPI_GETCLIENTAREAANIMATION` and explicit in-app `Reduced Motion` setting; never conveys state exclusively through animation.
- **Color independence:** Every semantic state pairs color with an icon glyph and explicit text label.
