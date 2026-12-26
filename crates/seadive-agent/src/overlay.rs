use std::time::Duration;

use crate::error::AgentError;
use seadive_browser::locate_active_browser_element_screen_rect;
use seadive_core::{
    ActionKind, ActionStep, ActionTarget, AnnotationColor, AnnotationMode, AnnotationShape,
    MouseButtonKind, OverlayAnchor, Rect, ScreenAnnotation, TaskState,
};
use seadive_intelligence::CompactContext;
use seadive_perception::DesktopObservation;
use seadive_runtime::CancelToken;
use seadive_safety::AuditEntry;
use seadive_windows::{
    HighlightShape, OverlayAction, OverlayActions, OverlayArrow, OverlayCue, OverlayHandle,
    OverlayIntent, OverlayRenderReport, OverlaySceneCommand, OverlayTarget,
    enable_per_monitor_v2_dpi, inspect_window,
};

/// Read-only per-stage observation timings reported by [`LoopObserver`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ObserveStageTimings {
    pub total_observe_ms: u64,
    pub capture_ms: u64,
    pub capture_backend: String,
    pub dirty_rects_count: usize,
    pub dirty_crop_used: bool,
    pub frame_unchanged_skipped: bool,
    pub uia_ms: u64,
    pub uia_nodes_count: usize,
    pub cdp_ms: u64,
    pub cdp_nodes_count: usize,
    pub ocr_ms: u64,
    pub icon_detect_ms: u64,
    pub som_ms: u64,
    pub encode_ms: u64,
}

/// Read-only per-step execution & verification timing emitted after a turn executes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepExecTelemetry {
    pub step_index: usize,
    pub verb: String,
    pub backend: String,
    pub actuation_ms: u64,
    pub verify_ms: u64,
    pub succeeded: bool,
    pub batch_size: usize,
    pub batch_aborted: bool,
}

/// Progress event emitted during [`Orchestrator::execute_interactive_task_with_sink`].
#[derive(Debug, Clone)]
pub enum AgentEvent {
    Observing {
        turn: usize,
    },
    Observed {
        turn: usize,
        window_title: Option<String>,
        browser_url: Option<String>,
        has_screenshot: bool,
    },
    Planning {
        turn: usize,
    },
    Planned {
        turn: usize,
        done: bool,
        summary: String,
        display_text: Option<String>,
        step_count: usize,
        model_latency_ms: u64,
    },
    TurnExecuted {
        turn: usize,
        final_state: TaskState,
        audit: Vec<AuditEntry>,
        error: Option<String>,
    },
    Steered {
        note: String,
    },
    Retrying {
        turn: usize,
        reason: String,
    },
    Question {
        text: String,
    },
    OverlayUpdated {
        active: bool,
    },
    TurnTelemetry {
        turn: usize,
        observe_ms: u64,
        som_ms: u64,
        encode_ms: u64,
        usage: seadive_intelligence::TurnUsage,
    },
    FastPathTriggered {
        kind: String,
    },
    ObserveBreakdown {
        turn: usize,
        timings: ObserveStageTimings,
    },
    StepTelemetry {
        turn: usize,
        steps: Vec<StepExecTelemetry>,
    },
}

const fn annotation_intent(color: AnnotationColor) -> OverlayIntent {
    match color {
        AnnotationColor::Cyan => OverlayIntent::GuideInstruction,
        AnnotationColor::Amber => OverlayIntent::UserQuestion,
        AnnotationColor::Green => OverlayIntent::Completed,
        AnnotationColor::Red => OverlayIntent::Warning,
    }
}

fn build_overlay_cue_from_annotation(
    title: Option<&str>,
    message: Option<&str>,
    annotations: &[ScreenAnnotation],
) -> OverlayCue {
    let mut targets = Vec::new();
    let mut arrows = Vec::new();
    let mut primary_intent = None;

    for item in annotations {
        let intent = annotation_intent(item.color);
        if primary_intent.is_none() {
            primary_intent = Some(intent);
        }
        match item.shape {
            AnnotationShape::Box => {
                if let Some(rect) = item.resolved_rect() {
                    targets.push(OverlayTarget {
                        rect,
                        shape: HighlightShape::RoundedBox,
                        intent,
                        step_number: item.step,
                        label: item.label.clone(),
                    });
                }
            }
            AnnotationShape::Circle => {
                if let Some(rect) = item.resolved_rect() {
                    targets.push(OverlayTarget {
                        rect,
                        shape: HighlightShape::Circle,
                        intent,
                        step_number: item.step,
                        label: item.label.clone(),
                    });
                }
            }
            AnnotationShape::Text => {
                if let Some(rect) = item.resolved_rect() {
                    targets.push(OverlayTarget {
                        rect,
                        shape: HighlightShape::Text,
                        intent,
                        step_number: item.step,
                        label: item.label.clone(),
                    });
                }
            }
            AnnotationShape::Arrow => {
                if let (Some(from), Some(to)) = (item.from, item.to) {
                    arrows.push(OverlayArrow {
                        from,
                        to,
                        intent,
                        label: item.label.clone(),
                    });
                }
            }
            _ => {
                if let Some(rect) = item.resolved_rect() {
                    targets.push(OverlayTarget {
                        rect,
                        shape: HighlightShape::RoundedBox,
                        intent,
                        step_number: item.step,
                        label: item.label.clone(),
                    });
                }
            }
        }
    }

    let title_str = title.unwrap_or("").trim().to_string();
    let message_str = message.unwrap_or("").trim().to_string();
    let has_card = !title_str.is_empty() || !message_str.is_empty();
    OverlayCue {
        title: title_str,
        message: message_str.clone(),
        hint: has_card.then(|| "Overlay active · [Ctrl+Alt+X] or button to turn off".to_string()),
        intent: primary_intent.unwrap_or(OverlayIntent::GuideInstruction),
        step_progress: None,
        targets,
        arrows,
        animate_typing: !message_str.is_empty(),
        centered: false,
        actions: OverlayActions::Dismiss,
    }
}

pub(crate) fn apply_annotate_steps_to_overlay(
    steps: &[ActionStep],
    overlay: Option<&dyn UiOverlaySink>,
    clear_on_drop: &mut bool,
    emit: &dyn Fn(AgentEvent),
) -> Option<OverlayRenderReport> {
    let mut last_report: Option<OverlayRenderReport> = None;
    for step in steps {
        if let ActionKind::AnnotateScreen {
            title,
            message,
            annotations,
            clear,
            mode,
            layer,
            ids,
            ttl_ms,
            anchor,
            spotlight,
            ..
        } = &step.action
        {
            let has_text = title.as_deref().is_some_and(|t| !t.trim().is_empty())
                || message.as_deref().is_some_and(|m| !m.trim().is_empty());
            let is_full_clear = *clear
                && annotations.is_empty()
                && !has_text
                && spotlight.is_none()
                && ids.is_empty()
                && layer
                    .as_deref()
                    .is_none_or(|l| l.trim().is_empty() || l.trim() == "default");
            if is_full_clear {
                if let Some(ui) = overlay {
                    ui.clear();
                }
                *clear_on_drop = true;
                emit(AgentEvent::OverlayUpdated { active: false });
            } else {
                let cue = has_text.then(|| {
                    build_overlay_cue_from_annotation(
                        title.as_deref(),
                        message.as_deref(),
                        annotations,
                    )
                });
                let anchor_origin_rect = match anchor {
                    OverlayAnchor::Window { window } => {
                        inspect_window(*window).ok().map(|w| w.rect)
                    }
                    OverlayAnchor::Screen => None,
                };
                let cmd = OverlaySceneCommand {
                    mode: *mode,
                    layer: layer.clone().unwrap_or_else(|| "default".to_string()),
                    ids: ids.clone(),
                    items: annotations.clone(),
                    clear: *clear,
                    anchor: *anchor,
                    anchor_origin_rect,
                    spotlight: spotlight.clone(),
                    ttl_ms: *ttl_ms,
                };
                if let Some(ui) = overlay {
                    if let Some(rep) = ui.apply_scene(cmd, cue.clone()) {
                        let active = rep.item_count > 0 || rep.has_spotlight || cue.is_some();
                        *clear_on_drop = !active;
                        emit(AgentEvent::OverlayUpdated { active });
                        last_report = Some(rep);
                    } else {
                        // Fallback for mock/passive `UiOverlaySink` implementations that only implement `show`.
                        let fallback_cue = cue.unwrap_or_else(|| {
                            build_overlay_cue_from_annotation(
                                title.as_deref(),
                                message.as_deref(),
                                annotations,
                            )
                        });
                        if matches!(mode, AnnotationMode::Remove) && annotations.is_empty() {
                            ui.clear();
                            *clear_on_drop = true;
                            emit(AgentEvent::OverlayUpdated { active: false });
                        } else {
                            ui.show(fallback_cue);
                            *clear_on_drop = false;
                            emit(AgentEvent::OverlayUpdated { active: true });
                        }
                    }
                }
            }
        }
    }
    last_report
}

pub(crate) fn is_valid_rect(r: Rect) -> bool {
    r.right > r.left && r.bottom > r.top
}

fn point_to_target_rect(x: i32, y: i32) -> Rect {
    Rect {
        left: x.saturating_sub(22),
        top: y.saturating_sub(22),
        right: x.saturating_add(22),
        bottom: y.saturating_add(22),
    }
}

fn find_window_rect(observation: &DesktopObservation, id: seadive_core::WindowId) -> Option<Rect> {
    observation
        .target_window
        .iter()
        .chain(observation.active_window.iter())
        .chain(observation.windows.iter())
        .find(|w| w.id == id && !w.is_minimized && is_valid_rect(w.rect))
        .map(|w| w.rect)
}

fn resolve_uia_rect(
    observation: &DesktopObservation,
    ctx: &CompactContext,
    ui_ref: &seadive_core::UiTargetRef,
) -> Option<Rect> {
    if let Some(node) =
        observation.tree.iter().find(|n| {
            (!ui_ref.runtime_id.is_empty() && n.element.runtime_id == ui_ref.runtime_id)
                || ui_ref
                    .fallback_query
                    .automation_id
                    .as_deref()
                    .is_some_and(|aid| !aid.is_empty() && n.element.automation_id == aid)
                || ui_ref.fallback_query.name.as_deref().is_some_and(|name| {
                    !name.is_empty() && n.element.name.eq_ignore_ascii_case(name)
                })
        })
        && is_valid_rect(node.element.bounding_rect)
    {
        return Some(node.element.bounding_rect);
    }

    if let Some(el) = ctx.elements.iter().find(|el| {
        ui_ref
            .fallback_query
            .automation_id
            .as_deref()
            .is_some_and(|aid| !aid.is_empty() && el.automation_id == aid)
            || ui_ref
                .fallback_query
                .name
                .as_deref()
                .is_some_and(|name| !name.is_empty() && el.name.eq_ignore_ascii_case(name))
    }) && is_valid_rect(el.rect)
    {
        return Some(el.rect);
    }

    let wanted = ui_ref
        .fallback_query
        .name
        .as_deref()
        .or(ui_ref.fallback_query.automation_id.as_deref())?
        .trim();
    if wanted.is_empty() {
        return None;
    }
    let wanted_lower = wanted.to_ascii_lowercase();
    ctx.som_marks
        .iter()
        .find(|m| m.label.to_ascii_lowercase().contains(&wanted_lower) && is_valid_rect(m.rect))
        .map(|m| m.rect)
}

pub(crate) async fn resolve_guide_target_rect(
    action: &ActionKind,
    observation: &DesktopObservation,
    ctx: &CompactContext,
    cdp_port: Option<u16>,
    cancel: &CancelToken,
) -> Option<Rect> {
    match action {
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
        } => match target {
            ActionTarget::ScreenPoint(pt) => Some(point_to_target_rect(pt.x, pt.y)),
            ActionTarget::WindowPoint(pt) => find_window_rect(observation, pt.window).map(|w| {
                point_to_target_rect(w.left.saturating_add(pt.x), w.top.saturating_add(pt.y))
            }),
            ActionTarget::WindowHandle(id) => find_window_rect(observation, *id),
            ActionTarget::UiaElement(ui_ref) => resolve_uia_rect(observation, ctx, ui_ref),
            ActionTarget::BrowserDom { selector, .. } => {
                if let Some(port) = cdp_port
                    && port > 0
                {
                    locate_active_browser_element_screen_rect(
                        port,
                        selector,
                        Duration::from_millis(900),
                        cancel,
                    )
                    .await
                    .ok()
                    .filter(|r| is_valid_rect(*r))
                } else {
                    None
                }
            }
            ActionTarget::ElementId(id) => ctx
                .som_marks
                .iter()
                .find(|m| m.id == *id && is_valid_rect(m.rect))
                .map(|m| m.rect)
                .or_else(|| {
                    ctx.elements
                        .iter()
                        .find(|e| e.id == Some(*id) && is_valid_rect(e.rect))
                        .map(|e| e.rect)
                }),
        },
        ActionKind::InvokeControl { target }
        | ActionKind::SetControlValue { target, .. }
        | ActionKind::SelectControlItem { target } => resolve_uia_rect(observation, ctx, target),
        ActionKind::Drag { points, .. } if !points.is_empty() => {
            let (mut min_x, mut min_y, mut max_x, mut max_y) =
                (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            for pt in points {
                min_x = min_x.min(pt.x);
                min_y = min_y.min(pt.y);
                max_x = max_x.max(pt.x);
                max_y = max_y.max(pt.y);
            }
            Some(Rect {
                left: min_x.saturating_sub(8),
                top: min_y.saturating_sub(8),
                right: max_x.saturating_add(8),
                bottom: max_y.saturating_add(8),
            })
        }
        ActionKind::DrawCanvas { canvas_rect, .. } if is_valid_rect(*canvas_rect) => {
            Some(*canvas_rect)
        }
        ActionKind::FocusWindow { window } => find_window_rect(observation, *window),
        ActionKind::BrowserClick {
            endpoint_port,
            selector,
            ..
        }
        | ActionKind::BrowserType {
            endpoint_port,
            selector,
            ..
        } => {
            if let Ok(rect) = locate_active_browser_element_screen_rect(
                *endpoint_port,
                selector,
                Duration::from_millis(900),
                cancel,
            )
            .await
                && is_valid_rect(rect)
            {
                return Some(rect);
            }
            let sel_lower = selector.to_ascii_lowercase();
            ctx.som_marks
                .iter()
                .find(|m| {
                    m.label.to_ascii_lowercase().contains(&sel_lower) && is_valid_rect(m.rect)
                })
                .map(|m| m.rect)
        }
        _ => None,
    }
}

pub(crate) fn is_guide_advance_command(input: &str) -> bool {
    matches!(
        input.trim().to_ascii_lowercase().as_str(),
        "next"
            | "done"
            | "continue"
            | "skip"
            | "ok"
            | "okay"
            | "got it"
            | "advance"
            | "yes"
            | "step done"
    )
}

pub(crate) fn guide_step_message(plan_summary: &str, step: &ActionStep) -> String {
    let truncate = |s: &str, max: usize| -> String {
        if s.chars().count() <= max {
            s.to_string()
        } else {
            let cut: String = s.chars().take(max.saturating_sub(3)).collect();
            format!("{cut}...")
        }
    };
    let text = match &step.action {
        ActionKind::MoveMouse { target } => {
            format!("Move pointer to ({}) — {plan_summary}", target.summary())
        }
        ActionKind::Click { button, target } => {
            let verb = match button {
                MouseButtonKind::Right => "Right-click",
                MouseButtonKind::Middle => "Middle-click",
                MouseButtonKind::Left => "Click",
            };
            format!(
                "{verb} highlighted target ({}) — {plan_summary}",
                target.summary()
            )
        }
        ActionKind::DoubleClick { target } => {
            format!(
                "Double-click highlighted target ({}) — {plan_summary}",
                target.summary()
            )
        }
        ActionKind::Drag { points, .. } => match (points.first(), points.last()) {
            (Some(a), Some(b)) => format!(
                "Drag across highlighted area ({},{}) -> ({},{}) — {plan_summary}",
                a.x, a.y, b.x, b.y
            ),
            _ => format!("Drag along path — {plan_summary}"),
        },
        ActionKind::Scroll {
            delta_x, delta_y, ..
        } => format!("Scroll (dx={delta_x}, dy={delta_y}) — {plan_summary}"),
        ActionKind::MouseHold { button, down, .. } => {
            let verb = if *down { "Hold" } else { "Release" };
            format!("{verb} {button:?} mouse button — {plan_summary}")
        }
        ActionKind::TypeText { text, .. } => {
            let safe = seadive_safety::redact_secrets(text);
            format!("Type \"{}\" — {plan_summary}", truncate(&safe, 48))
        }
        ActionKind::PressKey { keys } => {
            format!("Press {} — {plan_summary}", keys.join(" + "))
        }
        ActionKind::KeyHold { keys, down } => {
            let verb = if *down { "Hold" } else { "Release" };
            format!("{verb} {} — {plan_summary}", keys.join(" + "))
        }
        ActionKind::BrowserClick { selector, .. } => {
            format!(
                "Click browser element `{}` — {plan_summary}",
                truncate(selector, 48)
            )
        }
        ActionKind::BrowserType { selector, text, .. } => {
            let safe = seadive_safety::redact_secrets(text);
            format!(
                "Type \"{}\" into `{}` — {plan_summary}",
                truncate(&safe, 40),
                truncate(selector, 40)
            )
        }
        ActionKind::InvokeControl { target } => {
            let label = target.fallback_query.name.as_deref().unwrap_or("control");
            format!("Click \"{label}\" — {plan_summary}")
        }
        ActionKind::SetControlValue { target, value } => {
            let label = target.fallback_query.name.as_deref().unwrap_or("field");
            let safe = seadive_safety::redact_secrets(value);
            format!(
                "Enter \"{}\" in \"{label}\" — {plan_summary}",
                truncate(&safe, 40)
            )
        }
        _ => format!("{plan_summary} ({})", step.action.target_summary()),
    };
    truncate(&text, 260)
}

/// Real-time receiver for [`AgentEvent`] notifications.
pub trait AgentEventSink: Send + Sync {
    fn on_event(&self, event: AgentEvent);
}

/// Presenter displaying on-screen Guide instructions and clarifying questions (`#![forbid(unsafe_code)]`).
pub trait UiOverlaySink: Send + Sync {
    fn show(&self, cue: OverlayCue);
    fn clear(&self);

    /// Applies a rich retained scene graph command (paths, cards, SVGs, spotlight, anchor, TTL).
    /// Returns `None` for mock sinks that only handle [`Self::show`].
    fn apply_scene(
        &self,
        _cmd: OverlaySceneCommand,
        _card_cue: Option<OverlayCue>,
    ) -> Option<OverlayRenderReport> {
        None
    }

    /// Toggles temporary capture visibility for **annotation/drawing/spotlight** surfaces only.
    /// Notch, controls strip, provenance badge, and Y/N or question overlays stay permanently masked.
    fn set_capture_visible(&self, _visible: bool) {}

    /// Tight virtual-desktop bounds across drawn annotation items (used for token-saving ROI verify crops).
    fn verification_bounds(&self) -> Option<Rect> {
        None
    }

    /// Returns the most recent local CPU render report (`None` for mock sinks).
    fn last_render_report(&self) -> Option<OverlayRenderReport> {
        None
    }
}

/// Live Win32 Direct2D click-through overlay adapter backing [`UiOverlaySink`].
#[derive(Debug)]
pub struct WindowsUiOverlaySink {
    handle: OverlayHandle,
}

impl WindowsUiOverlaySink {
    /// Spawns a live overlay window on its own Win32 thread.
    pub fn spawn() -> Result<Self, AgentError> {
        enable_per_monitor_v2_dpi();
        Ok(Self {
            handle: OverlayHandle::spawn()?,
        })
    }

    /// Spawns a live overlay window forwarding clickable button & hotkey actions to `on_action`.
    pub fn spawn_with_actions(
        on_action: impl Fn(OverlayAction) + Send + 'static,
    ) -> Result<Self, AgentError> {
        enable_per_monitor_v2_dpi();
        Ok(Self {
            handle: OverlayHandle::spawn_with_actions(on_action)?,
        })
    }
}

impl UiOverlaySink for WindowsUiOverlaySink {
    fn show(&self, cue: OverlayCue) {
        if let Err(err) = self.handle.show(cue) {
            tracing::warn!("overlay show failed: {err}");
        }
    }

    fn clear(&self) {
        if let Err(err) = self.handle.clear() {
            tracing::warn!("overlay clear failed: {err}");
        }
    }

    fn apply_scene(
        &self,
        cmd: OverlaySceneCommand,
        card_cue: Option<OverlayCue>,
    ) -> Option<OverlayRenderReport> {
        match self.handle.apply_scene(cmd, card_cue) {
            Ok(rep) => Some(rep),
            Err(err) => {
                tracing::warn!("overlay apply_scene failed: {err}");
                None
            }
        }
    }

    fn set_capture_visible(&self, visible: bool) {
        if let Err(err) = self.handle.set_capture_visible(visible) {
            tracing::warn!("overlay set_capture_visible({visible}) failed: {err}");
        }
    }

    fn verification_bounds(&self) -> Option<Rect> {
        self.handle.verification_bounds()
    }

    fn last_render_report(&self) -> Option<OverlayRenderReport> {
        Some(self.handle.last_render_report())
    }
}

/// Defers spawning the Direct2D/DirectWrite overlay window thread until the first `show()` cue,
/// keeping fast app launches and CLI actions free of overlay initialization latency.
#[derive(Default)]
pub struct LazyWindowsUiOverlaySink {
    inner: std::sync::Mutex<Option<WindowsUiOverlaySink>>,
    on_action: Option<std::sync::Arc<dyn Fn(OverlayAction) + Send + Sync>>,
}

impl std::fmt::Debug for LazyWindowsUiOverlaySink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LazyWindowsUiOverlaySink")
            .finish_non_exhaustive()
    }
}

impl LazyWindowsUiOverlaySink {
    /// Creates an uninitialized lazy overlay handle (zero threads, zero COM/D2D allocations).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            inner: std::sync::Mutex::new(None),
            on_action: None,
        }
    }

    /// Creates a lazy overlay handle that forwards button clicks & global hotkeys to `on_action`.
    #[must_use]
    pub fn with_actions(on_action: impl Fn(OverlayAction) + Send + Sync + 'static) -> Self {
        Self {
            inner: std::sync::Mutex::new(None),
            on_action: Some(std::sync::Arc::new(on_action)),
        }
    }
}

impl UiOverlaySink for LazyWindowsUiOverlaySink {
    fn show(&self, cue: OverlayCue) {
        let Ok(mut guard) = self.inner.lock() else {
            return;
        };
        if guard.is_none() {
            *guard = match &self.on_action {
                Some(cb) => {
                    let cb = std::sync::Arc::clone(cb);
                    WindowsUiOverlaySink::spawn_with_actions(move |act| cb(act)).ok()
                }
                None => WindowsUiOverlaySink::spawn().ok(),
            };
        }
        if let Some(sink) = guard.as_ref() {
            sink.show(cue);
        }
    }

    fn clear(&self) {
        let Ok(guard) = self.inner.lock() else {
            return;
        };
        if let Some(sink) = guard.as_ref() {
            sink.clear();
        }
    }

    fn apply_scene(
        &self,
        cmd: OverlaySceneCommand,
        card_cue: Option<OverlayCue>,
    ) -> Option<OverlayRenderReport> {
        let Ok(mut guard) = self.inner.lock() else {
            return None;
        };
        if guard.is_none() {
            *guard = match &self.on_action {
                Some(cb) => {
                    let cb = std::sync::Arc::clone(cb);
                    WindowsUiOverlaySink::spawn_with_actions(move |act| cb(act)).ok()
                }
                None => WindowsUiOverlaySink::spawn().ok(),
            };
        }
        guard.as_ref().and_then(|s| s.apply_scene(cmd, card_cue))
    }

    fn set_capture_visible(&self, visible: bool) {
        if let Ok(guard) = self.inner.lock()
            && let Some(sink) = guard.as_ref()
        {
            sink.set_capture_visible(visible);
        }
    }

    fn verification_bounds(&self) -> Option<Rect> {
        let guard = self.inner.lock().ok()?;
        guard.as_ref()?.verification_bounds()
    }

    fn last_render_report(&self) -> Option<OverlayRenderReport> {
        let guard = self.inner.lock().ok()?;
        guard.as_ref()?.last_render_report()
    }
}
