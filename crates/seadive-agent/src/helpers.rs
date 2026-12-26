use std::collections::hash_map::DefaultHasher;
use std::future::Future;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use crate::error::AgentError;
use crate::executor::ActionOutput;
use crate::loop_runner::AgentLoopConfig;
use crate::overlay::is_valid_rect;
use seadive_browser::BrowserDomSnapshot;
use seadive_core::{
    ActionKind, ActionStep, ActionTarget, CapturedFrame, PermissionClass, Rect, ScreenPoint,
    UiTargetRef, VerificationSpec, WindowInfo,
};
use seadive_intelligence::{
    CompactSomMark, CompiledStroke, UiSection, compile_canvas_strokes_to_screen,
    detect_blank_canvas_rect,
};
use seadive_memory::{ApprovalRecord, WorkflowPreconditionContext};
use seadive_perception::DesktopObservation;
use seadive_runtime::{CancelToken, RuntimeError};
use seadive_safety::AuditEntry;
use seadive_windows::{
    DesktopIconInfo, UiaClient, enumerate_desktop_icons, enumerate_windows, find_taskbar_window,
};

/// Only used when the user explicitly passes `--max-turns N > 0`; unlimited runs never extend.
pub(crate) const MAX_EXPLICIT_TURN_BUDGET_EXTENSIONS: usize = 8;
/// Stop promptly once the exact same plan repeats against unchanged context.
pub(crate) const STUCK_PLAN_REPEAT_TURNS: usize = 3;
/// Stop promptly after consecutive failed turns with no successful progress.
pub(crate) const STUCK_FAILURE_TURNS: usize = 3;
/// Stop when the model keeps requesting screenshots without issuing steps.
pub(crate) const STUCK_VISION_REQUEST_TURNS: usize = 2;
/// Bound final visual verification requests so capture failures cannot spin forever.
pub(crate) const MAX_FINAL_VISUAL_VERIFICATION_REQUESTS: usize = 2;
/// Bound unverified close re-observation requests so a hallucinated closure cannot loop forever.
pub(crate) const MAX_CLOSE_CONFIRMATION_REQUESTS: usize = 2;

struct HashWriter<'a>(&'a mut DefaultHasher);

impl std::fmt::Write for HashWriter<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.write(s.as_bytes());
        Ok(())
    }
}

pub(crate) fn plan_signature(steps: &[ActionStep]) -> u64 {
    use std::fmt::Write;
    let mut hasher = DefaultHasher::new();
    steps.len().hash(&mut hasher);
    for step in steps {
        step.timeout_ms.hash(&mut hasher);
        let _ = write!(
            HashWriter(&mut hasher),
            "|{:?}|{:?};",
            step.action,
            step.verification
        );
    }
    hasher.finish()
}

pub(crate) fn observation_signature(
    obs: &DesktopObservation,
    browser: Option<&BrowserDomSnapshot>,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    if let Some(win) = &obs.target_window {
        b't'.hash(&mut hasher);
        win.id.0.hash(&mut hasher);
        win.title.hash(&mut hasher);
    }
    obs.windows.len().hash(&mut hasher);
    for win in &obs.windows {
        b'w'.hash(&mut hasher);
        win.id.0.hash(&mut hasher);
        win.title.hash(&mut hasher);
        win.is_minimized.hash(&mut hasher);
    }
    obs.tree.len().hash(&mut hasher);
    for node in &obs.tree {
        b'n'.hash(&mut hasher);
        node.depth.hash(&mut hasher);
        node.element.name.hash(&mut hasher);
        node.element.automation_id.hash(&mut hasher);
    }
    if let Some(br) = browser {
        b'b'.hash(&mut hasher);
        br.url.hash(&mut hasher);
        br.page_state.hash(&mut hasher);
        br.elements.len().hash(&mut hasher);
        for el in &br.elements {
            el.selector.hash(&mut hasher);
            el.label.hash(&mut hasher);
            el.text.hash(&mut hasher);
        }
    }
    hasher.finish()
}

pub(crate) fn plan_has_visual_annotation(steps: &[ActionStep]) -> bool {
    steps.iter().any(|step| match &step.action {
        ActionKind::Drag { .. } | ActionKind::DrawCanvas { .. } => true,
        ActionKind::AnnotateScreen {
            title,
            message,
            annotations,
            clear,
            spotlight,
            ..
        } => {
            let has_text = title.as_deref().is_some_and(|t| !t.trim().is_empty())
                || message.as_deref().is_some_and(|m| !m.trim().is_empty());
            !(*clear && annotations.is_empty() && !has_text && spotlight.is_none())
        }
        _ => false,
    })
}

pub(crate) fn plan_has_canvas_draw(steps: &[ActionStep]) -> bool {
    steps.iter().any(|step| {
        matches!(
            step.action,
            ActionKind::Drag { .. } | ActionKind::DrawCanvas { .. }
        )
    })
}

pub(crate) fn extract_canvas_roi_from_steps(steps: &[ActionStep]) -> Option<Rect> {
    for step in steps {
        match &step.action {
            ActionKind::DrawCanvas { canvas_rect, .. } if is_valid_rect(*canvas_rect) => {
                return Some(*canvas_rect);
            }
            ActionKind::Drag { points, .. } if points.len() >= 2 => {
                let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
                for pt in points {
                    l = l.min(pt.x);
                    t = t.min(pt.y);
                    r = r.max(pt.x);
                    b = b.max(pt.y);
                }
                return Some(Rect {
                    left: l.saturating_sub(24),
                    top: t.saturating_sub(24),
                    right: r.saturating_add(24),
                    bottom: b.saturating_add(24),
                });
            }
            _ => {}
        }
    }
    None
}

fn parse_browser_canvas_rect(page_state: Option<&str>) -> Option<Rect> {
    let raw = page_state?;
    let marker = "canvas=[";
    let start = raw.find(marker)? + marker.len();
    let end = raw[start..].find(']')? + start;
    let slice = &raw[start..end];
    let (lt, rb) = slice.split_once("..")?;
    let (l, t) = lt.split_once(',')?;
    let (r, b) = rb.split_once(',')?;
    let rect = Rect {
        left: l.trim().parse().ok()?,
        top: t.trim().parse().ok()?,
        right: r.trim().parse().ok()?,
        bottom: b.trim().parse().ok()?,
    };
    is_valid_rect(rect).then_some(rect)
}

pub(crate) struct PrevFrameCache {
    pub(crate) frame: CapturedFrame,
    pub(crate) origin: ScreenPoint,
    pub(crate) som_marks: Vec<CompactSomMark>,
    pub(crate) sections: Vec<UiSection>,
}

pub(crate) struct PreDrawSnapshot {
    pub(crate) frame: Arc<CapturedFrame>,
    pub(crate) origin: ScreenPoint,
    pub(crate) roi: Option<Rect>,
    pub(crate) compiled_strokes: Vec<CompiledStroke>,
}

pub(crate) fn detect_uia_canvas_surface(
    obs: &DesktopObservation,
) -> Option<(Option<String>, Option<Rect>)> {
    let win_rect = obs.target_window.as_ref().map(|w| w.rect);
    let mut best: Option<(i32, i64, Option<String>, Rect)> = None;
    for node in &obs.tree {
        let r = node.element.bounding_rect;
        if !r.is_valid() || r.width() < 240 || r.height() < 180 {
            continue;
        }
        if let Some(wr) = win_rect
            && r.width() >= wr.width().saturating_sub(24)
            && r.height() >= wr.height().saturating_sub(40)
        {
            continue;
        }
        let ct = node.element.control_type_name.to_ascii_lowercase();
        let name = node.element.name.trim();
        let name_l = name.to_ascii_lowercase();
        let aid = node.element.automation_id.trim();
        let aid_l = aid.to_ascii_lowercase();
        let has_canvas_hint = name_l.contains("canvas")
            || name_l.contains("drawing")
            || name_l.contains("stage")
            || aid_l.contains("canvas")
            || aid_l.contains("image")
            || aid_l.contains("board");
        let is_surface_type = matches!(ct.as_str(), "pane" | "image" | "custom" | "document")
            || (ct == "group" && (!aid.is_empty() || has_canvas_hint));
        if !is_surface_type && !has_canvas_hint {
            continue;
        }
        let priority = if has_canvas_hint { 2 } else { 1 };
        let area = i64::from(r.width()) * i64::from(r.height());
        if best
            .as_ref()
            .is_none_or(|(bp, ba, _, _)| priority > *bp || (priority == *bp && area > *ba))
        {
            let label = (!name.is_empty()).then(|| name.to_string());
            best = Some((priority, area, label, r));
        }
    }
    best.map(|(_, _, label, rect)| (label, Some(rect)))
}

/// Recognizes keyboard shortcuts that close the foreground window or browser tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseChord {
    WindowClose,
    TabClose,
}

fn key_token_is(key: &str, aliases: &[&str]) -> bool {
    aliases.iter().any(|alias| key.eq_ignore_ascii_case(alias))
}

pub(crate) fn classify_close_chord(keys: &[String]) -> Option<CloseChord> {
    let (mut alt, mut ctrl, mut shift, mut win, mut f4, mut w) =
        (false, false, false, false, false, false);
    for raw in keys {
        let key = raw.trim();
        if key_token_is(key, &["alt", "lalt", "menu"]) {
            alt = true;
        } else if key_token_is(key, &["ctrl", "control", "lctrl", "rctrl", "rcontrol"]) {
            ctrl = true;
        } else if key_token_is(key, &["shift", "lshift", "rshift"]) {
            shift = true;
        } else if key_token_is(key, &["win", "lwin", "rwin", "super", "meta"]) {
            win = true;
        } else if key_token_is(key, &["f4"]) {
            f4 = true;
        } else if key_token_is(key, &["w"]) {
            w = true;
        } else {
            return None;
        }
    }
    if f4 && alt && !ctrl && !shift && !win {
        return Some(CloseChord::WindowClose);
    }
    if f4 && ctrl && !alt && !win {
        return Some(CloseChord::TabClose);
    }
    if w && ctrl && !alt && !win {
        return Some(CloseChord::TabClose);
    }
    None
}

pub(crate) fn instruction_has_close_intent(instruction: &str) -> bool {
    let lower = instruction.to_ascii_lowercase();
    if lower.contains("turn off") || lower.contains("shut off") || lower.contains("end task") {
        return true;
    }
    instruction
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|token| !token.is_empty())
        .any(|token| {
            token.eq_ignore_ascii_case("close")
                || token.eq_ignore_ascii_case("closing")
                || token.eq_ignore_ascii_case("exit")
                || token.eq_ignore_ascii_case("quit")
                || token.eq_ignore_ascii_case("dismiss")
                || token.eq_ignore_ascii_case("shut")
                || token.eq_ignore_ascii_case("shutdown")
                || token.eq_ignore_ascii_case("terminate")
                || token.eq_ignore_ascii_case("kill")
        })
}

fn ui_target_looks_like_close(target: &UiTargetRef) -> bool {
    let name_is_close = |value: &str| {
        value
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|token| !token.is_empty())
            .any(|token| {
                token.eq_ignore_ascii_case("close")
                    || token.eq_ignore_ascii_case("exit")
                    || token.eq_ignore_ascii_case("quit")
            })
    };
    name_is_close(target.fallback_query.name.as_deref().unwrap_or(""))
        || name_is_close(target.fallback_query.automation_id.as_deref().unwrap_or(""))
}

fn is_chromium_process_name(process_name: Option<&str>) -> bool {
    process_name.is_some_and(|p| {
        let lower = p.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "chrome.exe"
                | "msedge.exe"
                | "brave.exe"
                | "chromium.exe"
                | "opera.exe"
                | "vivaldi.exe"
                | "arc.exe"
                | "thorium.exe"
        )
    })
}

/// Attaches declarative verification to unverified close shortcuts so a missed close is never
/// reported as a completed step.
pub(crate) fn auto_attach_close_verifications(
    steps: &mut [ActionStep],
    foreground: Option<&WindowInfo>,
    windows: &[WindowInfo],
    browser: Option<&BrowserDomSnapshot>,
) {
    let mut focused_window = None;
    for step in steps.iter_mut() {
        if let ActionKind::FocusWindow { window } = step.action {
            focused_window = Some(window);
        }
        if !matches!(step.verification, VerificationSpec::None) {
            continue;
        }
        let ActionKind::PressKey { keys } = &step.action else {
            continue;
        };
        let Some(chord) = classify_close_chord(keys) else {
            continue;
        };
        let target_id = focused_window.or_else(|| foreground.map(|w| w.id));
        match chord {
            CloseChord::WindowClose => {
                if let Some(window) = target_id {
                    step.verification = VerificationSpec::WindowClosed { window };
                }
            }
            CloseChord::TabClose => {
                let target_is_chromium = target_id.is_some_and(|id| {
                    windows
                        .iter()
                        .find(|w| w.id == id)
                        .or_else(|| foreground.filter(|w| w.id == id))
                        .is_some_and(|w| is_chromium_process_name(w.process_name.as_deref()))
                });
                if target_is_chromium && let Some(br) = browser {
                    step.verification = VerificationSpec::BrowserTabClosed {
                        endpoint_port: br.port,
                        target_id: br.target_id.clone(),
                    };
                }
            }
        }
    }
}

/// Stable pre/post fingerprint of top-level windows and the active browser target used to confirm
/// that a close action actually changed desktop/browser state.
pub(crate) fn close_state_signature(
    obs: &DesktopObservation,
    browser: Option<&BrowserDomSnapshot>,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    let mut windows: Vec<&WindowInfo> = obs
        .windows
        .iter()
        .filter(|w| w.is_visible && (!w.title.trim().is_empty() || w.is_foreground))
        .collect();
    windows.sort_by_key(|w| w.id.0);
    windows.len().hash(&mut hasher);
    for w in windows {
        w.id.0.hash(&mut hasher);
        w.title.hash(&mut hasher);
    }
    if let Some(br) = browser {
        b'b'.hash(&mut hasher);
        br.port.hash(&mut hasher);
        br.target_id.hash(&mut hasher);
        br.title.hash(&mut hasher);
        br.url.hash(&mut hasher);
    }
    hasher.finish()
}

pub(crate) fn step_is_unverified_close_action(step: &ActionStep, close_request: bool) -> bool {
    if !matches!(step.verification, VerificationSpec::None) {
        return false;
    }
    match &step.action {
        ActionKind::PressKey { keys } => classify_close_chord(keys).is_some(),
        ActionKind::InvokeControl { target } => ui_target_looks_like_close(target),
        ActionKind::Click { target, .. } | ActionKind::DoubleClick { target } => match target {
            ActionTarget::UiaElement(target) => ui_target_looks_like_close(target),
            ActionTarget::WindowHandle(_) => false,
            _ => close_request,
        },
        _ => false,
    }
}

/// Tracks the commanded close target within a task so stray close shortcuts or clicks cannot
/// accidentally close unrelated apps, host terminals, or Seadive itself.
#[derive(Debug, Clone)]
pub(crate) struct CloseGuard {
    multi_close: bool,
    verified_close_succeeded: bool,
    has_unverified_close: bool,
    last_close_state: Option<u64>,
    locked_process: Option<String>,
}

impl CloseGuard {
    pub(crate) fn new(instruction: &str) -> Self {
        let multi_close = instruction
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|t| {
                matches!(
                    t.to_ascii_lowercase().as_str(),
                    "all"
                        | "both"
                        | "two"
                        | "three"
                        | "four"
                        | "five"
                        | "multiple"
                        | "tabs"
                        | "windows"
                        | "apps"
                        | "everything"
                )
            });
        Self {
            multi_close,
            verified_close_succeeded: false,
            has_unverified_close: false,
            last_close_state: None,
            locked_process: None,
        }
    }

    pub(crate) fn record_step_target(
        &mut self,
        step: &ActionStep,
        target_win: Option<&WindowInfo>,
        verified_close: bool,
        close_state: u64,
    ) {
        if self.locked_process.is_none()
            && let Some(proc_name) = target_win.and_then(|w| w.process_name.as_deref())
            && !proc_name.trim().is_empty()
        {
            self.locked_process = Some(proc_name.to_string());
        }
        self.last_close_state = Some(close_state);
        let is_declarative_close = matches!(
            step.verification,
            VerificationSpec::WindowClosed { .. } | VerificationSpec::BrowserTabClosed { .. }
        );
        if verified_close && is_declarative_close {
            self.verified_close_succeeded = true;
        } else {
            self.has_unverified_close = true;
        }
    }

    pub(crate) fn record_executed(
        &mut self,
        steps: &[ActionStep],
        audit: &[AuditEntry],
        obs: &DesktopObservation,
        instruction: &str,
        close_state: u64,
    ) {
        let close_request = instruction_has_close_intent(instruction);
        let mut effective = obs.target_window.as_ref().or(obs.active_window.as_ref());
        for step in steps {
            if let ActionKind::FocusWindow { window } = step.action {
                effective = obs.windows.iter().find(|w| w.id == window);
                continue;
            }
            let Some(target_win) = resolve_close_step_target(step, obs, effective, close_request)
            else {
                continue;
            };
            let verified_close = audit
                .iter()
                .any(|entry| entry.action_id == step.id && entry.verified);
            let safe_target = target_win.filter(|w| !is_protected_close_window(w, instruction));
            self.record_step_target(step, safe_target, verified_close, close_state);
        }
    }
}

fn is_protected_close_window(win: &WindowInfo, instruction: &str) -> bool {
    if matches!(
        win.class_name.as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd"
    ) {
        return true;
    }
    let lower_inst = instruction.to_ascii_lowercase();
    let proc_lower = win
        .process_name
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(proc_lower.as_str(), "seadive.exe" | "seadive-gui.exe") {
        return !lower_inst.contains("seadive");
    }
    if matches!(
        proc_lower.as_str(),
        "windowsterminal.exe"
            | "openconsole.exe"
            | "conhost.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "cmd.exe"
    ) {
        return ![
            "terminal",
            "powershell",
            "pwsh",
            "cmd",
            "command prompt",
            "console",
        ]
        .iter()
        .any(|k| lower_inst.contains(k));
    }
    false
}

fn extract_close_target_query(instruction: &str) -> Option<String> {
    let lower = instruction.to_ascii_lowercase();
    let verbs = [
        "shut down ",
        "terminate ",
        "closing ",
        "close ",
        "exit ",
        "quit ",
    ];
    let rest = verbs
        .iter()
        .find_map(|v| lower.find(v).map(|idx| &lower[idx + v.len()..]))?;
    let mut clause = rest
        .split(['.', '!', '?', ',', ';'])
        .next()
        .unwrap_or(rest)
        .trim();
    for sep in [" and ", " then ", " please", " now"] {
        if let Some(idx) = clause.find(sep) {
            clause = clause[..idx].trim();
        }
    }
    loop {
        let trimmed = clause;
        for pfx in [
            "the ",
            "my ",
            "this ",
            "that ",
            "a ",
            "an ",
            "active ",
            "current ",
            "app ",
            "application ",
            "window ",
            "program ",
        ] {
            if let Some(after) = clause.strip_prefix(pfx) {
                clause = after.trim();
            }
        }
        if clause == trimmed {
            break;
        }
    }
    for sfx in [" app", " application", " window", " program"] {
        if let Some(before) = clause.strip_suffix(sfx) {
            clause = before.trim();
        }
    }
    if clause.is_empty()
        || matches!(
            clause,
            "tab"
                | "tabs"
                | "window"
                | "windows"
                | "app"
                | "apps"
                | "it"
                | "that"
                | "this"
                | "all"
                | "everything"
        )
    {
        return None;
    }
    Some(clause.to_string())
}

fn window_matches_query(win: &WindowInfo, query: &str) -> bool {
    let q_tokens: Vec<&str> = query
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    if q_tokens.is_empty() {
        return true;
    }
    let title_l = win.title.to_ascii_lowercase();
    let proc_lower = win
        .process_name
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let proc_stem = proc_lower.strip_suffix(".exe").unwrap_or(&proc_lower);
    q_tokens
        .iter()
        .all(|qt| title_l.contains(qt) || proc_stem.contains(qt))
}

/// Returns `Some(target_window_opt)` when `step` is a close action (shortcut, Close UIA control,
/// or screen click during a close request), or `None` when it is not a close action.
fn resolve_close_step_target<'a>(
    step: &ActionStep,
    obs: &'a DesktopObservation,
    effective: Option<&'a WindowInfo>,
    close_request: bool,
) -> Option<Option<&'a WindowInfo>> {
    match &step.action {
        ActionKind::PressKey { keys } if classify_close_chord(keys).is_some() => Some(effective),
        ActionKind::InvokeControl { target } if ui_target_looks_like_close(target) => Some(
            obs.windows
                .iter()
                .find(|w| w.id == target.window)
                .or(effective),
        ),
        ActionKind::Click { target, .. } | ActionKind::DoubleClick { target } => match target {
            ActionTarget::UiaElement(t) if ui_target_looks_like_close(t) => {
                Some(obs.windows.iter().find(|w| w.id == t.window).or(effective))
            }
            ActionTarget::ScreenPoint(pt)
                if close_request && matches!(step.action, ActionKind::Click { .. }) =>
            {
                let hit = obs
                    .windows
                    .iter()
                    .find(|w| w.is_visible && !w.is_minimized && w.rect.contains(pt.x, pt.y))
                    .or(effective);
                Some(hit)
            }
            _ => None,
        },
        _ => None,
    }
}

/// Rejects close actions that would hit the wrong app, a protected window (host terminal / Seadive),
/// or a second window/tab after a singular close already succeeded or changed desktop state.
pub(crate) fn guard_close_plan(
    steps: &[ActionStep],
    obs: &DesktopObservation,
    browser: Option<&BrowserDomSnapshot>,
    instruction: &str,
    guard: &CloseGuard,
) -> Result<(), String> {
    let close_request = instruction_has_close_intent(instruction);
    let named_target = extract_close_target_query(instruction);
    let named_match_exists = named_target
        .as_deref()
        .is_some_and(|q| resolve_open_window_for_query(&obs.windows, q).is_some());
    let current_state = close_state_signature(obs, browser);
    let mut effective = obs.target_window.as_ref().or(obs.active_window.as_ref());
    let mut planned_close_count = 0usize;

    for step in steps {
        if let ActionKind::FocusWindow { window } = step.action {
            effective = obs.windows.iter().find(|w| w.id == window);
            continue;
        }
        let Some(target_win) = resolve_close_step_target(step, obs, effective, close_request)
        else {
            continue;
        };
        if !guard.multi_close && guard.verified_close_succeeded {
            return Err(
                "target window/tab is already closed and verified; do NOT execute another close action — return steps:[] and done:true"
                    .to_string(),
            );
        }
        if !guard.multi_close && planned_close_count > 0 {
            return Err(
                "refusing to run multiple close actions in one turn for a singular close request; execute one close and re-observe before closing anything else"
                    .to_string(),
            );
        }
        if !guard.multi_close
            && guard.has_unverified_close
            && guard
                .last_close_state
                .is_some_and(|prev| prev != current_state)
        {
            return Err(
                "desktop/browser state already changed after the previous close action; verify whether the target is already closed and return steps:[] with done:true instead of closing another window or tab"
                    .to_string(),
            );
        }
        if let Some(win) = target_win {
            let proc_name = win.process_name.as_deref().unwrap_or(&win.title);
            if is_protected_close_window(win, instruction) {
                return Err(format!(
                    "refusing to close protected window `{proc_name}` (`{}`); focus only the window the user asked to close, or return steps:[] and done:true if it is already closed",
                    win.title
                ));
            }
            if let Some(locked) = &guard.locked_process
                && win
                    .process_name
                    .as_deref()
                    .is_none_or(|p| !p.eq_ignore_ascii_case(locked))
            {
                return Err(format!(
                    "refusing to close `{proc_name}` because this task is locked to `{locked}`; if `{locked}` is already closed, return steps:[] and done:true"
                ));
            }
            if named_match_exists
                && let Some(q) = named_target.as_deref()
                && !window_matches_query(win, q)
            {
                return Err(format!(
                    "refusing to close `{proc_name}` because instruction asks to close `{q}`; focus the matching `{q}` window first"
                ));
            }
        }
        planned_close_count += 1;
    }
    Ok(())
}

pub(crate) fn plan_mixes_modal_shortcut_with_draw(steps: &[ActionStep]) -> bool {
    let mut saw_modal_shortcut = false;
    for step in steps {
        match &step.action {
            ActionKind::PressKey { keys } => {
                let has_ctrl = keys
                    .iter()
                    .any(|k| k.eq_ignore_ascii_case("ctrl") || k.eq_ignore_ascii_case("control"));
                let has_modal_key = keys.iter().any(|k| {
                    k.eq_ignore_ascii_case("n")
                        || k.eq_ignore_ascii_case("o")
                        || k.eq_ignore_ascii_case("w")
                });
                if has_ctrl && has_modal_key {
                    saw_modal_shortcut = true;
                }
            }
            ActionKind::DrawCanvas { .. } | ActionKind::Drag { .. } if saw_modal_shortcut => {
                return true;
            }
            _ => {}
        }
    }
    false
}

pub(crate) fn sanitize_draw_canvas_step_rects(
    steps: &mut [ActionStep],
    detected_roi: Option<Rect>,
) {
    let Some(roi) = detected_roi.filter(|r| r.width() >= 200 && r.height() >= 180) else {
        return;
    };
    for step in steps {
        if let ActionKind::DrawCanvas { canvas_rect, .. } = &mut step.action {
            let il = canvas_rect.left.max(roi.left);
            let it = canvas_rect.top.max(roi.top);
            let ir = canvas_rect.right.min(roi.right);
            let ib = canvas_rect.bottom.min(roi.bottom);
            let cw = i64::from(canvas_rect.width().max(1));
            let ch = i64::from(canvas_rect.height().max(1));
            let area_canvas = cw * ch;
            let area_inter = if ir > il && ib > it {
                i64::from(ir - il) * i64::from(ib - it)
            } else {
                0
            };
            let spills_outside = canvas_rect.left < roi.left - 12
                || canvas_rect.top < roi.top - 12
                || canvas_rect.right > roi.right + 12
                || canvas_rect.bottom > roi.bottom + 12;
            if area_inter * 2 < area_canvas || spills_outside {
                *canvas_rect = roi;
            }
        }
    }
}

pub(crate) fn collect_compiled_strokes_from_steps(steps: &[ActionStep]) -> Vec<CompiledStroke> {
    let mut out = Vec::new();
    for step in steps {
        match &step.action {
            ActionKind::DrawCanvas {
                canvas_rect,
                preserve_aspect,
                strokes,
            } => {
                out.extend(compile_canvas_strokes_to_screen(
                    *canvas_rect,
                    *preserve_aspect,
                    strokes,
                ));
            }
            ActionKind::Drag { points, .. } if points.len() >= 2 => {
                let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
                for p in points {
                    l = l.min(p.x);
                    t = t.min(p.y);
                    r = r.max(p.x);
                    b = b.max(p.y);
                }
                out.push(CompiledStroke {
                    label: format!("Drag(pts={})", points.len()),
                    points: points.clone(),
                    bbox: Rect {
                        left: l,
                        top: t,
                        right: r.max(l + 1),
                        bottom: b.max(t + 1),
                    },
                });
            }
            _ => {}
        }
    }
    out
}

pub(crate) fn resolve_canvas_candidate_rect(
    obs: &DesktopObservation,
    browser: Option<&BrowserDomSnapshot>,
    screenshot: Option<&CapturedFrame>,
    frame_origin: ScreenPoint,
) -> Option<Rect> {
    if let Some(br_rect) = parse_browser_canvas_rect(browser.and_then(|b| b.page_state.as_deref()))
    {
        return Some(br_rect);
    }
    if let Some((_, Some(surface_rect))) = detect_uia_canvas_surface(obs) {
        return Some(surface_rect);
    }
    screenshot.and_then(|frame| detect_blank_canvas_rect(frame, frame_origin))
}

pub(crate) fn resolve_element_id_targets(
    steps: &mut [ActionStep],
    ctx: &seadive_intelligence::CompactContext,
    obs: &DesktopObservation,
) {
    let win_id = obs
        .target_window
        .as_ref()
        .or(obs.active_window.as_ref())
        .map(|w| w.id);

    let lookup_target = |id: usize| -> Option<ActionTarget> {
        if let Some(mark) = ctx.som_marks.iter().find(|m| m.id == id) {
            return Some(ActionTarget::ScreenPoint(mark.center));
        }
        if let Some(el) = ctx.elements.iter().find(|e| e.id == Some(id))
            && let Some(window) = win_id
        {
            let matched_node = obs.tree.iter().find(|n| {
                n.element.bounding_rect == el.rect
                    && n.element.control_type == el.control_type
                    && n.element.name == el.name
            });
            let runtime_id = matched_node
                .map(|n| n.element.runtime_id.clone())
                .unwrap_or_default();
            return Some(ActionTarget::UiaElement(UiTargetRef {
                window,
                runtime_id,
                fallback_query: seadive_core::UiQuery {
                    name: (!el.name.is_empty()).then(|| el.name.clone()),
                    automation_id: (!el.automation_id.is_empty()).then(|| el.automation_id.clone()),
                    control_type: Some(el.control_type),
                    max_results: 32,
                },
            }));
        }
        if let Some(br) = ctx.browser.as_ref()
            && let Some(dom) = br.elements.iter().find(|e| e.id == Some(id))
        {
            return Some(ActionTarget::BrowserDom {
                target_id: br.target_id.clone(),
                selector: dom.selector.clone(),
            });
        }
        None
    };

    for step in steps {
        // Rewrite Click/TypeText on a DOM element_id directly into CDP BrowserClick/BrowserType.
        if let ActionKind::Click {
            target: ActionTarget::ElementId(id),
            button: seadive_core::MouseButtonKind::Left,
        } = &step.action
            && let Some(br) = ctx.browser.as_ref()
            && let Some(dom) = br.elements.iter().find(|e| e.id == Some(*id))
        {
            step.action = ActionKind::BrowserClick {
                endpoint_port: br.port,
                target_id: Some(br.target_id.clone()),
                selector: dom.selector.clone(),
            };
            continue;
        }
        if let ActionKind::TypeText {
            target: Some(ActionTarget::ElementId(id)),
            text,
        } = &step.action
            && let Some(br) = ctx.browser.as_ref()
            && let Some(dom) = br.elements.iter().find(|e| e.id == Some(*id))
        {
            step.action = ActionKind::BrowserType {
                endpoint_port: br.port,
                target_id: Some(br.target_id.clone()),
                selector: dom.selector.clone(),
                text: text.clone(),
            };
            continue;
        }
        // Rewrite literal "#<digits>" or "<digits>" emitted in browser_* selectors to the observed DOM selector.
        if let Some(br) = ctx.browser.as_ref() {
            let sel_slot = match &mut step.action {
                ActionKind::BrowserClick { selector, .. }
                | ActionKind::BrowserType { selector, .. }
                | ActionKind::BrowserExtract { selector, .. } => Some(selector),
                _ => None,
            };
            if let Some(sel) = sel_slot {
                let trimmed = sel.trim();
                let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
                if !digits.is_empty()
                    && digits.bytes().all(|b| b.is_ascii_digit())
                    && let Ok(id) = digits.parse::<usize>()
                    && let Some(dom) = br.elements.iter().find(|e| e.id == Some(id))
                {
                    *sel = dom.selector.clone();
                }
                continue;
            }
        }
        let target_slot = match &mut step.action {
            ActionKind::MoveMouse { target }
            | ActionKind::Click { target, .. }
            | ActionKind::DoubleClick { target }
            | ActionKind::Scroll {
                target: Some(target),
                ..
            }
            | ActionKind::MouseHold {
                target: Some(target),
                ..
            }
            | ActionKind::TypeText {
                target: Some(target),
                ..
            } => Some(target),
            _ => None,
        };
        if let Some(slot) = target_slot
            && let ActionTarget::ElementId(id) = *slot
            && let Some(resolved) = lookup_target(id)
        {
            *slot = resolved;
        }
    }
}

pub(crate) fn prompt_needs_desktop_capture(instruction: &str) -> bool {
    let lower = instruction.to_ascii_lowercase();
    lower.contains("desktop")
        || lower.contains("taskbar")
        || lower.contains("shortcut")
        || lower.contains("start button")
        || lower.contains("start menu")
        || lower.contains("recycle bin")
}

pub(crate) fn resolve_open_window_for_query<'a>(
    windows: &'a [WindowInfo],
    query: &str,
) -> Option<&'a WindowInfo> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return None;
    }
    let q_tokens: Vec<&str> = q
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    windows
        .iter()
        .filter(|w| !is_host_terminal_or_desktop(w) && !w.title.trim().is_empty())
        .filter_map(|w| {
            let title_l = w.title.to_ascii_lowercase();
            let proc_lower = w.process_name.as_deref().unwrap_or("").to_ascii_lowercase();
            let proc_stem = proc_lower.strip_suffix(".exe").unwrap_or(&proc_lower);
            let score = if proc_stem == q || title_l == q {
                100u32
            } else if !q_tokens.is_empty()
                && q_tokens
                    .iter()
                    .all(|qt| title_l.contains(qt) || proc_stem.contains(qt))
            {
                80
            } else {
                0
            };
            (score > 0).then_some((score, w))
        })
        .max_by_key(|(s, _)| *s)
        .map(|(_, w)| w)
}

fn chromium_user_data_dir(exe_path: &std::path::Path) -> Option<std::path::PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?;
    let local = std::path::PathBuf::from(local);
    let stem = exe_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let rel = match stem.as_str() {
        "chrome" => r"Google\Chrome\User Data",
        "msedge" => r"Microsoft\Edge\User Data",
        "brave" => r"BraveSoftware\Brave-Browser\User Data",
        "chromium" => r"Chromium\User Data",
        "vivaldi" => r"Vivaldi\User Data",
        "arc" => r"Arc\User Data",
        "thorium" => r"Thorium\User Data",
        _ => return None,
    };
    Some(local.join(rel))
}

#[derive(Debug, Clone)]
struct ChromiumProfileMeta {
    dir_name: String,
    display_name: String,
    gaia_name: String,
    user_name: String,
}

fn dir_sort_key(dir_name: &str) -> (u8, String) {
    if dir_name.eq_ignore_ascii_case("Default") {
        (0, String::new())
    } else {
        (1, dir_name.to_ascii_lowercase())
    }
}

/// Selects the matching Chromium profile directory from `Local State` JSON.
/// Uses `instruction` if it mentions a profile name/directory/email; otherwise selects
/// the first logged-in profile (`user_name` or `gaia_name` non-empty), then `Default`, then first.
pub fn select_chromium_profile_from_local_state(
    local_state_json: &str,
    instruction: Option<&str>,
) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(local_state_json).ok()?;
    let cache = parsed.pointer("/profile/info_cache")?.as_object()?;
    let mut profiles: Vec<ChromiumProfileMeta> = cache
        .iter()
        .filter_map(|(dir, info)| {
            if dir.trim().is_empty() || dir.eq_ignore_ascii_case("System Profile") {
                return None;
            }
            let obj = info.as_object()?;
            Some(ChromiumProfileMeta {
                dir_name: dir.clone(),
                display_name: obj
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                gaia_name: obj
                    .get("gaia_name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                user_name: obj
                    .get("user_name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
            })
        })
        .collect();
    if profiles.is_empty() {
        return None;
    }
    profiles.sort_by_key(|a| dir_sort_key(&a.dir_name));

    if let Some(hint) = instruction.map(|s| s.trim().to_ascii_lowercase())
        && !hint.is_empty()
    {
        // Prefer exact directory name (`Profile 1`, `Default`) or explicit profile/email/display match.
        if let Some(matched) = profiles.iter().find(|p| {
            let dir_l = p.dir_name.to_ascii_lowercase();
            let disp_l = p.display_name.to_ascii_lowercase();
            let gaia_l = p.gaia_name.to_ascii_lowercase();
            let user_l = p.user_name.to_ascii_lowercase();
            let mentions_dir = dir_l != "default" && hint.contains(&dir_l);
            let mentions_user = !user_l.is_empty() && hint.contains(&user_l);
            let mentions_gaia = gaia_l.len() >= 3 && hint.contains(&gaia_l);
            let mentions_disp =
                disp_l.len() >= 3 && hint.contains("profile") && hint.contains(&disp_l);
            let mentions_default = dir_l == "default"
                && (hint.contains("default profile") || hint.contains("profile default"));
            mentions_dir || mentions_user || mentions_gaia || mentions_disp || mentions_default
        }) {
            return Some(matched.dir_name.clone());
        }
    }

    profiles
        .iter()
        .find(|p| !p.user_name.is_empty() || !p.gaia_name.is_empty())
        .or_else(|| {
            profiles
                .iter()
                .find(|p| p.dir_name.eq_ignore_ascii_case("Default"))
        })
        .or_else(|| profiles.first())
        .map(|p| p.dir_name.clone())
}

/// Resolves the user's primary (or requested) logged-in Chromium profile directory name.
#[must_use]
pub fn resolve_chromium_profile_directory(
    exe_path: &std::path::Path,
    instruction: Option<&str>,
) -> Option<String> {
    let user_data = chromium_user_data_dir(exe_path)?;
    if let Ok(raw) = std::fs::read_to_string(user_data.join("Local State"))
        && let Some(chosen) = select_chromium_profile_from_local_state(&raw, instruction)
    {
        return Some(chosen);
    }
    if user_data.join("Default").join("Preferences").is_file() {
        return Some("Default".to_string());
    }
    let mut dirs: Vec<String> = std::fs::read_dir(&user_data)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            (name.starts_with("Profile ") && e.path().join("Preferences").is_file()).then_some(name)
        })
        .collect();
    dirs.sort_by_key(|d| dir_sort_key(d));
    dirs.into_iter().next()
}

pub(crate) fn build_browser_launch_args(
    exe_path: &std::path::Path,
    supports_cdp: bool,
    config: &AgentLoopConfig,
    url: Option<&str>,
    instruction: Option<&str>,
) -> Vec<String> {
    let mut args = Vec::new();
    // Chrome 136+ ignores `--remote-debugging-port` on the default User Data directory.
    // Use Seadive's persistent automation profile when CDP is enabled so DOM control works reliably.
    if supports_cdp {
        if let (Some(port), Some(profile_dir)) = (
            config.cdp_port.filter(|&p| p > 0),
            config.chrome_profile_dir.as_ref(),
        ) {
            args.push(format!("--remote-debugging-port={port}"));
            args.push(format!("--user-data-dir={}", profile_dir.display()));
            args.push("--no-first-run".to_string());
            args.push("--no-default-browser-check".to_string());
            args.push("--disable-session-crashed-bubble".to_string());
            args.push("--hide-crash-restore-bubble".to_string());
        } else if let Some(profile_dir) = resolve_chromium_profile_directory(exe_path, instruction)
        {
            args.push(format!("--profile-directory={profile_dir}"));
        }
    }
    if let Some(target_url) = url {
        args.push(target_url.to_string());
    }
    args
}

pub(crate) fn is_host_terminal_or_desktop(win: &WindowInfo) -> bool {
    let proc_match = win.process_name.as_deref().is_some_and(|p| {
        matches!(
            p.to_ascii_lowercase().as_str(),
            "windowsterminal.exe"
                | "openconsole.exe"
                | "conhost.exe"
                | "powershell.exe"
                | "pwsh.exe"
                | "cmd.exe"
        )
    });
    let class_match = matches!(
        win.class_name.as_str(),
        "Progman" | "WorkerW" | "CASCADIA_HOSTING_WINDOW_CLASS"
    );
    proc_match || class_match
}

fn rects_overlap(a: Rect, b: Rect) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

fn fetch_taskbar_items(uia: Option<UiaClient>) -> Vec<(String, Rect)> {
    let mut items = Vec::new();
    if let Some(tb_id) = find_taskbar_window()
        && let Ok(client) = uia.map_or_else(UiaClient::connect, Ok)
        && let Ok(nodes) = client.shallow_tree(tb_id, 8, 64)
    {
        for n in &nodes {
            let ct = n.element.control_type_name.to_ascii_lowercase();
            let raw_name = n.element.name.trim();
            if raw_name.is_empty() || !is_valid_rect(n.element.bounding_rect) || ct != "button" {
                continue;
            }
            let short_name = raw_name.lines().next().unwrap_or(raw_name).trim();
            if !short_name.is_empty() {
                items.push((short_name.to_string(), n.element.bounding_rect));
            }
        }
    }
    items
}

pub(crate) async fn build_desktop_icons_hint(
    obs: &DesktopObservation,
    instruction: &str,
    force_for_annotation: bool,
    cached_icons: &mut Option<Vec<DesktopIconInfo>>,
    cached_taskbar: &mut Option<Vec<(String, Rect)>>,
    uia: Option<UiaClient>,
) -> (Vec<String>, Vec<(String, Rect)>) {
    let lower = instruction.to_ascii_lowercase();
    let has_word = |needle: &str| {
        lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| tok == needle)
    };
    let asks_taskbar = has_word("taskbar")
        || lower.contains("start menu")
        || lower.contains("start button")
        || lower.contains("click start")
        || has_word("explorer")
        || has_word("tray");
    let asks_desktop_or_icon = force_for_annotation
        || asks_taskbar
        || has_word("desktop")
        || has_word("icon")
        || has_word("icons")
        || has_word("shortcut")
        || has_word("shortcuts")
        || (has_word("circle") && (has_word("screen") || has_word("where")))
        || lower.contains("point out");
    let target_is_desktop = obs
        .target_window
        .as_ref()
        .is_some_and(|w| matches!(w.class_name.as_str(), "Progman" | "WorkerW"));
    if !asks_desktop_or_icon && !target_is_desktop {
        return (Vec::new(), Vec::new());
    }

    let need_icons = cached_icons.is_none();
    let need_taskbar = asks_desktop_or_icon && cached_taskbar.is_none();
    match (need_icons, need_taskbar) {
        (true, true) => {
            let (icons_res, taskbar_res) = tokio::join!(
                tokio::task::spawn_blocking(enumerate_desktop_icons),
                tokio::task::spawn_blocking(move || fetch_taskbar_items(uia)),
            );
            *cached_icons = Some(icons_res.unwrap_or_default());
            *cached_taskbar = Some(taskbar_res.unwrap_or_default());
        }
        (true, false) => {
            *cached_icons = Some(
                tokio::task::spawn_blocking(enumerate_desktop_icons)
                    .await
                    .unwrap_or_default(),
            );
        }
        (false, true) => {
            *cached_taskbar = Some(
                tokio::task::spawn_blocking(move || fetch_taskbar_items(uia))
                    .await
                    .unwrap_or_default(),
            );
        }
        (false, false) => {}
    }

    let mut out = Vec::with_capacity(2);
    let mut raw_icons: Vec<(String, Rect)> = Vec::new();
    let icons = cached_icons.as_deref().unwrap_or(&[]);
    if !icons.is_empty() {
        let covering_win = obs.target_window.as_ref().filter(|w| {
            w.is_visible
                && !w.is_minimized
                && !matches!(w.class_name.as_str(), "Progman" | "WorkerW")
        });
        let mut parts = Vec::with_capacity(icons.len().min(20));
        let mut covered_any = false;
        for icon in icons.iter().take(20) {
            if let Some(fg) = covering_win
                && rects_overlap(icon.rect, fg.rect)
            {
                covered_any = true;
            }
            raw_icons.push((icon.name.clone(), icon.rect));
            parts.push(format!(
                "{} [{},{}..{},{}]",
                icon.name, icon.rect.left, icon.rect.top, icon.rect.right, icon.rect.bottom
            ));
        }
        let cover_note = if covered_any {
            covering_win.map_or_else(String::new, |fg| {
                format!(
                    " (currently covered by foreground `{}`; press [\"win\",\"d\"] + wait 450ms to uncover desktop before annotating)",
                    fg.title
                )
            })
        } else {
            String::new()
        };
        out.push(format!("desktop_icons{cover_note}: {}", parts.join("; ")));
    }

    if asks_desktop_or_icon {
        let tb_items = cached_taskbar.as_deref().unwrap_or(&[]);
        if !tb_items.is_empty() {
            let mut tb_parts = Vec::with_capacity(tb_items.len().min(16));
            for (short_name, r) in tb_items.iter().take(16) {
                raw_icons.push((short_name.clone(), *r));
                tb_parts.push(format!(
                    "{short_name} [{},{}..{},{}]",
                    r.left, r.top, r.right, r.bottom
                ));
            }
            out.push(format!("taskbar_items: {}", tb_parts.join("; ")));
        }
    }
    (out, raw_icons)
}

pub(crate) fn read_stdin_answer(prompt: &str) -> Result<String, String> {
    use std::io::Write;
    let mut stderr = std::io::stderr();
    let _ = write!(stderr, "{prompt}");
    let _ = stderr.flush();
    let mut line = String::new();
    match std::io::stdin().read_line(&mut line) {
        Ok(0) => Err("stdin closed before an answer was provided".to_string()),
        Ok(_) => Ok(line.trim().to_string()),
        Err(err) => Err(format!("failed reading answer from stdin: {err}")),
    }
}

/// Captures the live visible window titles and process names for workflow precondition checks.
#[must_use]
pub fn live_precondition_context(verify_filesystem_paths: bool) -> WorkflowPreconditionContext {
    let windows = enumerate_windows().unwrap_or_default();
    let mut visible_window_titles = Vec::with_capacity(windows.len());
    let mut running_processes = Vec::with_capacity(windows.len());
    for w in windows {
        if !w.title.trim().is_empty() {
            visible_window_titles.push(w.title);
        }
        if let Some(proc_name) = w.process_name
            && !running_processes
                .iter()
                .any(|p: &String| p.eq_ignore_ascii_case(&proc_name))
        {
            running_processes.push(proc_name);
        }
    }
    WorkflowPreconditionContext {
        visible_window_titles,
        running_processes,
        verify_filesystem_paths,
    }
}

/// Extracts explicit authorization records for modifying/consequential steps from an audit trail.
#[must_use]
pub fn extract_approval_records(audit: &[AuditEntry]) -> Vec<ApprovalRecord> {
    audit
        .iter()
        .filter(|entry| {
            matches!(
                entry.category,
                PermissionClass::Modifying | PermissionClass::Consequential
            )
        })
        .map(|entry| ApprovalRecord {
            action_id: entry.action_id,
            fingerprint: entry.fingerprint.clone(),
            decision: entry.authorization_result.clone(),
            reason: if entry.authorization_result == "denied" {
                Some(entry.outcome.clone())
            } else {
                None
            },
            decided_at_ms: entry.timestamp_ms,
        })
        .collect()
}

pub(crate) fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.len() <= max_chars || text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push_str("...");
    out
}

pub(crate) fn summarize_action_outcome(output: &ActionOutput) -> String {
    match output {
        ActionOutput::Text(text) => format!("ok (text, {} chars)", text.trim().chars().count()),
        ActionOutput::Entries(entries) => format!("ok (listed {} item(s))", entries.len()),
        ActionOutput::Process(res) => format!(
            "ok (exit={:?}, stdout={} chars)",
            res.exit_code,
            res.stdout.chars().count()
        ),
        ActionOutput::Launched(app) => format!("ok (pid={})", app.pid),
        ActionOutput::None | ActionOutput::Observed(_) | ActionOutput::Element(_) => {
            "ok".to_string()
        }
    }
}

pub(crate) fn summarize_outputs_for_planner(outputs: &[ActionOutput]) -> String {
    let mut parts = Vec::new();
    for out in outputs {
        match out {
            ActionOutput::Text(t) if !t.trim().is_empty() => {
                parts.push(truncate_chars(
                    &seadive_safety::redact_secrets(t.trim()),
                    600,
                ));
            }
            ActionOutput::Entries(entries) => {
                let preview: Vec<String> = entries
                    .iter()
                    .take(20)
                    .map(|e| {
                        let kind = if e.is_dir { "dir" } else { "file" };
                        format!(
                            "{} ({kind}, {} B)",
                            seadive_safety::redact_secrets(&e.path.display().to_string()),
                            e.byte_len
                        )
                    })
                    .collect();
                parts.push(format!(
                    "{} entry(s): [{}]",
                    entries.len(),
                    truncate_chars(&preview.join(", "), 600)
                ));
            }
            ActionOutput::Process(p) => {
                let code = p
                    .exit_code
                    .map_or_else(|| "unknown".to_string(), |c| c.to_string());
                let mut proc_parts = vec![format!("exit_code={code}")];
                if !p.stdout.trim().is_empty() {
                    proc_parts.push(format!(
                        "stdout: {}",
                        truncate_chars(&seadive_safety::redact_secrets(p.stdout.trim()), 400)
                    ));
                }
                if !p.stderr.trim().is_empty() {
                    proc_parts.push(format!(
                        "stderr: {}",
                        truncate_chars(&seadive_safety::redact_secrets(p.stderr.trim()), 300)
                    ));
                }
                parts.push(proc_parts.join(" | "));
            }
            ActionOutput::Observed(obs) => {
                let win_desc = obs.target_window.as_ref().map_or_else(
                    || "none".to_string(),
                    |w| {
                        format!(
                            "{} \"{}\" ({:?}) [{},{}..{},{}]",
                            w.id,
                            seadive_safety::redact_secrets(&w.title),
                            w.process_name.as_deref().unwrap_or(""),
                            w.rect.left,
                            w.rect.top,
                            w.rect.right,
                            w.rect.bottom
                        )
                    },
                );
                let elems: Vec<String> = obs
                    .tree
                    .iter()
                    .filter(|n| !n.element.name.trim().is_empty())
                    .take(12)
                    .map(|n| {
                        format!(
                            "{}({})[{},{}..{},{}]",
                            seadive_safety::redact_secrets(&n.element.name),
                            n.element.control_type_name,
                            n.element.bounding_rect.left,
                            n.element.bounding_rect.top,
                            n.element.bounding_rect.right,
                            n.element.bounding_rect.bottom
                        )
                    })
                    .collect();
                parts.push(truncate_chars(
                    &format!("observed window={win_desc} elements=[{}]", elems.join("; ")),
                    600,
                ));
            }
            _ => {}
        }
    }
    truncate_chars(&parts.join(" | "), 1200)
}

pub(crate) async fn run_with_cancel_deadline<F, T>(
    cancel: &CancelToken,
    timeout: Duration,
    fut: F,
) -> Result<T, AgentError>
where
    F: Future<Output = Result<T, AgentError>>,
{
    if cancel.is_cancelled() {
        return Err(AgentError::Runtime(RuntimeError::Cancelled));
    }
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(AgentError::Runtime(RuntimeError::Cancelled)),
        res = tokio::time::timeout(timeout, fut) => match res {
            Ok(inner) => inner,
            Err(_) => Err(AgentError::Runtime(RuntimeError::Timeout {
                timeout_ms: timeout.as_millis() as u64,
            })),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seadive_core::{ActionId, WindowId};

    fn window(id: isize, process: &str, title: &str, is_foreground: bool) -> WindowInfo {
        WindowInfo {
            id: WindowId(id),
            pid: 1,
            process_name: Some(process.to_string()),
            title: title.to_string(),
            class_name: "Chrome_WidgetWin_1".to_string(),
            rect: Rect::default(),
            client_rect: Rect::default(),
            dpi: 96,
            is_visible: true,
            is_minimized: false,
            is_foreground,
        }
    }

    fn step(id: u64, action: ActionKind) -> ActionStep {
        ActionStep {
            id: ActionId(id),
            action,
            timeout_ms: 1000,
            verification: VerificationSpec::None,
        }
    }

    #[test]
    fn classifies_close_shortcuts_and_rejects_other_chords() {
        let keys =
            |items: &[&str]| -> Vec<String> { items.iter().map(|k| (*k).to_string()).collect() };
        assert_eq!(
            classify_close_chord(&keys(&["alt", "f4"])),
            Some(CloseChord::WindowClose)
        );
        assert_eq!(
            classify_close_chord(&keys(&["CTRL", "W"])),
            Some(CloseChord::TabClose)
        );
        assert_eq!(
            classify_close_chord(&keys(&["ctrl", "shift", "w"])),
            Some(CloseChord::TabClose)
        );
        assert_eq!(
            classify_close_chord(&keys(&["control", "f4"])),
            Some(CloseChord::TabClose)
        );
        assert_eq!(classify_close_chord(&keys(&["ctrl", "ALT", "w"])), None);
        assert_eq!(classify_close_chord(&keys(&["alt", "tab"])), None);
        assert_eq!(classify_close_chord(&keys(&["ctrl", "t"])), None);
    }

    #[test]
    fn auto_attaches_window_and_tab_close_verifications() {
        let chrome = window(10, "chrome.exe", "Example - Chrome", true);
        let notepad = window(20, "notepad.exe", "Untitled - Notepad", false);
        let windows = vec![chrome.clone(), notepad.clone()];
        let browser = BrowserDomSnapshot {
            port: 9222,
            target_id: "tab-1".to_string(),
            title: "Example".to_string(),
            url: "https://example.com/".to_string(),
            page_state: None,
            elements: Vec::new(),
        };

        let mut tab_steps = vec![step(
            1,
            ActionKind::PressKey {
                keys: vec!["ctrl".to_string(), "w".to_string()],
            },
        )];
        auto_attach_close_verifications(&mut tab_steps, Some(&chrome), &windows, Some(&browser));
        assert_eq!(
            tab_steps[0].verification,
            VerificationSpec::BrowserTabClosed {
                endpoint_port: 9222,
                target_id: "tab-1".to_string(),
            }
        );

        let mut focused_window_steps = vec![
            step(
                1,
                ActionKind::FocusWindow {
                    window: WindowId(20),
                },
            ),
            step(
                2,
                ActionKind::PressKey {
                    keys: vec!["alt".to_string(), "f4".to_string()],
                },
            ),
        ];
        auto_attach_close_verifications(
            &mut focused_window_steps,
            Some(&chrome),
            &windows,
            Some(&browser),
        );
        assert_eq!(
            focused_window_steps[1].verification,
            VerificationSpec::WindowClosed {
                window: WindowId(20),
            }
        );

        // Unverified screen click on a close request still needs confirmation; unrelated clicks do not.
        let click_step = step(
            1,
            ActionKind::Click {
                target: ActionTarget::ScreenPoint(ScreenPoint { x: 10, y: 10 }),
                button: seadive_core::MouseButtonKind::Left,
            },
        );
        assert!(step_is_unverified_close_action(&click_step, true));
        assert!(!step_is_unverified_close_action(&click_step, false));
    }

    #[test]
    fn close_guard_blocks_wrong_app_protected_windows_and_second_single_close() {
        let notepad = window(10, "notepad.exe", "Untitled - Notepad", false);
        let chrome = window(20, "chrome.exe", "Google - Chrome", true);
        let terminal = window(30, "WindowsTerminal.exe", "PowerShell", true);
        let seadive = window(40, "seadive-gui.exe", "Seadive", true);

        let obs_with_both = DesktopObservation {
            active_window: Some(chrome.clone()),
            target_window: Some(chrome.clone()),
            windows: vec![chrome.clone(), notepad.clone()],
            focused_element: None,
            tree: Vec::new(),
            uia_error: None,
            capture: None,
            timestamp_ms: 0,
        };
        let guard = CloseGuard::new("Close notepad");
        let alt_f4 = vec![step(
            1,
            ActionKind::PressKey {
                keys: vec!["alt".to_string(), "f4".to_string()],
            },
        )];
        assert!(
            guard_close_plan(&alt_f4, &obs_with_both, None, "Close notepad", &guard).is_err(),
            "alt+f4 on chrome must be blocked when instruction names notepad"
        );

        let focused_notepad_close = vec![
            step(
                1,
                ActionKind::FocusWindow {
                    window: WindowId(10),
                },
            ),
            step(
                2,
                ActionKind::PressKey {
                    keys: vec!["alt".to_string(), "f4".to_string()],
                },
            ),
        ];
        assert!(
            guard_close_plan(
                &focused_notepad_close,
                &obs_with_both,
                None,
                "Close notepad",
                &guard
            )
            .is_ok()
        );

        // Protected host terminal / Seadive windows are blocked unless explicitly named.
        let obs_terminal = DesktopObservation {
            active_window: Some(terminal.clone()),
            target_window: Some(terminal),
            windows: vec![window(30, "WindowsTerminal.exe", "PowerShell", true)],
            focused_element: None,
            tree: Vec::new(),
            uia_error: None,
            capture: None,
            timestamp_ms: 0,
        };
        assert!(guard_close_plan(&alt_f4, &obs_terminal, None, "Close notepad", &guard).is_err());
        assert!(guard_close_plan(&alt_f4, &obs_terminal, None, "Close PowerShell", &guard).is_ok());

        let obs_seadive = DesktopObservation {
            active_window: Some(seadive.clone()),
            target_window: Some(seadive),
            windows: vec![window(40, "seadive-gui.exe", "Seadive", true)],
            focused_element: None,
            tree: Vec::new(),
            uia_error: None,
            capture: None,
            timestamp_ms: 0,
        };
        assert!(guard_close_plan(&alt_f4, &obs_seadive, None, "Close notepad", &guard).is_err());

        // After locking onto notepad.exe and closing it, stray alt+f4 on chrome.exe is blocked.
        let mut locked = CloseGuard::new("Close notepad");
        locked.record_step_target(&focused_notepad_close[1], Some(&notepad), true, 111);
        assert!(
            guard_close_plan(&alt_f4, &obs_with_both, None, "Close notepad", &locked).is_err(),
            "second close after verified close must be blocked"
        );
        let mut unverified_locked = CloseGuard::new("Close notepad");
        unverified_locked.record_step_target(&focused_notepad_close[1], Some(&notepad), false, 111);
        let obs_only_chrome = DesktopObservation {
            active_window: Some(chrome.clone()),
            target_window: Some(chrome),
            windows: vec![window(20, "chrome.exe", "Google - Chrome", true)],
            focused_element: None,
            tree: Vec::new(),
            uia_error: None,
            capture: None,
            timestamp_ms: 0,
        };
        assert!(
            guard_close_plan(
                &alt_f4,
                &obs_only_chrome,
                None,
                "Close notepad",
                &unverified_locked
            )
            .is_err(),
            "stray alt+f4 onto chrome after notepad close attempt must be blocked"
        );

        // Two close actions in one turn for a singular close request are blocked.
        let double_close = vec![
            step(
                1,
                ActionKind::PressKey {
                    keys: vec!["ctrl".to_string(), "w".to_string()],
                },
            ),
            step(
                2,
                ActionKind::PressKey {
                    keys: vec!["ctrl".to_string(), "w".to_string()],
                },
            ),
        ];
        assert!(
            guard_close_plan(
                &double_close,
                &obs_only_chrome,
                None,
                "Close the active tab",
                &CloseGuard::new("Close the active tab")
            )
            .is_err()
        );

        // Plural close of matching process is allowed.
        assert!(
            guard_close_plan(
                &double_close,
                &obs_only_chrome,
                None,
                "Close these two tabs",
                &CloseGuard::new("Close these two tabs")
            )
            .is_ok()
        );
    }

    #[test]
    fn chrome_profile_selector_prefers_requested_or_primary_logged_in_profile() {
        let state = r#"{
            "profile": {
                "info_cache": {
                    "Default": { "name": "Person 1", "user_name": "", "gaia_name": "" },
                    "Profile 1": { "name": "Personal", "user_name": "me@gmail.com", "gaia_name": "Alex" },
                    "Profile 2": { "name": "Work", "user_name": "work@corp.com", "gaia_name": "Alex Corp" }
                }
            }
        }"#;
        // No hint: skips logged-out Default and picks first logged-in profile (Profile 1).
        assert_eq!(
            select_chromium_profile_from_local_state(state, Some("open chrome")).as_deref(),
            Some("Profile 1")
        );
        // Explicit user profile request matches Work -> Profile 2.
        assert_eq!(
            select_chromium_profile_from_local_state(state, Some("open chrome with Work profile"))
                .as_deref(),
            Some("Profile 2")
        );
        // Explicit directory name matches directly.
        assert_eq!(
            select_chromium_profile_from_local_state(state, Some("open Profile 2 in Chrome"))
                .as_deref(),
            Some("Profile 2")
        );
        // Email match works too.
        assert_eq!(
            select_chromium_profile_from_local_state(state, Some("open chrome work@corp.com"))
                .as_deref(),
            Some("Profile 2")
        );
    }

    #[test]
    fn resolves_element_id_targets_to_som_uia_and_cdp_actions() {
        let win = window(42, "app.exe", "Demo App", true);
        let obs = DesktopObservation {
            active_window: Some(win.clone()),
            target_window: Some(win),
            windows: Vec::new(),
            focused_element: None,
            tree: vec![seadive_core::UiTreeNode {
                depth: 1,
                element: seadive_core::UiElementInfo {
                    runtime_id: vec![9, 8],
                    name: "OK".to_string(),
                    automation_id: "okBtn".to_string(),
                    class_name: "Button".to_string(),
                    control_type: 50000,
                    control_type_name: "Button".to_string(),
                    bounding_rect: Rect {
                        left: 10,
                        top: 20,
                        right: 60,
                        bottom: 44,
                    },
                    is_enabled: true,
                    is_offscreen: false,
                    has_keyboard_focus: false,
                    pid: 1,
                    ..Default::default()
                },
            }],
            uia_error: None,
            capture: None,
            timestamp_ms: 0,
        };
        let mut ctx = seadive_intelligence::build_compact_context("demo", &obs, &[], 8, None);
        ctx.som_marks.push(CompactSomMark {
            id: 1,
            source: "icon".to_string(),
            label: "Gear".to_string(),
            rect: Rect {
                left: 100,
                top: 100,
                right: 120,
                bottom: 120,
            },
            center: ScreenPoint { x: 110, y: 110 },
        });
        ctx.browser = Some(seadive_intelligence::CompactBrowserContext {
            port: 9222,
            target_id: "tab-9".to_string(),
            title: "Web".to_string(),
            url: "https://example.com".to_string(),
            page_state: None,
            elements: vec![seadive_intelligence::CompactBrowserElement {
                id: None,
                selector: "#search".to_string(),
                tag: "input".to_string(),
                role: "textbox".to_string(),
                label: "Search".to_string(),
                text: String::new(),
                input_type: "text".to_string(),
            }],
        });
        seadive_intelligence::assign_unified_element_ids(&mut ctx);

        let mut steps = vec![
            step(
                1,
                ActionKind::Click {
                    target: ActionTarget::ElementId(1),
                    button: seadive_core::MouseButtonKind::Left,
                },
            ),
            step(
                2,
                ActionKind::Click {
                    target: ActionTarget::ElementId(2),
                    button: seadive_core::MouseButtonKind::Left,
                },
            ),
            step(
                3,
                ActionKind::TypeText {
                    target: Some(ActionTarget::ElementId(3)),
                    text: "rust".to_string(),
                },
            ),
        ];
        resolve_element_id_targets(&mut steps, &ctx, &obs);

        assert!(matches!(
            steps[0].action,
            ActionKind::Click {
                target: ActionTarget::ScreenPoint(ScreenPoint { x: 110, y: 110 }),
                ..
            }
        ));
        assert!(matches!(
            &steps[1].action,
            ActionKind::Click {
                target: ActionTarget::UiaElement(u),
                ..
            } if u.runtime_id == [9, 8]
        ));
        assert!(matches!(
            &steps[2].action,
            ActionKind::BrowserType { endpoint_port: 9222, selector, text, .. }
                if selector == "#search" && text == "rust"
        ));

        // Literal "#<digits>" or "<digits>" emitted in browser_* selector resolves to real DOM selector.
        let mut browser_steps = vec![
            step(
                4,
                ActionKind::BrowserClick {
                    endpoint_port: 9222,
                    target_id: None,
                    selector: "#3".to_string(),
                },
            ),
            step(
                5,
                ActionKind::BrowserType {
                    endpoint_port: 9222,
                    target_id: None,
                    selector: "3".to_string(),
                    text: "hi".to_string(),
                },
            ),
            step(
                6,
                ActionKind::BrowserExtract {
                    endpoint_port: 9222,
                    target_id: None,
                    selector: "#3".to_string(),
                },
            ),
        ];
        resolve_element_id_targets(&mut browser_steps, &ctx, &obs);
        for s in &browser_steps {
            match &s.action {
                ActionKind::BrowserClick { selector, .. }
                | ActionKind::BrowserType { selector, .. }
                | ActionKind::BrowserExtract { selector, .. } => assert_eq!(selector, "#search"),
                other => panic!("unexpected rewritten action: {other:?}"),
            }
        }
    }
}
