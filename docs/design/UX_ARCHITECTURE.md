# Seadive — UX & Information Architecture

**Document:** `docs/design/UX_ARCHITECTURE.md`  
**Last updated:** 2026-12-19

---

## 1. Navigation Structure

Single-level persistent left sidebar (204 pt expanded, collapsible to 60 pt icon rail; auto-adapts cleanly at narrow widths):

1. **Command Center** (`Ctrl+1`) — Home, command input, live execution timeline, recent activity
2. **Activity** (`Ctrl+2`) — Persistent SQLite task history, search, filters, expandable action audit
3. **Workflows** (`Ctrl+3`) — Saved reusable workflows, precondition inspection, replay, safe delete
4. **Providers** (`Ctrl+4`, `F9`, `Ctrl+P`) — Built-in presets, custom OpenAI-compatible endpoints, Credential Manager keys, live `/models` browser
5. **Settings** (`Ctrl+5`, `Ctrl+,`) — Appearance, Motion, Safety defaults, Intelligence runtime config, Voice/Vision models, Diagnostics, Benchmarks, About

Footer of sidebar: concise operational status dot (Provider key status + Voice STT status) and compact collapse toggle.

---

## 2. Contextual App Header Bar

Sits directly beneath the matched native Windows 11 caption bar (44 pt height):
- **Left:** Active view title (or crisp Seadive mark on Command Center) + live Agent State pill (`IDLE` / `OBSERVING` / `PLANNING` / `EXECUTING` / `VERIFYING` / `AWAITING APPROVAL` / `PAUSED` / `COMPLETED` / `FAILED`).
- **Right:** Quick Jump trigger button (`Search… Ctrl+K`), Provider/Model pill button (opens Providers), Theme quick-toggle (`Light`/`Dark`), and compact memory readout when relevant.

---

## 3. Core User Journeys

### 3.1 Command Submission Flow
1. User opens Seadive → Command Center input receives immediate keyboard focus.
2. User types natural-language instruction (or presses `F2` for push-to-talk voice, or `↑`/`↓` to recall session history) and presses `Enter` (or clicks primary `Run` button).
3. Input clears; a task header card anchors the top of the **Execution Timeline**; `SessionState::start_task_execution` launches in-process on the Tokio runtime.
4. UI thread never blocks — `SessionEvent` wakeup bridge triggers repaint only on real state transitions.

### 3.2 Task Execution & Steering Flow
1. Timeline appends typed events strictly from real `SessionEvent::Agent` emissions:
   - `Observing` → `Observed` (active window, browser URL, screenshot indicator)
   - `Planning` → `Planned` (concise human summary / `display_text`, turn number, step count, model latency — **never raw chain-of-thought**)
   - `TurnExecuted` (each audited action with permission badge, target summary, auth decision, verified / denied / failed outcome)
   - `Steered`, `Retrying`, `Question`, `OverlayUpdated`, `ApprovalNeeded`, `TaskFinished`
2. If the user types into the command bar mid-flight, execution pauses safely (`PAUSED (STEERING)`) and submitting sends the steering instruction via `apply_mid_flight_steering`.
3. `Pause` / `Resume` buttons and `F5` (`Stop`) cancel or pause deterministically from any active state.
4. Users can toggle **Raw log** disclosure below the timeline to inspect verbatim `SessionState::logs` lines.

### 3.3 Approval / Permission Flow
1. Backend safety engine emits `SessionEvent::ApprovalNeeded` with `ActionStep`, BLAKE3 fingerprint, and `SyncSender<ApprovalDecision>`.
2. Screen dims with Smoke scrim; centered Approval Modal enters smoothly with semantic rim (`warning` amber for `MODIFYING`, `error` crimson for `CONSEQUENTIAL`).
3. Modal displays:
   - Permission class badge + Step ID + truncated BLAKE3 fingerprint
   - Friendly operation title (`ActionKind::friendly_description()`)
   - Exact target (`ActionKind::target_summary()`) inside monospace recessed well
   - Why approval is required + potential consequence statement
   - Cancellation note (`Deny` / `Esc` / `N` aborts safely without side effects)
   - Visually distinct buttons: neutral-outlined `Deny [N / Esc]` vs semantic-filled `Approve [Y / Enter]`.
4. Pressing `Y`/`Enter` or `N`/`Esc` responds immediately over the bounded channel.

### 3.4 Error & Recovery Flows
- **Missing API key:** Clear banner in Command Center & Providers pointing directly to `Set Key` / `Browse Models` (never fails silently).
- **Malformed/rejected plan (`AgentEvent::Retrying`):** Timeline shows amber retry row with concise summarized error and recovery context.
- **Task failure:** Timeline concludes with calm red summary row + human-readable error (`format_user_error`) + toast notification.
- **SQLite / config write errors:** Displayed inline with exact error context; never faked as success.

### 3.5 Empty States
- **Command Center (idle, fresh session):** Clean centered/left-aligned mark, crisp tagline *"Ready when you are."*, subtle recent tasks from SQLite (if any), and concise keyboard shortcut keycaps (`Enter`, `F2`, `F7`, `Ctrl+K`).
- **Activity (no recorded tasks):** Minimal clock icon, *"No tasks recorded yet"*, explanation that tasks run from Command Center persist automatically in SQLite.
- **Workflows (none saved):** Minimal workflow icon, *"No saved workflows"*, factual note on how saved workflows appear here.
- **Search no matches:** *"No items match `<query>`"* with one-click `Clear filter`.

---

## 4. Settings Architecture (100% Real, Zero Fake Controls)

| Section | Control | Backing Storage | Active? |
|---|---|---|---|
| **Appearance** | Theme (`System` / `Light` / `Dark`) | `%APPDATA%\Seadive\gui-prefs.json` | Active |
| **Appearance** | Motion (`System` / `Full` / `Reduced`) | `%APPDATA%\Seadive\gui-prefs.json` | Active |
| **Appearance** | Sidebar expanded/collapsed | `%APPDATA%\Seadive\gui-prefs.json` | Active |
| **General & Safety** | Approval mode (`Confirm`, `Auto-UI`, `Full-Auto`, `Guide`) | `SessionState` (runtime session) | Active |
| **General & Safety** | On-demand Vision capture (`F4`) | `SessionState` + `AppConfig.intelligence.vision_enabled` | Active |
| **General & Safety** | SoM OCR & icon grounding | `SessionState::som_enabled` | Active |
| **General & Safety** | Browser CDP port (`9222`) | Session runtime flag | Read-only (session) |
| **Intelligence Runtime** | Request timeout (`timeout_ms`), Max retries (`0–5`), Log level | `AppConfig` + `seadive_core::save_config` | Active (persists to `config.toml`) |
| **Voice & Vision Models** | Moonshine Medium CPU STT status + download/preload (`F3`) | `VoiceStatusReport` / `prepare_moonshine_model` | Active |
| **Voice & Vision Models** | Windows OCR (built-in) + `icon_detect` ONNX download | `VisionStatusReport` / `download_icon_detect_model` | Active |
| **Diagnostics** | Doctor environment readout + Native Runtime Benchmark (10 iters) | `DoctorReport` / `run_native_benchmarks` | Active |
| **About & Roadmap** | Version, license, architecture summary, planned deferred items (`SPEC.md` §19) | Static facts | Read-only / Planned clearly labeled |

---

## 5. UI State Model (Separated from Agent Execution State)

- **Agent execution state:** Owned solely by `seadive_session::SessionState` (shared identically with CLI/TUI).
- **UI presentation state:** Owned by `SeadiveGuiApp` (`active_tab`, `prefs`, `motion`, `timeline_items`, `search_queries`, `filter_selections`, `expanded_rows`, `modal_state`, `toasts`, `pending_delete_confirm`, `settings_draft`).
- **Communication:** Bounded/non-blocking `mpsc` channels (`ev_rx`, `extra_rx`) with wakeup thread calling `egui::Context::request_repaint()` only when events arrive. UI thread never blocks on disk I/O, network, SQLite writes, benchmarks, or model inference.

---

## 6. Keyboard Map

| Shortcut | Scope | Action |
|---|---|---|
| `Ctrl+K` | Global | Open / close Quick Jump command palette |
| `Ctrl+1` .. `Ctrl+5` | Global | Jump to Command Center / Activity / Workflows / Providers / Settings |
| `Ctrl+,` | Global | Open Settings |
| `Ctrl+P` / `F9` | Global | Open Providers & Models |
| `F2` | Global | Start / stop push-to-talk voice recording |
| `F3` | Global | Prepare / preload Moonshine STT CPU model |
| `F4` | Global | Toggle on-demand WGC Vision capture |
| `F5` | Global | Cancel active task |
| `F6` | Global | Cycle approval mode (`Confirm → Auto-UI → Full-Auto → Guide`) |
| `F7` | Global | Toggle Hands-Free mode + floating notch |
| `F8` | Global | Clear active screen overlay |
| `↑` / `↓` | Command input | Recall previous / next command from session history |
| `Y` / `Enter` | Approval modal | Approve bound action |
| `N` / `Esc` | Approval modal | Deny bound action |
| `Esc` | Global | Dismiss modal/palette, clear overlay, or resume steering pause |
| `Ctrl+Q` | Global | Quit application cleanly (`session.shutdown()`) |
