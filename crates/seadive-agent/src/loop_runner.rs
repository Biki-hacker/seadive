use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::error::AgentError;
use crate::executor::ActionExecutor;
use crate::helpers::*;
use crate::observer::{
    LoopObserver, default_chrome_profile_dir, enrich_context_with_som_shared_timed,
    to_compact_browser,
};
use crate::overlay::{
    AgentEvent, AgentEventSink, StepExecTelemetry, UiOverlaySink, apply_annotate_steps_to_overlay,
    guide_step_message, is_guide_advance_command, resolve_guide_target_rect,
};
use seadive_core::{
    ActionId, ActionKind, ActionStep, ActionTarget, FailureClass, MouseButtonKind, Rect,
    ScreenPoint, TaskId, TaskState, VerificationSpec,
};
use seadive_intelligence::{
    AnnotationStyle, CompactSomMark, ElementAnchorState, FastPathIntent, IconDetectSession,
    IntelligenceError, IntelligenceProvider, ObservationPlan, PreResolvedApp, PreResolvedBrowser,
    SteeringCommand, UiSection, WindowControlKind, analyze_prompt,
    build_compact_context_with_analysis, compute_icon_dhash, compute_ink_change_summary,
    downscale_frame_for_vlm, ground_prompt, paint_som_marks_scaled_in_place,
    paint_vision_telemetry_grid_scaled_in_place, parse_steering_command,
    verify_strokes_against_pixels,
};
use seadive_memory::MemoryStore;
use seadive_perception::compute_frame_diff_bbox;
use seadive_runtime::{CancelToken, RuntimeError, TaskControl};
use seadive_safety::{ApprovalHandler, AuditEntry};
use seadive_windows::{
    DesktopIconInfo, OverlayActions, OverlayCue, OverlayIntent, OverlayTarget,
    choose_highlight_shape, close_window, cursor_position, enumerate_windows, focus_window,
    is_uri_scheme_registered, match_installed_start_app, poll_left_click_inside_rect,
    resolve_app_path_registry, resolve_browser_executable, resolve_direct_start_app_executable,
    validate_window,
};

fn action_verb_label(action: &ActionKind) -> &'static str {
    match action {
        ActionKind::MoveMouse { .. } => "move_mouse",
        ActionKind::Click { .. } => "click",
        ActionKind::DoubleClick { .. } => "double_click",
        ActionKind::Drag { .. } => "drag",
        ActionKind::DrawCanvas { .. } => "draw_canvas",
        ActionKind::Scroll { .. } => "scroll",
        ActionKind::MouseHold { .. } => "mouse_hold",
        ActionKind::TypeText { .. } => "type_text",
        ActionKind::PressKey { .. } => "press_key",
        ActionKind::KeyHold { .. } => "key_hold",
        ActionKind::FocusWindow { .. } => "focus_window",
        ActionKind::InvokeControl { .. } => "invoke_control",
        ActionKind::SetControlValue { .. } => "set_control_value",
        ActionKind::SelectControlItem { .. } => "select_control_item",
        ActionKind::Observe { .. } => "observe",
        ActionKind::LookAtRegion { .. } => "look_at_region",
        ActionKind::Wait { .. } => "wait",
        ActionKind::LaunchApp { .. } => "launch_app",
        ActionKind::FsList { .. } => "fs_list",
        ActionKind::FsRead { .. } => "fs_read",
        ActionKind::FsWrite { .. } => "fs_write",
        ActionKind::FsDelete { .. } => "fs_delete",
        ActionKind::FsMove { .. } => "fs_move",
        ActionKind::FsCopy { .. } => "fs_copy",
        ActionKind::EditFile { .. } => "edit_file",
        ActionKind::ClipboardRead => "clipboard_read",
        ActionKind::ClipboardWrite { .. } => "clipboard_write",
        ActionKind::WindowArrange { .. } => "window_arrange",
        ActionKind::RunProcess { .. } => "run_process",
        ActionKind::BrowserNavigate { .. } => "browser_navigate",
        ActionKind::BrowserExtract { .. } => "browser_extract",
        ActionKind::BrowserClick { .. } => "browser_click",
        ActionKind::BrowserType { .. } => "browser_type",
        ActionKind::AnnotateScreen { .. } => "annotate_screen",
    }
}

/// Configuration for iterative observe -> plan -> execute runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentLoopConfig {
    /// Optional safety ceiling for tests/explicit user overrides. `0` = unlimited (default).
    pub max_turns: usize,
    pub max_uia_elements: usize,
    pub cdp_port: Option<u16>,
    pub chrome_profile_dir: Option<PathBuf>,
    pub user_paths_hint: Option<String>,
    pub som_enabled: bool,
    pub data_dir: Option<PathBuf>,
    pub guide_mode: bool,
    /// Allows synchronously prompting the terminal stdin for model clarification/guide advancing.
    pub stdin_prompts: bool,
    /// When false, the loop never waits for external steering controls (headless `seadive ask`).
    pub interactive_steering: bool,
}

impl Default for AgentLoopConfig {
    fn default() -> Self {
        Self {
            max_turns: 0,
            max_uia_elements: 72,
            cdp_port: Some(9222),
            chrome_profile_dir: default_chrome_profile_dir(),
            user_paths_hint: None,
            som_enabled: true,
            data_dir: None,
            guide_mode: false,
            stdin_prompts: false,
            interactive_steering: true,
        }
    }
}

/// Final summary across all turns of [`Orchestrator::execute_interactive_task`].
#[derive(Debug, Clone)]
pub struct AgentLoopReport {
    pub task_id: TaskId,
    pub final_state: TaskState,
    pub summary: String,
    pub turns_executed: usize,
    pub steps: Vec<ActionStep>,
    pub audit: Vec<AuditEntry>,
    pub error: Option<String>,
}

impl crate::orchestrator::Orchestrator {
    /// Runs an iterative observe -> plan -> authorize -> execute -> re-observe loop.
    ///
    /// `config.max_turns == 0` means unlimited execution: the model decides when it is done,
    /// while no-progress/failure/vision-request detectors stop genuine stuck loops.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_interactive_task(
        &self,
        task_id: TaskId,
        instruction: &str,
        initial_history: &[String],
        config: &AgentLoopConfig,
        observer: &dyn LoopObserver,
        provider: &dyn IntelligenceProvider,
        executor: &dyn ActionExecutor,
        approver: Option<&dyn ApprovalHandler>,
        cancel: &CancelToken,
    ) -> AgentLoopReport {
        self.execute_interactive_task_with_sink(
            task_id,
            instruction,
            initial_history,
            config,
            observer,
            provider,
            executor,
            approver,
            None,
            cancel,
        )
        .await
    }

    /// Runs [`Self::execute_interactive_task`] while streaming real-time progress events to `sink`.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_interactive_task_with_sink(
        &self,
        task_id: TaskId,
        instruction: &str,
        initial_history: &[String],
        config: &AgentLoopConfig,
        observer: &dyn LoopObserver,
        provider: &dyn IntelligenceProvider,
        executor: &dyn ActionExecutor,
        approver: Option<&dyn ApprovalHandler>,
        sink: Option<&dyn AgentEventSink>,
        cancel: &CancelToken,
    ) -> AgentLoopReport {
        let control = TaskControl::new(cancel.clone());
        self.execute_interactive_task_with_control(
            task_id,
            instruction,
            initial_history,
            config,
            observer,
            provider,
            executor,
            approver,
            sink,
            &control,
        )
        .await
    }

    /// Executes an interactive task loop honoring mid-flight pause, resume, and context steering on `control`.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_interactive_task_with_control(
        &self,
        task_id: TaskId,
        instruction: &str,
        initial_history: &[String],
        config: &AgentLoopConfig,
        observer: &dyn LoopObserver,
        provider: &dyn IntelligenceProvider,
        executor: &dyn ActionExecutor,
        approver: Option<&dyn ApprovalHandler>,
        sink: Option<&dyn AgentEventSink>,
        control: &TaskControl,
    ) -> AgentLoopReport {
        self.execute_interactive_task_with_overlay(
            task_id,
            instruction,
            initial_history,
            config,
            observer,
            provider,
            executor,
            approver,
            sink,
            control,
            None,
        )
        .await
    }

    /// Executes an interactive task loop with live click-through overlay presentation (Guide + Questioning).
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_interactive_task_with_overlay(
        &self,
        task_id: TaskId,
        instruction: &str,
        initial_history: &[String],
        config: &AgentLoopConfig,
        observer: &dyn LoopObserver,
        provider: &dyn IntelligenceProvider,
        executor: &dyn ActionExecutor,
        approver: Option<&dyn ApprovalHandler>,
        sink: Option<&dyn AgentEventSink>,
        control: &TaskControl,
        overlay: Option<&dyn UiOverlaySink>,
    ) -> AgentLoopReport {
        struct OverlayClearGuard<'a> {
            sink: Option<&'a dyn UiOverlaySink>,
            clear_on_drop: bool,
        }
        impl Drop for OverlayClearGuard<'_> {
            fn drop(&mut self) {
                if self.clear_on_drop
                    && let Some(sink) = self.sink
                {
                    sink.clear();
                }
            }
        }
        let mut overlay_guard = OverlayClearGuard {
            sink: overlay,
            clear_on_drop: true,
        };

        let cancel = control.cancel_token();
        let emit = |event: AgentEvent| {
            if let Some(s) = sink {
                s.on_event(event);
            }
        };
        // `max_turns == 0` means unlimited execution; the model decides when the task is done.
        // Stuck detection below is a no-progress safety net, not an arbitrary turn cap.
        let max_turns = config.max_turns;
        let max_turn_budget_extensions = MAX_EXPLICIT_TURN_BUDGET_EXTENSIONS;
        let mut turn_budget = if max_turns == 0 {
            usize::MAX
        } else {
            max_turns
        };
        let mut turn = 1usize;
        let mut all_steps = Vec::new();
        let mut all_audit = Vec::new();
        let mut turn_notes: Vec<String> = initial_history.to_vec();
        let mut summary = String::new();
        let mut icon_session: Option<IconDetectSession> = None;
        let mut next_turn_needs_vision = false;
        let mut next_look_region: Option<Rect> = None;
        let mut last_full_frame_sent = false;
        let mut element_anchor = ElementAnchorState::new();
        let mut prior_turn_messages: Vec<String> = Vec::new();
        struct LastActionState {
            win: Option<seadive_core::WindowId>,
            focus_rid: Vec<i32>,
            focus_val: Option<String>,
            url: Option<String>,
            dom_count: usize,
        }
        let mut last_action_state: Option<LastActionState> = None;
        let mut last_modifying_summary: Option<String> = None;
        let mut no_change_streak = 0usize;
        let mut prefer_dom_over_vision = false;
        let mut invalid_plan_retries = 0usize;
        let mut consecutive_failed_turns = 0usize;
        let mut consecutive_vision_requests = 0usize;
        let mut consecutive_observe_only_turns = 0usize;
        let mut previous_plan_sig: Option<u64> = None;
        let mut previous_context_sig: Option<u64> = None;
        let mut repeated_plan_runs = 0usize;
        let mut visual_verification_required = false;
        let mut visual_verification_confirmed = false;
        let mut overlay_verification_pending = false;
        let mut ink_verification_blocked = false;
        let mut visual_verification_requests = 0usize;
        let mut missing_outcome_rejections = 0usize;
        let mut close_confirmation_requests = 0usize;
        let mut pending_close_state: Option<u64> = None;
        let mut active_instruction = instruction.to_string();
        let mut close_guard = CloseGuard::new(&active_instruction);
        let mut tool_guard_rejections = 0usize;
        let mut pre_draw_frame: Option<PreDrawSnapshot> = None;
        let mut prev_frame_cache: Option<PrevFrameCache> = None;
        let mut icon_memory: Option<Option<MemoryStore>> = None;
        let mut suppress_next_vision = false;
        let mut cached_desktop_icons: Option<Vec<DesktopIconInfo>> = None;
        let mut cached_taskbar_items: Option<Vec<(String, Rect)>> = None;
        let mut launched_targets: HashMap<String, Instant> = HashMap::new();
        let mut last_navigated_url: Option<String> = None;
        let mut last_typed_text: Option<String> = None;
        let mut sent_text_signatures: HashSet<String> = HashSet::new();
        let mut submit_confirmation_requests = 0usize;
        let mut analysis = analyze_prompt(&active_instruction);
        let drawing_app_query = if analysis.app_intent.is_none()
            && analysis.browser_intent.is_none()
            && analysis.requires_drawing
        {
            extract_drawing_app_query(&active_instruction)
        } else {
            None
        };
        let mut prelaunch_app_query = analysis
            .app_intent
            .as_ref()
            .map(|a| a.app_query.clone())
            .or_else(|| drawing_app_query.map(str::to_string));
        let mut bare_app_query = analysis.bare_app_candidate.clone();

        macro_rules! apply_steer_reset {
            ($new_goal:expr) => {{
                let next_goal: String = $new_goal;
                turn_notes.push(format!("previous_task_before_steer: {active_instruction}"));
                active_instruction = next_goal;
                analysis = analyze_prompt(&active_instruction);
                prelaunch_app_query = analysis.app_intent.as_ref().map(|a| a.app_query.clone());
                bare_app_query = analysis.bare_app_candidate.clone();
                close_guard = CloseGuard::new(&active_instruction);
                pending_close_state = None;
                close_confirmation_requests = 0;
                missing_outcome_rejections = 0;
                tool_guard_rejections = 0;
                visual_verification_required = false;
                visual_verification_confirmed = false;
                overlay_verification_pending = false;
                ink_verification_blocked = false;
                pre_draw_frame = None;
                repeated_plan_runs = 0;
                previous_plan_sig = None;
                previous_context_sig = None;
                consecutive_failed_turns = 0;
                consecutive_vision_requests = 0;
                consecutive_observe_only_turns = 0;
                suppress_next_vision = false;
                next_turn_needs_vision = observer.vision_enabled();
                next_look_region = None;
                last_full_frame_sent = false;
                prefer_dom_over_vision = false;
                prior_turn_messages.clear();
                last_action_state = None;
                last_modifying_summary = None;
                no_change_streak = 0;
                element_anchor.reset();
                launched_targets.clear();
                last_navigated_url = None;
                last_typed_text = None;
                sent_text_signatures.clear();
                submit_confirmation_requests = 0;
            }};
        }

        // Turn-0 zero-observe deterministic fast paths (no UIA, no CDP, no WGC, no LLM).
        if !config.guide_mode
            && let Some(fp) = &analysis.fast_path
        {
            let zero_observe_step: Option<(ActionStep, String)> = match fp {
                FastPathIntent::ClearOverlay => {
                    emit(AgentEvent::FastPathTriggered {
                        kind: "clear_overlay".to_string(),
                    });
                    if let Some(ui) = overlay {
                        ui.clear();
                    }
                    overlay_guard.clear_on_drop = true;
                    emit(AgentEvent::OverlayUpdated { active: false });
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Completed,
                        summary: "Cleared screen annotations".to_string(),
                        turns_executed: 0,
                        steps: all_steps,
                        audit: all_audit,
                        error: None,
                    };
                }
                FastPathIntent::OpenSettings { page, uri }
                    if is_uri_scheme_registered("ms-settings") =>
                {
                    Some((
                        ActionStep {
                            id: ActionId(1),
                            action: ActionKind::LaunchApp {
                                executable: "explorer.exe".to_string(),
                                args: vec![uri.clone()],
                                working_dir: None,
                            },
                            timeout_ms: 4_000,
                            verification: VerificationSpec::None,
                        },
                        format!("Opened Windows {page} settings"),
                    ))
                }
                FastPathIntent::OpenFolder { name, shell_target } => Some((
                    ActionStep {
                        id: ActionId(1),
                        action: ActionKind::LaunchApp {
                            executable: "explorer.exe".to_string(),
                            args: vec![shell_target.clone()],
                            working_dir: None,
                        },
                        timeout_ms: 4_000,
                        verification: VerificationSpec::None,
                    },
                    format!("Opened {name} folder"),
                )),
                FastPathIntent::WindowControl { kind } => {
                    let (keys, label): (&[&str], &str) = match kind {
                        WindowControlKind::ShowDesktop => (&["win", "d"], "Toggled desktop"),
                        WindowControlKind::MinimizeAll => (&["win", "m"], "Minimized all windows"),
                        WindowControlKind::RestoreAll => {
                            (&["win", "shift", "m"], "Restored minimized windows")
                        }
                        WindowControlKind::MaximizeActive => {
                            (&["win", "up"], "Maximized active window")
                        }
                        WindowControlKind::MinimizeActive => {
                            (&["win", "down"], "Minimized/restored active window")
                        }
                        WindowControlKind::SnapLeft => (&["win", "left"], "Snapped window left"),
                        WindowControlKind::SnapRight => (&["win", "right"], "Snapped window right"),
                        WindowControlKind::SwitchPrevious => {
                            (&["alt", "tab"], "Switched to previous window")
                        }
                    };
                    Some((
                        ActionStep {
                            id: ActionId(1),
                            action: ActionKind::PressKey {
                                keys: keys.iter().map(|k| (*k).to_string()).collect(),
                            },
                            timeout_ms: 2_000,
                            verification: VerificationSpec::None,
                        },
                        label.to_string(),
                    ))
                }
                FastPathIntent::SystemKey { keys, label } => Some((
                    ActionStep {
                        id: ActionId(1),
                        action: ActionKind::PressKey { keys: keys.clone() },
                        timeout_ms: 2_000,
                        verification: VerificationSpec::None,
                    },
                    label.clone(),
                )),
                _ => None,
            };

            if let Some((step, fast_summary)) = zero_observe_step {
                let fp_kind = match fp {
                    FastPathIntent::OpenSettings { page, .. } => format!("open_settings:{page}"),
                    FastPathIntent::OpenFolder { name, .. } => format!("open_folder:{name}"),
                    FastPathIntent::WindowControl { kind } => format!("window_control:{kind:?}"),
                    FastPathIntent::SystemKey { label, .. } => format!("system_key:{label}"),
                    _ => "turn0_fast_path".to_string(),
                };
                emit(AgentEvent::FastPathTriggered { kind: fp_kind });
                let report = self
                    .execute_plan_with_control(
                        task_id,
                        vec![step.clone()],
                        executor,
                        approver,
                        control,
                    )
                    .await;
                all_steps.push(step);
                let denied = report
                    .audit
                    .iter()
                    .any(|entry| entry.authorization_result == "denied");
                emit(AgentEvent::TurnExecuted {
                    turn: 0,
                    final_state: report.final_state,
                    audit: report.audit.clone(),
                    error: report.error.clone(),
                });
                all_audit.extend(report.audit);
                match report.final_state {
                    TaskState::Completed => {
                        return AgentLoopReport {
                            task_id,
                            final_state: TaskState::Completed,
                            summary: fast_summary,
                            turns_executed: 0,
                            steps: all_steps,
                            audit: all_audit,
                            error: None,
                        };
                    }
                    TaskState::Cancelled => {
                        return AgentLoopReport {
                            task_id,
                            final_state: TaskState::Cancelled,
                            summary: fast_summary,
                            turns_executed: 0,
                            steps: all_steps,
                            audit: all_audit,
                            error: report.error,
                        };
                    }
                    _ => {
                        if denied {
                            return AgentLoopReport {
                                task_id,
                                final_state: TaskState::Failed,
                                summary: fast_summary,
                                turns_executed: 0,
                                steps: all_steps,
                                audit: all_audit,
                                error: report.error,
                            };
                        }
                        if let Some(err) = report.error {
                            turn_notes.push(format!("preprocess fast-path fallback: {err}"));
                        }
                    }
                }
            }
        }

        macro_rules! request_final_visual_verification {
            () => {{
                visual_verification_requests += 1;
                if visual_verification_requests > MAX_FINAL_VISUAL_VERIFICATION_REQUESTS {
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Failed,
                        summary: summary.clone(),
                        turns_executed: turn,
                        steps: all_steps,
                        audit: all_audit,
                        error: Some(
                            "could not obtain final visual verification for draw/annotation task"
                                .to_string(),
                        ),
                    };
                }
                if !observer.vision_enabled() {
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Failed,
                        summary: summary.clone(),
                        turns_executed: turn,
                        steps: all_steps,
                        audit: all_audit,
                        error: Some(
                            "final visual verification is required for draw/annotation tasks but Vision capture is OFF — press [F4] in Seadive to enable screenshots and retry".to_string(),
                        ),
                    };
                }
                turn_notes.push(format!(
                    "turn {turn}: final_visual_verification_required — draw/annotation steps were executed; capture a fresh screenshot and visually verify the result before reporting done:true"
                ));
                next_turn_needs_vision = true;
                if max_turns > 0
                    && turn >= turn_budget
                    && turn_budget < max_turns + max_turn_budget_extensions
                {
                    turn_budget += 1;
                }
                turn += 1;
                continue;
            }};
        }

        while turn <= turn_budget {
            if let Err(RuntimeError::Cancelled) = control.wait_if_paused_or_steered().await {
                return AgentLoopReport {
                    task_id,
                    final_state: TaskState::Cancelled,
                    summary,
                    turns_executed: turn.saturating_sub(1),
                    steps: all_steps,
                    audit: all_audit,
                    error: Some("task cancelled".to_string()),
                };
            }
            let steered_prompt = match self
                .consume_pending_steering(
                    task_id,
                    &mut turn_notes,
                    executor,
                    approver,
                    control,
                    &mut all_steps,
                    &mut all_audit,
                    sink,
                )
                .await
            {
                Ok(p) => p,
                Err(err_msg) => {
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Cancelled,
                        summary,
                        turns_executed: turn.saturating_sub(1),
                        steps: all_steps,
                        audit: all_audit,
                        error: Some(err_msg),
                    };
                }
            };
            if let Some(new_goal) = steered_prompt {
                apply_steer_reset!(new_goal);
            }
            if control.is_paused() {
                continue;
            }

            emit(AgentEvent::Observing { turn });
            let observe_started = Instant::now();
            let active_look_region = next_look_region.take();
            let force_vision_this_turn = next_turn_needs_vision || active_look_region.is_some();
            let prefer_full_monitor_this_turn = active_look_region.is_some()
                || overlay_verification_pending
                || (turn == 1
                    && (analysis.observation_plan.need_full_monitor
                        || prompt_needs_desktop_capture(&active_instruction)));
            next_turn_needs_vision = false;
            let effective_prefer_dom = prefer_dom_over_vision;
            let suppress_uia_vision = suppress_next_vision
                && !(visual_verification_required && !visual_verification_confirmed);
            suppress_next_vision = false;
            let turn_obs_plan = if turn == 1 {
                let mut p = analysis.observation_plan.clone();
                if p.skip_observe {
                    // Reached only when a Turn-0 zero-observe fast path fell back.
                    p = ObservationPlan {
                        need_uia: true,
                        need_cdp: true,
                        need_vision: true,
                        ..Default::default()
                    };
                } else if !config.guide_mode && prelaunch_app_query.is_some() {
                    // Check open windows first (~0.06ms) so we can launch/focus the target app
                    // immediately before capturing/sending a useless terminal screenshot to the LLM.
                    p.windows_only = true;
                    p.need_uia = false;
                    p.need_vision = false;
                    if analysis.browser_intent.is_none() {
                        p.need_cdp = false;
                    }
                }
                p
            } else {
                ObservationPlan {
                    need_uia: true,
                    need_cdp: true,
                    need_vision: force_vision_this_turn || !suppress_uia_vision,
                    need_full_monitor: prefer_full_monitor_this_turn,
                    need_desktop_icons: analysis.observation_plan.need_desktop_icons,
                    need_start_apps: analysis.observation_plan.need_start_apps,
                    ..Default::default()
                }
            };
            // Temporarily unmask ONLY annotation/drawing/spotlight surfaces during explicit overlay
            // verification capture (notch, 4 notch buttons, cursor, controls strip, and Y/N dialogs
            // remain permanently `WDA_EXCLUDEFROMCAPTURE`). Immediately re-masked on Drop!
            struct OverlayCaptureRevealGuard<'a> {
                sink: Option<&'a dyn UiOverlaySink>,
                revealed: bool,
            }
            impl Drop for OverlayCaptureRevealGuard<'_> {
                fn drop(&mut self) {
                    if self.revealed
                        && let Some(sink) = self.sink
                    {
                        sink.set_capture_visible(false);
                    }
                }
            }
            let reveal_for_verify =
                overlay_verification_pending && turn_obs_plan.need_vision && overlay.is_some();
            let _reveal_guard = if reveal_for_verify {
                if let Some(ui) = overlay {
                    ui.set_capture_visible(true);
                }
                OverlayCaptureRevealGuard {
                    sink: overlay,
                    revealed: true,
                }
            } else {
                OverlayCaptureRevealGuard {
                    sink: None,
                    revealed: false,
                }
            };
            // Overlap Start Menu app lookup with desktop/browser observation when a local app is requested.
            let observe_fut = observer.observe_with_plan(
                turn,
                &turn_obs_plan,
                force_vision_this_turn,
                effective_prefer_dom,
                prefer_full_monitor_this_turn,
                cancel,
            );
            let app_lookup_query = prelaunch_app_query.as_deref().or(bare_app_query.as_deref());
            let app_lookup_fut = async {
                if let Some(app_q) = app_lookup_query {
                    let q = app_q.to_string();
                    tokio::task::spawn_blocking(move || {
                        (
                            match_installed_start_app(&q).ok().flatten(),
                            resolve_app_path_registry(&q),
                        )
                    })
                    .await
                    .ok()
                    .unwrap_or((None, None))
                } else {
                    (None, None)
                }
            };
            let (obs_res, (prefetched_start_entry, prefetched_reg_path)) =
                tokio::join!(observe_fut, app_lookup_fut);
            drop(_reveal_guard);
            let mut snapshot = match obs_res {
                Ok(s) => s,
                Err(err) => {
                    let final_state = if err.failure_class() == FailureClass::Cancelled {
                        TaskState::Cancelled
                    } else {
                        TaskState::Failed
                    };
                    return AgentLoopReport {
                        task_id,
                        final_state,
                        summary,
                        turns_executed: turn.saturating_sub(1),
                        steps: all_steps,
                        audit: all_audit,
                        error: Some(err.to_string()),
                    };
                }
            };

            // Resolve app/browser candidates ONCE per turn using zero-copy cached shell indexes.
            let mut resolved_browser_info = None;
            if let Some(br_int) = &analysis.browser_intent
                && br_int.requires_browser
            {
                resolved_browser_info =
                    resolve_browser_executable(br_int.mentioned_browser.as_deref());
            } else if let Some(FastPathIntent::WebSearch {
                mentioned_browser, ..
            }) = &analysis.fast_path
            {
                resolved_browser_info = resolve_browser_executable(mentioned_browser.as_deref());
            }
            let mut resolved_app_open_win: Option<(seadive_core::WindowId, String, bool)> = None;
            let mut resolved_app_start_entry = None;
            let mut resolved_app_reg_path: Option<PathBuf> = None;
            if let Some(app_q) = app_lookup_query {
                if let Some(w) = resolve_open_window_for_query(&snapshot.observation.windows, app_q)
                {
                    resolved_app_open_win = Some((w.id, w.title.clone(), w.is_foreground));
                } else {
                    resolved_app_start_entry = prefetched_start_entry;
                    resolved_app_reg_path = prefetched_reg_path;
                }
            }

            // Turn-1 windows-only deterministic fast path for explicit "open <app>", bare "<app>",
            // "close tab/window/<app>", "open <url>", "search <q> on <site>",
            // plus immediate Turn-0 pre-launch for multi-step app prompts ("Open Steam, go to...", "Draw a sun in MS Paint").
            if turn == 1 && !config.guide_mode && !analysis.is_negated {
                let mut fast_step: Option<(ActionStep, String)> = None;
                let mut prelaunch_only_step: Option<(ActionStep, String, bool)> = None;
                if !analysis.requires_annotation
                    && !analysis.requires_drawing
                    && let Some(fp) = &analysis.fast_path
                    && matches!(
                        fp,
                        FastPathIntent::CloseTab
                            | FastPathIntent::CloseWindow
                            | FastPathIntent::CloseApp { .. }
                    )
                {
                    match fp {
                        FastPathIntent::CloseTab => {
                            if let Some(br) = &snapshot.browser {
                                let port = br.port;
                                let tid = br.target_id.clone();
                                let close_res = seadive_browser::close_browser_target(
                                    port,
                                    &tid,
                                    Duration::from_secs(3),
                                    cancel,
                                )
                                .await;
                                if close_res.is_ok() {
                                    tokio::time::sleep(Duration::from_millis(80)).await;
                                    let still_exists = seadive_browser::discover_targets(
                                        port,
                                        Duration::from_secs(2),
                                        cancel,
                                    )
                                    .await
                                    .ok()
                                    .is_some_and(|list| list.iter().any(|t| t.id == tid));
                                    if !still_exists {
                                        emit(AgentEvent::FastPathTriggered {
                                            kind: "close_tab_cdp".to_string(),
                                        });
                                        return AgentLoopReport {
                                            task_id,
                                            final_state: TaskState::Completed,
                                            summary: "Closed active browser tab".to_string(),
                                            turns_executed: 0,
                                            steps: all_steps,
                                            audit: all_audit,
                                            error: None,
                                        };
                                    }
                                    turn_notes.push(
                                        "turn 0 close_browser_target succeeded but tab still appears in /json/list; confirm before closing anything else"
                                            .to_string(),
                                    );
                                }
                            } else if let Some(win) = [
                                "chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "arc",
                                "zen",
                            ]
                            .iter()
                            .find_map(|b| {
                                resolve_open_window_for_query(&snapshot.observation.windows, b)
                            }) {
                                let prev_title = win.title.clone();
                                let prev_id = win.id;
                                let steps_to_run = if win.is_foreground {
                                    vec![ActionStep {
                                        id: ActionId(1),
                                        action: ActionKind::PressKey {
                                            keys: vec!["ctrl".to_string(), "w".to_string()],
                                        },
                                        timeout_ms: 2_000,
                                        verification: VerificationSpec::None,
                                    }]
                                } else {
                                    vec![
                                        ActionStep {
                                            id: ActionId(1),
                                            action: ActionKind::FocusWindow { window: prev_id },
                                            timeout_ms: 2_000,
                                            verification: VerificationSpec::WindowActive {
                                                window: prev_id,
                                            },
                                        },
                                        ActionStep {
                                            id: ActionId(2),
                                            action: ActionKind::PressKey {
                                                keys: vec!["ctrl".to_string(), "w".to_string()],
                                            },
                                            timeout_ms: 2_000,
                                            verification: VerificationSpec::None,
                                        },
                                    ]
                                };
                                let report = self
                                    .execute_plan_with_control(
                                        task_id,
                                        steps_to_run.clone(),
                                        executor,
                                        approver,
                                        control,
                                    )
                                    .await;
                                all_steps.extend(steps_to_run);
                                all_audit.extend(report.audit);
                                tokio::time::sleep(Duration::from_millis(180)).await;
                                let after_wins = tokio::task::spawn_blocking(|| {
                                    enumerate_windows().unwrap_or_default()
                                })
                                .await
                                .unwrap_or_default();
                                let tab_changed = after_wins
                                    .iter()
                                    .find(|w| w.id == prev_id)
                                    .is_none_or(|w| w.title != prev_title);
                                if report.final_state == TaskState::Completed && tab_changed {
                                    emit(AgentEvent::FastPathTriggered {
                                        kind: "close_tab_hotkey".to_string(),
                                    });
                                    return AgentLoopReport {
                                        task_id,
                                        final_state: TaskState::Completed,
                                        summary: "Closed active browser tab".to_string(),
                                        turns_executed: 0,
                                        steps: all_steps,
                                        audit: all_audit,
                                        error: None,
                                    };
                                }
                                turn_notes.push(
                                    "turn 0 Ctrl+W did not visibly change the browser window title; verify tab state before retrying"
                                        .to_string(),
                                );
                            } else {
                                return AgentLoopReport {
                                    task_id,
                                    final_state: TaskState::Failed,
                                    summary: "No open browser tab found".to_string(),
                                    turns_executed: 0,
                                    steps: all_steps,
                                    audit: all_audit,
                                    error: Some(
                                        "No open browser window/tab was found to close."
                                            .to_string(),
                                    ),
                                };
                            }
                        }
                        FastPathIntent::CloseWindow => {
                            let target = snapshot
                                .observation
                                .target_window
                                .as_ref()
                                .or(snapshot.observation.active_window.as_ref());
                            let Some(win) = target else {
                                return AgentLoopReport {
                                    task_id,
                                    final_state: TaskState::Failed,
                                    summary: "No active window to close".to_string(),
                                    turns_executed: 0,
                                    steps: all_steps,
                                    audit: all_audit,
                                    error: Some("No active foreground window found.".to_string()),
                                };
                            };
                            let win_id = win.id;
                            let win_title = win.title.clone();
                            let win_proc = win
                                .process_name
                                .as_deref()
                                .unwrap_or("")
                                .to_ascii_lowercase();
                            if matches!(
                                win_proc.as_str(),
                                "seadive.exe"
                                    | "seadive-gui.exe"
                                    | "windowsterminal.exe"
                                    | "openconsole.exe"
                                    | "conhost.exe"
                                    | "powershell.exe"
                                    | "pwsh.exe"
                                    | "cmd.exe"
                            ) {
                                turn_notes.push(format!(
                                    "turn 0 close skipped protected active window `{win_title}`"
                                ));
                            } else {
                                let closed = tokio::task::spawn_blocking(move || {
                                    let res = close_window(win_id);
                                    if res.is_err() {
                                        return false;
                                    }
                                    let deadline = Instant::now() + Duration::from_millis(900);
                                    while Instant::now() < deadline {
                                        if validate_window(win_id).is_err() {
                                            return true;
                                        }
                                        let _ = seadive_windows::wait_for_window_event(
                                            Duration::from_millis(120),
                                        );
                                    }
                                    validate_window(win_id).is_err()
                                })
                                .await
                                .unwrap_or(false);
                                if closed {
                                    emit(AgentEvent::FastPathTriggered {
                                        kind: "close_window".to_string(),
                                    });
                                    return AgentLoopReport {
                                        task_id,
                                        final_state: TaskState::Completed,
                                        summary: format!("Closed `{win_title}`"),
                                        turns_executed: 0,
                                        steps: all_steps,
                                        audit: all_audit,
                                        error: None,
                                    };
                                }
                                turn_notes.push(format!(
                                    "turn 0 sent WM_CLOSE to `{win_title}` but window is still open (possible Save/confirmation prompt)"
                                ));
                            }
                        }
                        FastPathIntent::CloseApp { app_query } => {
                            let Some(win) = resolve_open_window_for_query(
                                &snapshot.observation.windows,
                                app_query,
                            ) else {
                                return AgentLoopReport {
                                    task_id,
                                    final_state: TaskState::Completed,
                                    summary: format!("`{app_query}` is not currently open"),
                                    turns_executed: 0,
                                    steps: all_steps,
                                    audit: all_audit,
                                    error: None,
                                };
                            };
                            let win_id = win.id;
                            let win_title = win.title.clone();
                            let closed = tokio::task::spawn_blocking(move || {
                                let res = close_window(win_id);
                                if res.is_err() {
                                    return false;
                                }
                                let deadline = Instant::now() + Duration::from_millis(1_200);
                                while Instant::now() < deadline {
                                    if validate_window(win_id).is_err() {
                                        return true;
                                    }
                                    let _ = seadive_windows::wait_for_window_event(
                                        Duration::from_millis(120),
                                    );
                                }
                                validate_window(win_id).is_err()
                            })
                            .await
                            .unwrap_or(false);
                            if closed {
                                emit(AgentEvent::FastPathTriggered {
                                    kind: format!("close_app:{app_query}"),
                                });
                                return AgentLoopReport {
                                    task_id,
                                    final_state: TaskState::Completed,
                                    summary: format!("Closed `{win_title}`"),
                                    turns_executed: 0,
                                    steps: all_steps,
                                    audit: all_audit,
                                    error: None,
                                };
                            }
                            turn_notes.push(format!(
                                "turn 0 sent WM_CLOSE to `{win_title}` but window is still open (possible Save/confirmation prompt)"
                            ));
                        }
                        _ => {}
                    }
                } else if !analysis.requires_annotation
                    && !analysis.requires_drawing
                    && let Some(FastPathIntent::WebSearch {
                        url, query, engine, ..
                    }) = &analysis.fast_path
                {
                    if let Some(br) = &snapshot.browser {
                        fast_step = Some((
                            ActionStep {
                                id: ActionId(1),
                                action: ActionKind::BrowserNavigate {
                                    endpoint_port: br.port,
                                    target_id: Some(br.target_id.clone()),
                                    url: url.clone(),
                                },
                                timeout_ms: 8_000,
                                verification: VerificationSpec::None,
                            },
                            format!("Searched {engine} for `{query}`"),
                        ));
                    } else if let Some(browser) = &resolved_browser_info {
                        let args = build_browser_launch_args(
                            &browser.executable,
                            browser.supports_cdp,
                            config,
                            Some(url.as_str()),
                            Some(&active_instruction),
                        );
                        fast_step = Some((
                            ActionStep {
                                id: ActionId(1),
                                action: ActionKind::LaunchApp {
                                    executable: browser.executable.to_string_lossy().into_owned(),
                                    args,
                                    working_dir: None,
                                },
                                timeout_ms: 5_000,
                                verification: VerificationSpec::None,
                            },
                            format!("Searched {engine} for `{query}` in {}", browser.name),
                        ));
                    }
                } else if !analysis.requires_annotation
                    && !analysis.requires_drawing
                    && (analysis
                        .app_intent
                        .as_ref()
                        .is_some_and(|a| a.pure_open_only)
                        || bare_app_query.is_some())
                {
                    if let Some((win_id, ref win_title, _)) = resolved_app_open_win {
                        fast_step = Some((
                            ActionStep {
                                id: ActionId(1),
                                action: ActionKind::FocusWindow { window: win_id },
                                timeout_ms: 3_000,
                                verification: VerificationSpec::WindowActive { window: win_id },
                            },
                            format!("Focused `{win_title}`"),
                        ));
                    } else if let Some(entry) = &resolved_app_start_entry {
                        fast_step = Some((
                            ActionStep {
                                id: ActionId(1),
                                action: ActionKind::LaunchApp {
                                    executable: format_start_app_launch_target(entry),
                                    args: Vec::new(),
                                    working_dir: None,
                                },
                                timeout_ms: 5_000,
                                verification: VerificationSpec::None,
                            },
                            format!("Launched `{}`", entry.name),
                        ));
                    } else if let Some(reg_exe) = &resolved_app_reg_path {
                        let label = reg_exe
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("app");
                        fast_step = Some((
                            ActionStep {
                                id: ActionId(1),
                                action: ActionKind::LaunchApp {
                                    executable: reg_exe.to_string_lossy().into_owned(),
                                    args: Vec::new(),
                                    working_dir: None,
                                },
                                timeout_ms: 5_000,
                                verification: VerificationSpec::None,
                            },
                            format!("Launched `{label}`"),
                        ));
                    } else if let Some(browser) = &resolved_browser_info
                        && bare_app_query.is_some()
                    {
                        let args = build_browser_launch_args(
                            &browser.executable,
                            browser.supports_cdp,
                            config,
                            None,
                            Some(&active_instruction),
                        );
                        fast_step = Some((
                            ActionStep {
                                id: ActionId(1),
                                action: ActionKind::LaunchApp {
                                    executable: browser.executable.to_string_lossy().into_owned(),
                                    args,
                                    working_dir: None,
                                },
                                timeout_ms: 5_000,
                                verification: VerificationSpec::None,
                            },
                            format!("Opened {}", browser.name),
                        ));
                    }
                } else if !analysis.requires_annotation
                    && !analysis.requires_drawing
                    && let Some(br_int) = &analysis.browser_intent
                    && br_int.direct_open_only
                {
                    if let (Some(br), Some(url)) = (&snapshot.browser, &br_int.url_hint) {
                        fast_step = Some((
                            ActionStep {
                                id: ActionId(1),
                                action: ActionKind::BrowserNavigate {
                                    endpoint_port: br.port,
                                    target_id: Some(br.target_id.clone()),
                                    url: url.clone(),
                                },
                                timeout_ms: 8_000,
                                verification: VerificationSpec::None,
                            },
                            format!("Navigated browser to {url}"),
                        ));
                    } else if br_int.url_hint.is_none()
                        && let Some(br_name) = &br_int.mentioned_browser
                        && let Some(win) =
                            resolve_open_window_for_query(&snapshot.observation.windows, br_name)
                    {
                        fast_step = Some((
                            ActionStep {
                                id: ActionId(1),
                                action: ActionKind::FocusWindow { window: win.id },
                                timeout_ms: 3_000,
                                verification: VerificationSpec::WindowActive { window: win.id },
                            },
                            format!("Focused `{}`", win.title),
                        ));
                    } else if let Some(browser) = &resolved_browser_info {
                        let args = build_browser_launch_args(
                            &browser.executable,
                            browser.supports_cdp,
                            config,
                            br_int.url_hint.as_deref(),
                            Some(&active_instruction),
                        );
                        let desc = match &br_int.url_hint {
                            Some(url) => format!("Opened {url} in {}", browser.name),
                            None => format!("Opened {}", browser.name),
                        };
                        fast_step = Some((
                            ActionStep {
                                id: ActionId(1),
                                action: ActionKind::LaunchApp {
                                    executable: browser.executable.to_string_lossy().into_owned(),
                                    args,
                                    working_dir: None,
                                },
                                timeout_ms: 5_000,
                                verification: VerificationSpec::None,
                            },
                            desc,
                        ));
                    }
                } else if prelaunch_app_query.is_some() {
                    if let Some((win_id, ref win_title, is_fg)) = resolved_app_open_win {
                        if !is_fg {
                            prelaunch_only_step = Some((
                                ActionStep {
                                    id: ActionId(1),
                                    action: ActionKind::FocusWindow { window: win_id },
                                    timeout_ms: 3_000,
                                    verification: VerificationSpec::WindowActive { window: win_id },
                                },
                                format!("pre-focused `{win_title}` ({win_id})"),
                                false,
                            ));
                        }
                    } else if let Some(entry) = &resolved_app_start_entry {
                        prelaunch_only_step = Some((
                            ActionStep {
                                id: ActionId(1),
                                action: ActionKind::LaunchApp {
                                    executable: format_start_app_launch_target(entry),
                                    args: Vec::new(),
                                    working_dir: None,
                                },
                                timeout_ms: 5_000,
                                verification: VerificationSpec::None,
                            },
                            format!("pre-launched `{}`", entry.name),
                            true,
                        ));
                    }
                }

                if let Some((step, fast_summary)) = fast_step {
                    emit(AgentEvent::FastPathTriggered {
                        kind: format!("turn1_fast_path:{}", action_verb_label(&step.action)),
                    });
                    let report = self
                        .execute_plan_with_control(
                            task_id,
                            vec![step.clone()],
                            executor,
                            approver,
                            control,
                        )
                        .await;
                    all_steps.push(step);
                    let denied = report
                        .audit
                        .iter()
                        .any(|entry| entry.authorization_result == "denied");
                    emit(AgentEvent::TurnExecuted {
                        turn: 0,
                        final_state: report.final_state,
                        audit: report.audit.clone(),
                        error: report.error.clone(),
                    });
                    all_audit.extend(report.audit);
                    match report.final_state {
                        TaskState::Completed => {
                            return AgentLoopReport {
                                task_id,
                                final_state: TaskState::Completed,
                                summary: fast_summary,
                                turns_executed: 0,
                                steps: all_steps,
                                audit: all_audit,
                                error: None,
                            };
                        }
                        TaskState::Cancelled => {
                            return AgentLoopReport {
                                task_id,
                                final_state: TaskState::Cancelled,
                                summary: fast_summary,
                                turns_executed: 0,
                                steps: all_steps,
                                audit: all_audit,
                                error: report.error,
                            };
                        }
                        _ => {
                            if denied {
                                return AgentLoopReport {
                                    task_id,
                                    final_state: TaskState::Failed,
                                    summary: fast_summary,
                                    turns_executed: 0,
                                    steps: all_steps,
                                    audit: all_audit,
                                    error: report.error,
                                };
                            }
                            if let Some(err) = report.error {
                                turn_notes.push(format!("preprocess fast-path fallback: {err}"));
                            }
                        }
                    }
                } else if let Some((step, pre_note, is_launch)) = prelaunch_only_step {
                    let existing_ids: Vec<seadive_core::WindowId> =
                        snapshot.observation.windows.iter().map(|w| w.id).collect();
                    let report = self
                        .execute_plan_with_control(
                            task_id,
                            vec![step.clone()],
                            executor,
                            approver,
                            control,
                        )
                        .await;
                    all_steps.push(step);
                    let denied = report
                        .audit
                        .iter()
                        .any(|entry| entry.authorization_result == "denied");
                    emit(AgentEvent::TurnExecuted {
                        turn: 0,
                        final_state: report.final_state,
                        audit: report.audit.clone(),
                        error: report.error.clone(),
                    });
                    all_audit.extend(report.audit);
                    match report.final_state {
                        TaskState::Cancelled => {
                            return AgentLoopReport {
                                task_id,
                                final_state: TaskState::Cancelled,
                                summary: pre_note,
                                turns_executed: 0,
                                steps: all_steps,
                                audit: all_audit,
                                error: report.error,
                            };
                        }
                        TaskState::Completed => {
                            let mut window_note = String::new();
                            if is_launch
                                && let Some(crate::executor::ActionOutput::Launched(app)) =
                                    report.outputs.first()
                                && app.pid > 0
                                && let Some(q) = prelaunch_app_query.as_deref()
                            {
                                if let Some(win_id) = wait_for_launched_app_window(
                                    app.pid,
                                    q,
                                    &existing_ids,
                                    Duration::from_millis(3_500),
                                    cancel,
                                )
                                .await
                                {
                                    window_note = format!(" (window {win_id} ready)");
                                    if let Some(entry) = &resolved_app_start_entry {
                                        resolved_app_open_win =
                                            Some((win_id, entry.name.clone(), true));
                                    }
                                }
                            }
                            turn_notes.push(format!(
                                "turn 0 {pre_note}{window_note}; do NOT relaunch it—continue directly with the remaining goal"
                            ));
                        }
                        _ => {
                            if denied {
                                return AgentLoopReport {
                                    task_id,
                                    final_state: TaskState::Failed,
                                    summary: pre_note,
                                    turns_executed: 0,
                                    steps: all_steps,
                                    audit: all_audit,
                                    error: report.error,
                                };
                            }
                            if let Some(err) = report.error {
                                turn_notes.push(format!("turn 0 prelaunch fallback: {err}"));
                            }
                        }
                    }
                }

                // If Turn 1 used windows-only observation and did not complete via fast path,
                // upgrade to a full observation before invoking the LLM.
                if turn_obs_plan.windows_only {
                    let full_plan = ObservationPlan {
                        need_uia: true,
                        need_cdp: true,
                        need_vision: true,
                        need_full_monitor: prefer_full_monitor_this_turn,
                        need_desktop_icons: analysis.observation_plan.need_desktop_icons,
                        need_start_apps: analysis.observation_plan.need_start_apps,
                        ..Default::default()
                    };
                    snapshot = match observer
                        .observe_with_plan(
                            turn,
                            &full_plan,
                            force_vision_this_turn,
                            effective_prefer_dom,
                            prefer_full_monitor_this_turn,
                            cancel,
                        )
                        .await
                    {
                        Ok(full_snap) => full_snap,
                        Err(err) => {
                            let final_state = if err.failure_class() == FailureClass::Cancelled {
                                TaskState::Cancelled
                            } else {
                                TaskState::Failed
                            };
                            return AgentLoopReport {
                                task_id,
                                final_state,
                                summary,
                                turns_executed: turn.saturating_sub(1),
                                steps: all_steps,
                                audit: all_audit,
                                error: Some(err.to_string()),
                            };
                        }
                    };
                }
            }

            let was_overlay_verify_turn = overlay_verification_pending;
            if snapshot.screenshot.is_some() {
                overlay_verification_pending = false;
            }
            let verification_screenshot_available = (force_vision_this_turn
                || visual_verification_required)
                && snapshot.screenshot.is_some();
            let context_sig =
                observation_signature(&snapshot.observation, snapshot.browser.as_ref());

            let active_win = snapshot
                .observation
                .target_window
                .as_ref()
                .map(|w| format!("{} ({})", w.id, w.title));
            let browser_url = snapshot.browser.as_ref().map(|b| b.url.clone());
            emit(AgentEvent::Observed {
                turn,
                window_title: active_win,
                browser_url,
                has_screenshot: snapshot.screenshot.is_some(),
            });

            // Keep latest `user_steering:` notes pinned at the front so neither the 12-item tail
            // window nor context.rs's 16-entry cap can evict live mid-flight overrides.
            let pinned_steering: Vec<String> = turn_notes
                .iter()
                .filter(|n| n.starts_with("user_steering:"))
                .rev()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let mut recent_window: Vec<String> = pinned_steering.clone();
            recent_window.extend(
                turn_notes
                    .iter()
                    .rev()
                    .take(12)
                    .cloned()
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .filter(|n| !pinned_steering.contains(n)),
            );
            if !observer.vision_enabled() && snapshot.screenshot.is_none() {
                recent_window.push(
                    "vision_capture: OFF ([F4] toggles Vision; only UIA elements, window rects, and CDP DOM are visible)"
                        .to_string(),
                );
            }
            if visual_verification_required && !visual_verification_confirmed {
                recent_window.push(
                    "final_visual_verification_required: draw/annotation steps were executed; capture and visually verify a fresh screenshot before reporting done:true"
                        .to_string(),
                );
            }
            let (desktop_hints, desktop_icon_pairs) = build_desktop_icons_hint(
                &snapshot.observation,
                &active_instruction,
                analysis.observation_plan.need_desktop_icons,
                &mut cached_desktop_icons,
                &mut cached_taskbar_items,
                observer.uia_client(),
            )
            .await;
            recent_window.extend(desktop_hints);
            // Surface resolved app/browser strictly via `ctx.preprocess` (no duplicate recent_results lines).
            let pre_resolved_browser =
                resolved_browser_info
                    .as_ref()
                    .map(|browser| PreResolvedBrowser {
                        name: browser.name.clone(),
                        executable: browser.executable.to_string_lossy().into_owned(),
                        supports_cdp: browser.supports_cdp,
                        is_default: browser.is_default,
                    });
            let pre_resolved_app = if let Some((win_id, ref win_title, _)) = resolved_app_open_win {
                Some(PreResolvedApp {
                    name: win_title.clone(),
                    aumid: None,
                    window_id: Some(win_id.0 as i64),
                    already_open: true,
                })
            } else {
                resolved_app_start_entry
                    .as_ref()
                    .map(|entry| PreResolvedApp {
                        name: entry.name.clone(),
                        aumid: Some(entry.aumid.clone()),
                        window_id: None,
                        already_open: false,
                    })
            };
            if analysis.requires_annotation {
                let style_tag = match analysis.annotation_style {
                    AnnotationStyle::NumberedSteps => "numbered_steps",
                    AnnotationStyle::CalloutText => "callout_text",
                    _ => "highlight_target",
                };
                recent_window.push(format!(
                    "required_tool: MUST call annotate_screen (clear:false, style={style_tag})"
                ));
            }
            if let Some(paths_hint) = &config.user_paths_hint
                && !paths_hint.trim().is_empty()
            {
                recent_window.push(format!("user_paths_hint: {paths_hint}"));
            }
            if snapshot.browser.is_none()
                && let Some(browser) = &resolved_browser_info
                && browser.supports_cdp
            {
                let cdp_args = build_browser_launch_args(
                    &browser.executable,
                    true,
                    config,
                    None,
                    Some(&active_instruction),
                );
                if !cdp_args.is_empty()
                    && let Ok(args_json) = serde_json::to_string(&cdp_args)
                {
                    recent_window.push(format!("optional_browser_launch_args: {args_json}"));
                }
            }

            let mut raw_snapshot_for_diff = snapshot
                .screenshot
                .take()
                .map(|f| (Arc::new(f), snapshot.frame_origin));
            let mut is_zoomed_roi_frame = false;
            if let Some(roi) = active_look_region
                && let Some((ref raw_f, raw_orig)) = raw_snapshot_for_diff
                && let Some((cropped, cropped_origin)) = crop_physical_roi(raw_f, raw_orig, roi)
            {
                raw_snapshot_for_diff = Some((Arc::new(cropped), cropped_origin));
                is_zoomed_roi_frame = true;
            } else if was_overlay_verify_turn
                && let Some(ui) = overlay
                && let Some(vb) = ui.verification_bounds()
                && !ui.last_render_report().is_some_and(|r| r.has_spotlight)
                && let Some((ref raw_f, raw_orig)) = raw_snapshot_for_diff
            {
                // Token-saving overlay verification ROI crop: pad drawn area by 140 px for context;
                // only crop when strictly under 60% of the captured frame so nothing important is clipped.
                let pad = 140i32;
                let frame_r = Rect {
                    left: raw_orig.x,
                    top: raw_orig.y,
                    right: raw_orig
                        .x
                        .saturating_add(i32::try_from(raw_f.width).unwrap_or(0)),
                    bottom: raw_orig
                        .y
                        .saturating_add(i32::try_from(raw_f.height).unwrap_or(0)),
                };
                let padded = Rect {
                    left: vb.left.saturating_sub(pad).max(frame_r.left),
                    top: vb.top.saturating_sub(pad).max(frame_r.top),
                    right: vb.right.saturating_add(pad).min(frame_r.right),
                    bottom: vb.bottom.saturating_add(pad).min(frame_r.bottom),
                };
                let frame_area =
                    i64::from(frame_r.width().max(1)) * i64::from(frame_r.height().max(1));
                let padded_area =
                    i64::from(padded.width().max(0)) * i64::from(padded.height().max(0));
                if padded.width() >= 160
                    && padded.height() >= 120
                    && padded_area * 100 < frame_area * 60
                    && let Some((cropped, cropped_origin)) =
                        crop_physical_roi(raw_f, raw_orig, padded)
                {
                    raw_snapshot_for_diff = Some((Arc::new(cropped), cropped_origin));
                    is_zoomed_roi_frame = true;
                    recent_window.push(format!(
                        "overlay_verify_crop: [{},{}..{},{}] (annotations temporarily unmasked; notch/buttons/Y-N stay hidden)",
                        padded.left, padded.top, padded.right, padded.bottom
                    ));
                }
            }
            let uia_canvas_surface = detect_uia_canvas_surface(&snapshot.observation);
            let detected_canvas_roi = resolve_canvas_candidate_rect(
                &snapshot.observation,
                snapshot.browser.as_ref(),
                raw_snapshot_for_diff.as_ref().map(|(f, _)| &**f),
                snapshot.frame_origin,
            );
            let live_cursor = cursor_position().ok();

            if let Some((after_frame, _)) = raw_snapshot_for_diff.as_ref()
                && let Some(prev) = pre_draw_frame.take()
            {
                let roi = prev.roi.or(detected_canvas_roi);
                let diff = compute_ink_change_summary(
                    &prev.frame,
                    prev.origin,
                    after_frame,
                    snapshot.frame_origin,
                    roi,
                );
                let stroke_rep = verify_strokes_against_pixels(
                    &prev.frame,
                    prev.origin,
                    after_frame,
                    snapshot.frame_origin,
                    &prev.compiled_strokes,
                );
                let low_ink = diff.changed_pixels < 48;
                let missing_interiors = stroke_rep.total_strokes >= 2
                    && stroke_rep.strokes_with_interior_ink * 2 < stroke_rep.total_strokes;
                if low_ink || missing_interiors {
                    ink_verification_blocked = true;
                    let surface_hint = uia_canvas_surface
                        .as_ref()
                        .and_then(|(lbl, _)| lbl.as_deref())
                        .unwrap_or("none");
                    recent_window.push(format!(
                        "ink_diff_warning: changed_pixels={} strokes_inked={}/{} surface='{}' missing={:?} roi={roi:?}! Curves did NOT render cleanly onto the canvas (wrong non-freehand/select/shape tool or popup/focus issue). Do NOT claim done=true; verify the active freehand drawing tool, clear/undo, and redraw.",
                        diff.changed_pixels,
                        stroke_rep.strokes_with_interior_ink,
                        stroke_rep.total_strokes,
                        surface_hint,
                        stroke_rep.missing_labels,
                    ));
                } else {
                    ink_verification_blocked = false;
                    if let Some(bbox) = diff.changed_bbox {
                        recent_window.push(format!(
                            "ink_diff_verified: {} pixels changed, {}/{} stroke curves inked at screen_bbox=[{},{}..{},{}]. Visually inspect completeness & recognition before setting done=true.",
                            diff.changed_pixels,
                            stroke_rep.strokes_with_interior_ink,
                            stroke_rep.total_strokes,
                            bbox.left,
                            bbox.top,
                            bbox.right,
                            bbox.bottom
                        ));
                    }
                }
            }
            if let Some((Some(label), rect)) = &uia_canvas_surface {
                let rect_txt = rect
                    .map(|r| format!("[{},{}..{},{}]", r.left, r.top, r.right, r.bottom))
                    .unwrap_or_else(|| "none".to_string());
                recent_window.push(format!(
                    "active_canvas_info: label=\"{label}\" rect={rect_txt}"
                ));
            }
            if let Some(pt) = live_cursor {
                recent_window.push(format!("mouse_cursor: ({},{})", pt.x, pt.y));
            }
            if let Some((frame, origin)) = raw_snapshot_for_diff.as_ref() {
                recent_window.push(format!(
                    "screen_frame: origin=({},{}) size={}x{}",
                    origin.x, origin.y, frame.width, frame.height
                ));
            }
            if let Some(roi) = detected_canvas_roi {
                recent_window.push(format!(
                    "canvas_candidate: [{},{}..{},{}]",
                    roi.left, roi.top, roi.right, roi.bottom
                ));
            }
            let active_proc_name = snapshot
                .observation
                .target_window
                .as_ref()
                .or(snapshot.observation.active_window.as_ref())
                .and_then(|w| w.process_name.clone());

            let mut reused_cached_som: Option<(Vec<CompactSomMark>, Vec<UiSection>)> = None;
            let mut skip_unchanged_screenshot = false;
            let raw_diff_thumb = if is_zoomed_roi_frame {
                None
            } else {
                raw_snapshot_for_diff
                    .as_ref()
                    .map(|(raw_f, _)| downscale_frame_for_vlm(raw_f, 480))
            };
            let mut frame_change_ratio: Option<f64> = None;
            let mut turn_dirty_bbox: Option<Rect> = None;
            if let Some((_, raw_origin)) = &raw_snapshot_for_diff
                && let Some((thumb, dsx, dsy)) = &raw_diff_thumb
            {
                if let Some(prev) = prev_frame_cache.as_ref() {
                    let (diff, diff_bbox) = compute_frame_diff_bbox(&prev.frame, thumb);
                    frame_change_ratio = Some(diff.change_ratio);
                    if !diff.dimension_changed
                        && *raw_origin == prev.origin
                        && diff.change_ratio < 0.0005
                    {
                        let may_omit = last_full_frame_sent
                            && !force_vision_this_turn
                            && !visual_verification_required
                            && !overlay_verification_pending;
                        if may_omit {
                            skip_unchanged_screenshot = true;
                            recent_window.push(
                                "screen_delta: unchanged_since_last_turn (screenshot omitted; prior frame still valid)"
                                    .to_string(),
                            );
                        } else {
                            recent_window
                                .push("screen_delta: unchanged_since_last_turn".to_string());
                        }
                        reused_cached_som = Some((prev.som_marks.clone(), prev.sections.clone()));
                    } else if let Some(bbox) = diff_bbox {
                        let abs_l = raw_origin
                            .x
                            .saturating_add((f64::from(bbox.left) * *dsx).floor() as i32);
                        let abs_t = raw_origin
                            .y
                            .saturating_add((f64::from(bbox.top) * *dsy).floor() as i32);
                        let abs_r = raw_origin
                            .x
                            .saturating_add((f64::from(bbox.right) * *dsx).ceil() as i32);
                        let abs_b = raw_origin
                            .y
                            .saturating_add((f64::from(bbox.bottom) * *dsy).ceil() as i32);
                        turn_dirty_bbox = Some(Rect {
                            left: abs_l,
                            top: abs_t,
                            right: abs_r,
                            bottom: abs_b,
                        });
                        recent_window.push(format!(
                            "screen_delta: changed_rect=[{abs_l},{abs_t}..{abs_r},{abs_b}] ({:.1}%)",
                            diff.change_ratio * 100.0
                        ));
                    }
                }
            }

            // Universal Implicit Post-Action Diff: always tell even weak models whether the last
            // modifying action actually changed windows, focus, value, DOM, or pixels.
            if let (Some(prev_st), Some(act_desc)) =
                (last_action_state.take(), last_modifying_summary.take())
            {
                let cur_win = snapshot
                    .observation
                    .target_window
                    .as_ref()
                    .or(snapshot.observation.active_window.as_ref())
                    .map(|w| w.id);
                let cur_focus_rid = snapshot
                    .observation
                    .focused_element
                    .as_ref()
                    .map(|e| e.runtime_id.clone())
                    .unwrap_or_default();
                let cur_focus_val = snapshot
                    .observation
                    .focused_element
                    .as_ref()
                    .and_then(|e| e.value.clone());
                let cur_url = snapshot.browser.as_ref().map(|b| b.url.clone());
                let cur_dom_n = snapshot.browser.as_ref().map_or(0, |b| b.elements.len());
                let px_pct = frame_change_ratio.unwrap_or(0.0) * 100.0;
                let win_changed = cur_win != prev_st.win;
                let focus_changed =
                    cur_focus_rid != prev_st.focus_rid || cur_focus_val != prev_st.focus_val;
                let dom_changed = cur_url != prev_st.url || cur_dom_n != prev_st.dom_count;
                let px_changed = frame_change_ratio.is_some_and(|r| r >= 0.001);
                if win_changed {
                    no_change_streak = 0;
                    recent_window.push(format!(
                        "EFFECT: {act_desc} -> WINDOW_CHANGED ({px_pct:.1}% px)"
                    ));
                } else if dom_changed {
                    no_change_streak = 0;
                    recent_window.push(format!(
                        "EFFECT: {act_desc} -> DOM_CHANGED ({px_pct:.1}% px)"
                    ));
                } else if focus_changed {
                    no_change_streak = 0;
                    recent_window.push(format!(
                        "EFFECT: {act_desc} -> FOCUS_CHANGED ({px_pct:.1}% px)"
                    ));
                } else if px_changed {
                    no_change_streak = 0;
                    recent_window.push(format!(
                        "EFFECT: {act_desc} -> PIXELS_CHANGED ({px_pct:.1}% px)"
                    ));
                } else {
                    no_change_streak = no_change_streak.saturating_add(1);
                    recent_window.push(format!(
                        "EFFECT: {act_desc} -> NO_CHANGE ({px_pct:.2}% px, same focus, dom unchanged). Element may be disabled, occluded, or requires double-click."
                    ));
                    if observer.vision_enabled() {
                        next_turn_needs_vision = true;
                        if no_change_streak >= 2 {
                            // Two-stage crop-and-zoom escalation on repeated misses (no local grounder).
                            skip_unchanged_screenshot = false;
                        }
                    }
                }
            }

            let mut ctx = build_compact_context_with_analysis(
                &active_instruction,
                &analysis,
                &snapshot.observation,
                &recent_window,
                config.max_uia_elements,
                None,
            );
            if let Some(br) = &snapshot.browser {
                ctx = ctx.with_browser(to_compact_browser(br));
            }
            let cached_icon_labels = match (
                raw_snapshot_for_diff.is_some()
                    && config.som_enabled
                    && reused_cached_som.is_none(),
                active_proc_name.as_deref(),
            ) {
                (true, Some(proc_name)) => {
                    let mem_opt = icon_memory.get_or_insert_with(|| {
                        config
                            .data_dir
                            .as_deref()
                            .and_then(|dir| MemoryStore::open(&dir.join("seadive.db")).ok())
                    });
                    mem_opt
                        .as_ref()
                        .and_then(|mem| mem.lookup_icon_labels(proc_name, 48).ok())
                        .unwrap_or_default()
                }
                _ => Vec::new(),
            };
            let mut vlm_scale = (1.0f64, 1.0f64);
            let mut som_ms = 0u64;
            let mut ocr_ms = 0u64;
            let mut icon_detect_ms = 0u64;
            let mut encode_ms = 0u64;
            let mut pending_scaled_frame: Option<(
                seadive_core::CapturedFrame,
                ScreenPoint,
                f64,
                f64,
            )> = None;
            let high_detail_vision = is_zoomed_roi_frame
                || analysis.requires_drawing
                || analysis.requires_annotation
                || ink_verification_blocked
                || no_change_streak >= 1
                || consecutive_failed_turns >= 1;
            // Default low-res vision (`768px` / JPEG `0.68` / `detail="low"`) on routine turns;
            // escalate to `1568px` / `0.85` / `detail="high"` on tight crops, drawing, or any miss/failure.
            let vlm_max_edge: u32 = if high_detail_vision { 1568 } else { 768 };
            let browser_has_rich_dom = snapshot
                .browser
                .as_ref()
                .is_some_and(|b| b.elements.len() >= 6);
            let uia_has_rich_controls = ctx
                .elements
                .iter()
                .filter(|e| !e.name.trim().is_empty())
                .count()
                >= 10;
            // Skip costly Windows OCR (~180ms) + icon_detect ONNX (~75ms) on healthy turns where
            // structured browser DOM or UIA already exposes labeled interactive controls; always
            // run SoM after any no-change or failure turn.
            let run_som_this_turn = config.som_enabled
                && (high_detail_vision
                    || force_vision_this_turn
                    || no_change_streak >= 1
                    || consecutive_failed_turns >= 1
                    || (!browser_has_rich_dom && !uia_has_rich_controls));
            if let Some((raw_f, raw_orig)) = raw_snapshot_for_diff.as_ref() {
                let mut pre_scaled: Option<(seadive_core::CapturedFrame, f64, f64)> = None;
                if run_som_this_turn {
                    if let Some((cached_marks, cached_sections)) = reused_cached_som {
                        if !cached_marks.is_empty() {
                            ctx.som_marks = cached_marks;
                        }
                        if !cached_sections.is_empty() {
                            ctx.sections = cached_sections;
                        }
                    } else {
                        let som_started = Instant::now();
                        let frame_shared = Arc::clone(raw_f);
                        let origin = *raw_orig;
                        let data_dir = config.data_dir.clone();
                        let mut sess_slot = icon_session.take();
                        let labels_for_som = cached_icon_labels;
                        let edge = vlm_max_edge;
                        // Run frame downscaling concurrently with OCR/ONNX SoM grounding.
                        let enriched = tokio::task::spawn_blocking(move || {
                            let (scale_res, ocr_elapsed, icon_elapsed) =
                                std::thread::scope(|scope| {
                                    let fs = &frame_shared;
                                    let downscale_handle =
                                        scope.spawn(move || downscale_frame_for_vlm(fs, edge));
                                    let (_, ocr_t, icon_t) = enrich_context_with_som_shared_timed(
                                        &mut ctx,
                                        fs,
                                        origin,
                                        data_dir.as_deref(),
                                        &mut sess_slot,
                                        &labels_for_som,
                                    );
                                    (downscale_handle.join().ok(), ocr_t, icon_t)
                                });
                            (ctx, sess_slot, scale_res, ocr_elapsed, icon_elapsed)
                        })
                        .await
                        .map_err(|e| AgentError::Failure {
                            class: FailureClass::Fatal,
                            detail: format!("SoM grounding task panicked: {e}"),
                        });
                        som_ms = som_started.elapsed().as_millis() as u64;
                        match enriched {
                            Ok((
                                updated_ctx,
                                updated_sess,
                                scale_res,
                                ocr_elapsed,
                                icon_elapsed,
                            )) => {
                                ctx = updated_ctx;
                                icon_session = updated_sess;
                                pre_scaled = scale_res;
                                ocr_ms = ocr_elapsed;
                                icon_detect_ms = icon_elapsed;
                            }
                            Err(err) => {
                                return AgentLoopReport {
                                    task_id,
                                    final_state: TaskState::Failed,
                                    summary,
                                    turns_executed: turn.saturating_sub(1),
                                    steps: all_steps,
                                    audit: all_audit,
                                    error: Some(err.to_string()),
                                };
                            }
                        }
                    }
                }
                if skip_unchanged_screenshot {
                    // Unchanged full frame was already sent on a prior turn; keep SoM marks and
                    // skip re-encoding/uploading duplicate image bytes.
                    ctx.screenshot = None;
                } else {
                    if let Some((thumb, _, _)) = raw_diff_thumb {
                        prev_frame_cache = Some(PrevFrameCache {
                            frame: thumb,
                            origin: *raw_orig,
                            som_marks: ctx.som_marks.clone(),
                            sections: ctx.sections.clone(),
                        });
                    }
                    let (scaled, sx, sy) = match pre_scaled {
                        Some(res) => res,
                        None => downscale_frame_for_vlm(raw_f, vlm_max_edge),
                    };
                    vlm_scale = (sx, sy);
                    // Defer SoM badge painting until persistent element IDs are assigned below so
                    // badge numbers on the image always match `som_marks[i].id`.
                    pending_scaled_frame = Some((scaled, *raw_orig, sx, sy));
                    if is_zoomed_roi_frame {
                        last_full_frame_sent = false;
                        ctx.recent_results.push(format!(
                            "zoomed_roi: origin=({},{}) size={}x{} (1:1 physical virtual-screen pixels)",
                            raw_orig.x, raw_orig.y, raw_f.width, raw_f.height
                        ));
                    } else {
                        last_full_frame_sent = true;
                    }
                }
            }
            if vlm_scale.0 > 1.001 || vlm_scale.1 > 1.001 {
                ctx.recent_results.push(format!(
                    "vlm_image_downscaled: scale=({:.2}x,{:.2}y); coordinates in som_marks/sections/rulers remain 1:1 physical virtual-screen pixels",
                    vlm_scale.0, vlm_scale.1
                ));
            }
            let desktop_icon_refs: Vec<(&str, Rect)> = desktop_icon_pairs
                .iter()
                .map(|(n, r)| (n.as_str(), *r))
                .collect();
            let mut final_pre = ground_prompt(
                &analysis,
                &ctx.windows,
                &ctx.elements,
                &ctx.som_marks,
                ctx.browser.as_ref(),
                &desktop_icon_refs,
                &ctx.sections,
            );
            final_pre.resolved_app = pre_resolved_app;
            final_pre.resolved_browser = pre_resolved_browser;
            if final_pre.suppress_vision_for_confident_uia {
                suppress_next_vision = true;
            }
            ctx = ctx.with_preprocess(final_pre.clone());
            // Wire anchored hybrid diffs with append-only frozen baseline prefix for 80-90% KV cache hits.
            let mut wire_ctx =
                element_anchor.assign_ids_and_build_wire_context(&mut ctx, no_change_streak == 0);
            wire_ctx.high_detail_vision = high_detail_vision;
            // Consumed only when ThinkingMode::Auto is configured; fixed modes stay untouched.
            wire_ctx.escalate_thinking =
                high_detail_vision || no_change_streak >= 1 || consecutive_failed_turns >= 1;
            if !wire_ctx.is_diff {
                prior_turn_messages.clear();
                let baseline_txt =
                    seadive_intelligence::format_compact_prompt_context("plan_turn", &wire_ctx);
                prior_turn_messages.push(baseline_txt);
            } else {
                wire_ctx.prior_turn_messages = prior_turn_messages.clone();
                if prior_turn_messages.len() < 5 {
                    let diff_txt =
                        seadive_intelligence::format_compact_prompt_context("plan_turn", &wire_ctx);
                    prior_turn_messages.push(diff_txt);
                }
            }
            if let Some((mut scaled, raw_orig, sx, sy)) = pending_scaled_frame {
                // Tier 3: Dirty-crop vision on follow-up turns when < 40% of desktop pixels changed.
                let cropped_dirty = if !high_detail_vision
                    && last_full_frame_sent
                    && let Some(db) = turn_dirty_bbox
                    && db.is_valid()
                    && (db.width() as u64).saturating_mul(db.height() as u64) * 10
                        < (scaled.width as u64)
                            .saturating_mul(sx as u64)
                            .saturating_mul(scaled.height as u64)
                            .saturating_mul(sy as u64)
                            .saturating_mul(4)
                {
                    let pad = 32;
                    let local_l = ((db.left - raw_orig.x - pad).max(0) as f64 / sx).floor() as i32;
                    let local_t = ((db.top - raw_orig.y - pad).max(0) as f64 / sy).floor() as i32;
                    let local_r = ((db.right - raw_orig.x + pad) as f64 / sx).ceil() as i32;
                    let local_b = ((db.bottom - raw_orig.y + pad) as f64 / sy).ceil() as i32;
                    let clamped = Rect {
                        left: local_l.clamp(0, scaled.width as i32),
                        top: local_t.clamp(0, scaled.height as i32),
                        right: local_r.clamp(0, scaled.width as i32),
                        bottom: local_b.clamp(0, scaled.height as i32),
                    };
                    (clamped.width() >= 64 && clamped.height() >= 48).then_some(clamped)
                } else {
                    None
                };
                if !ctx.som_marks.is_empty() {
                    paint_som_marks_scaled_in_place(&mut scaled, raw_orig, &ctx.som_marks, sx, sy);
                }
                paint_vision_telemetry_grid_scaled_in_place(
                    &mut scaled,
                    raw_orig,
                    live_cursor,
                    detected_canvas_roi,
                    sx,
                    sy,
                );
                let frame_to_encode = if let Some(cr) = cropped_dirty {
                    let w = cr.width() as u32;
                    let h = cr.height() as u32;
                    let src_stride = (scaled.width as usize) * 4;
                    let dst_stride = (w as usize) * 4;
                    let mut pixels = Vec::with_capacity(dst_stride * (h as usize));
                    for y in cr.top..cr.bottom {
                        let off = (y as usize) * src_stride + (cr.left as usize) * 4;
                        pixels.extend_from_slice(&scaled.bgra_pixels[off..off + dst_stride]);
                    }
                    wire_ctx.recent_results.push(format!(
                        "[DIRTY_CROP {},{},{}x{}]",
                        raw_orig.x + (f64::from(cr.left) * sx) as i32,
                        raw_orig.y + (f64::from(cr.top) * sy) as i32,
                        (f64::from(w) * sx) as i32,
                        (f64::from(h) * sy) as i32
                    ));
                    seadive_core::CapturedFrame {
                        width: w,
                        height: h,
                        bgra_pixels: pixels,
                    }
                } else {
                    scaled
                };
                let enc_started = Instant::now();
                let jpeg_quality = if high_detail_vision { 0.85 } else { 0.68 };
                let encoded = tokio::task::spawn_blocking(move || {
                    let jpg =
                        seadive_windows::encode_frame_jpeg_bytes(&frame_to_encode, jpeg_quality);
                    (frame_to_encode, jpg)
                })
                .await
                .ok();
                encode_ms = enc_started.elapsed().as_millis() as u64;
                if let Some((frame_back, jpg_res)) = encoded {
                    if let Ok(bytes) = jpg_res {
                        wire_ctx.encoded_image = Some(seadive_intelligence::EncodedFrameImage {
                            mime_type: "image/jpeg",
                            bytes,
                        });
                    }
                    // Retain the scaled/cropped frame metadata for callers/tests inspecting
                    // `ctx.screenshot`; `OpenAiProvider` prefers `encoded_image` on the wire.
                    wire_ctx.screenshot = Some(frame_back);
                }
            }
            let observe_ms = observe_started.elapsed().as_millis() as u64;

            // Re-check pause/steering that arrived during observation/SoM before calling the LLM.
            match control.wait_if_paused_or_steered().await {
                Ok(true) => {
                    match self
                        .consume_pending_steering(
                            task_id,
                            &mut turn_notes,
                            executor,
                            approver,
                            control,
                            &mut all_steps,
                            &mut all_audit,
                            sink,
                        )
                        .await
                    {
                        Ok(Some(new_goal)) => apply_steer_reset!(new_goal),
                        Ok(None) => {}
                        Err(err_msg) => {
                            return AgentLoopReport {
                                task_id,
                                final_state: TaskState::Cancelled,
                                summary,
                                turns_executed: turn.saturating_sub(1),
                                steps: all_steps,
                                audit: all_audit,
                                error: Some(err_msg),
                            };
                        }
                    }
                    if max_turns > 0
                        && turn >= turn_budget
                        && turn_budget < max_turns + max_turn_budget_extensions
                    {
                        turn_budget += 1;
                    }
                    turn += 1;
                    continue;
                }
                Ok(false) => {}
                Err(RuntimeError::Cancelled) => {
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Cancelled,
                        summary,
                        turns_executed: turn.saturating_sub(1),
                        steps: all_steps,
                        audit: all_audit,
                        error: Some("task cancelled".to_string()),
                    };
                }
                Err(err) => {
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Failed,
                        summary,
                        turns_executed: turn.saturating_sub(1),
                        steps: all_steps,
                        audit: all_audit,
                        error: Some(err.to_string()),
                    };
                }
            }

            emit(AgentEvent::Planning { turn });
            let plan_start = Instant::now();
            let plan_res = tokio::select! {
                biased;
                res = provider.plan_turn(&wire_ctx, cancel) => Some(res),
                () = async {
                    while !control.has_pending_steering() && !control.is_cancelled() {
                        control.wait_for_interrupt().await;
                        if control.is_paused() && !control.has_pending_steering() && !control.is_cancelled() {
                            // Yield briefly instead of cancelling on transient speech onset / pause.
                            tokio::time::sleep(Duration::from_millis(25)).await;
                        }
                    }
                } => None,
            };
            let mut turn_plan = match plan_res {
                None => {
                    if control.is_cancelled() {
                        return AgentLoopReport {
                            task_id,
                            final_state: TaskState::Cancelled,
                            summary,
                            turns_executed: turn.saturating_sub(1),
                            steps: all_steps,
                            audit: all_audit,
                            error: Some("task cancelled".to_string()),
                        };
                    }
                    match self
                        .consume_pending_steering(
                            task_id,
                            &mut turn_notes,
                            executor,
                            approver,
                            control,
                            &mut all_steps,
                            &mut all_audit,
                            sink,
                        )
                        .await
                    {
                        Ok(Some(new_goal)) => apply_steer_reset!(new_goal),
                        Ok(None) => {}
                        Err(err_msg) => {
                            return AgentLoopReport {
                                task_id,
                                final_state: TaskState::Cancelled,
                                summary,
                                turns_executed: turn.saturating_sub(1),
                                steps: all_steps,
                                audit: all_audit,
                                error: Some(err_msg),
                            };
                        }
                    }
                    if max_turns > 0
                        && turn >= turn_budget
                        && turn_budget < max_turns + max_turn_budget_extensions
                    {
                        turn_budget += 1;
                    }
                    turn += 1;
                    continue;
                }
                Some(Ok(p)) => {
                    invalid_plan_retries = 0;
                    p
                }
                Some(Err(err @ IntelligenceError::InvalidModelResponse { .. }))
                    if invalid_plan_retries < 2 && !cancel.is_cancelled() =>
                {
                    invalid_plan_retries += 1;
                    let reason = err.to_string();
                    tracing::warn!(%task_id, turn, retry = invalid_plan_retries, %reason, "retrying after invalid model response");
                    emit(AgentEvent::Retrying {
                        turn,
                        reason: reason.clone(),
                    });
                    turn_notes.push(format!(
                        "turn {turn} invalid plan rejected ({reason}); return ONLY valid JSON matching the schema with exact action names and valid JSON escaping"
                    ));
                    if max_turns > 0
                        && turn >= turn_budget
                        && turn_budget < max_turns + max_turn_budget_extensions
                    {
                        turn_budget += 1;
                    }
                    turn += 1;
                    continue;
                }
                Some(Err(err)) => {
                    let final_state = if matches!(err, IntelligenceError::Cancelled) {
                        TaskState::Cancelled
                    } else {
                        TaskState::Failed
                    };
                    return AgentLoopReport {
                        task_id,
                        final_state,
                        summary,
                        turns_executed: turn.saturating_sub(1),
                        steps: all_steps,
                        audit: all_audit,
                        error: Some(err.to_string()),
                    };
                }
            };
            let model_latency_ms = plan_start.elapsed().as_millis() as u64;
            let turn_usage = provider.take_last_turn_usage().unwrap_or_default();
            let mut stage_timings = observer.take_last_observe_timings().unwrap_or_default();
            stage_timings.total_observe_ms = observe_ms;
            stage_timings.ocr_ms = ocr_ms;
            stage_timings.icon_detect_ms = icon_detect_ms;
            stage_timings.som_ms = som_ms;
            stage_timings.encode_ms = encode_ms;
            stage_timings.dirty_crop_used = wire_ctx
                .recent_results
                .iter()
                .any(|r| r.starts_with("[DIRTY_CROP "));
            stage_timings.frame_unchanged_skipped = skip_unchanged_screenshot;
            emit(AgentEvent::ObserveBreakdown {
                turn,
                timings: stage_timings,
            });
            emit(AgentEvent::TurnTelemetry {
                turn,
                observe_ms,
                som_ms,
                encode_ms,
                usage: turn_usage,
            });

            // Check if the user paused or steered while waiting for the model response.
            match control.wait_if_paused_or_steered().await {
                Ok(true) => {
                    match self
                        .consume_pending_steering(
                            task_id,
                            &mut turn_notes,
                            executor,
                            approver,
                            control,
                            &mut all_steps,
                            &mut all_audit,
                            sink,
                        )
                        .await
                    {
                        Ok(Some(new_goal)) => apply_steer_reset!(new_goal),
                        Ok(None) => {}
                        Err(err_msg) => {
                            return AgentLoopReport {
                                task_id,
                                final_state: TaskState::Cancelled,
                                summary,
                                turns_executed: turn.saturating_sub(1),
                                steps: all_steps,
                                audit: all_audit,
                                error: Some(err_msg),
                            };
                        }
                    }
                    turn += 1;
                    if max_turns > 0 && turn_budget < max_turns + max_turn_budget_extensions {
                        turn_budget += 1;
                    }
                    continue;
                }
                Ok(false) => {}
                Err(RuntimeError::Cancelled) => {
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Cancelled,
                        summary,
                        turns_executed: turn.saturating_sub(1),
                        steps: all_steps,
                        audit: all_audit,
                        error: Some("task cancelled".to_string()),
                    };
                }
                Err(err) => {
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Failed,
                        summary,
                        turns_executed: turn.saturating_sub(1),
                        steps: all_steps,
                        audit: all_audit,
                        error: Some(err.to_string()),
                    };
                }
            }

            if control.has_pending_steering() || control.is_cancelled() {
                if control.is_cancelled() {
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Cancelled,
                        summary,
                        turns_executed: turn.saturating_sub(1),
                        steps: all_steps,
                        audit: all_audit,
                        error: Some("task cancelled".to_string()),
                    };
                }
                turn += 1;
                continue;
            }
            summary = turn_plan.summary.clone();
            resolve_element_id_targets(&mut turn_plan.steps, &ctx, &snapshot.observation);
            emit(AgentEvent::Planned {
                turn,
                done: turn_plan.done,
                summary: summary.clone(),
                display_text: turn_plan.display_text.clone(),
                step_count: turn_plan.steps.len(),
                model_latency_ms,
            });

            let plan_sig = plan_signature(&turn_plan.steps);
            let same_plan_and_context =
                previous_plan_sig == Some(plan_sig) && previous_context_sig == Some(context_sig);
            repeated_plan_runs = if same_plan_and_context {
                repeated_plan_runs.saturating_add(1)
            } else {
                0
            };
            previous_plan_sig = Some(plan_sig);
            previous_context_sig = Some(context_sig);
            if repeated_plan_runs.saturating_add(1) >= STUCK_PLAN_REPEAT_TURNS
                && !turn_plan.done
                && !turn_plan.blocked
                && !turn_plan.steps.is_empty()
            {
                return AgentLoopReport {
                    task_id,
                    final_state: TaskState::Failed,
                    summary,
                    turns_executed: turn,
                    steps: all_steps,
                    audit: all_audit,
                    error: Some(format!(
                        "stopped after {} identical plans with unchanged context and no progress",
                        repeated_plan_runs + 1
                    )),
                };
            }
            if turn_plan.done || !turn_plan.steps.is_empty() {
                consecutive_vision_requests = 0;
            }
            const MAX_CONSECUTIVE_OBSERVE_ONLY_TURNS: usize = 5;
            let observe_only_turn = !turn_plan.done
                && !turn_plan.blocked
                && !turn_plan.steps.is_empty()
                && turn_plan.steps.iter().all(|s| {
                    matches!(
                        s.action,
                        ActionKind::Observe { .. }
                            | ActionKind::LookAtRegion { .. }
                            | ActionKind::Wait { .. }
                    )
                });
            if observe_only_turn {
                consecutive_observe_only_turns = consecutive_observe_only_turns.saturating_add(1);
                if consecutive_observe_only_turns >= MAX_CONSECUTIVE_OBSERVE_ONLY_TURNS {
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Failed,
                        summary,
                        turns_executed: turn,
                        steps: all_steps,
                        audit: all_audit,
                        error: Some(format!(
                            "stopped after {consecutive_observe_only_turns} consecutive observe/look_at_region turns without acting"
                        )),
                    };
                }
                if consecutive_observe_only_turns >= 3 {
                    turn_notes.push(format!(
                        "observation_loop_warning: {consecutive_observe_only_turns} consecutive observe/look_at_region turns without acting (only one look_at_region applies per turn) — act NOW using the coordinates already visible, or set blocked:true if the target is absent"
                    ));
                }
            } else if !turn_plan.steps.is_empty() || turn_plan.done {
                consecutive_observe_only_turns = 0;
            }
            if !plan_has_visual_annotation(&turn_plan.steps)
                && verification_screenshot_available
                && !ink_verification_blocked
            {
                visual_verification_confirmed = true;
            }

            if turn_plan.blocked {
                let reason = summary.trim();
                return AgentLoopReport {
                    task_id,
                    final_state: TaskState::Failed,
                    summary: summary.clone(),
                    turns_executed: turn,
                    steps: all_steps,
                    audit: all_audit,
                    error: Some(if reason.is_empty() {
                        "model reported the task is blocked without a reason".to_string()
                    } else {
                        format!("model reported the task is blocked: {reason}")
                    }),
                };
            }

            if let Some(question) = turn_plan
                .question
                .as_deref()
                .map(str::trim)
                .filter(|q| !q.is_empty())
            {
                emit(AgentEvent::Question {
                    text: question.to_string(),
                });
                if config.stdin_prompts {
                    let prompt =
                        format!("Seadive question: {question}\nYour answer (empty to skip): ");
                    let stdin_res = tokio::select! {
                        biased;
                        () = cancel.cancelled() => {
                            return AgentLoopReport {
                                task_id,
                                final_state: TaskState::Cancelled,
                                summary,
                                turns_executed: turn,
                                steps: all_steps,
                                audit: all_audit,
                                error: Some("task cancelled".to_string()),
                            };
                        }
                        res = tokio::task::spawn_blocking(move || read_stdin_answer(&prompt)) => {
                            res.unwrap_or_else(|e| Err(format!("stdin prompt task failed: {e}")))
                        }
                    };
                    match stdin_res {
                        Ok(answer) => {
                            if cancel.is_cancelled() {
                                return AgentLoopReport {
                                    task_id,
                                    final_state: TaskState::Cancelled,
                                    summary,
                                    turns_executed: turn,
                                    steps: all_steps,
                                    audit: all_audit,
                                    error: Some("task cancelled".to_string()),
                                };
                            }
                            turn_notes.push(format!("asked_user: {question}"));
                            if answer.is_empty() {
                                turn_notes.push("asked_user: (no answer provided)".to_string());
                            } else {
                                turn_notes.push(format!("user_answer: {answer}"));
                            }
                            turn += 1;
                            if max_turns > 0 && turn_budget < max_turns + max_turn_budget_extensions
                            {
                                turn_budget += 1;
                            }
                            continue;
                        }
                        Err(err) => {
                            return AgentLoopReport {
                                task_id,
                                final_state: TaskState::Failed,
                                summary,
                                turns_executed: turn,
                                steps: all_steps,
                                audit: all_audit,
                                error: Some(format!(
                                    "AI requested clarification: {question} ({err})"
                                )),
                            };
                        }
                    }
                }
                if !config.interactive_steering {
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Failed,
                        summary,
                        turns_executed: turn,
                        steps: all_steps,
                        audit: all_audit,
                        error: Some(format!(
                            "AI requested clarification: {question} (re-run with a more specific prompt or use the interactive UI)"
                        )),
                    };
                }
                control.pause();
                if let Some(ui) = overlay {
                    ui.show(OverlayCue {
                        title: "Question".to_string(),
                        message: question.to_string(),
                        hint: Some(
                            "Type or speak your answer, then Enter | Esc x2 abort".to_string(),
                        ),
                        intent: OverlayIntent::UserQuestion,
                        step_progress: Some((
                            u32::try_from(turn).unwrap_or(u32::MAX),
                            u32::try_from(turn_budget).unwrap_or(u32::MAX),
                        )),
                        targets: Vec::new(),
                        arrows: Vec::new(),
                        animate_typing: true,
                        centered: false,
                        actions: OverlayActions::Dismiss,
                    });
                    emit(AgentEvent::OverlayUpdated { active: true });
                }
                let wait_res = control.wait_if_paused_or_steered().await;
                if let Some(ui) = overlay {
                    ui.clear();
                    overlay_guard.clear_on_drop = true;
                    emit(AgentEvent::OverlayUpdated { active: false });
                }
                match wait_res {
                    Ok(true) => {
                        turn_notes.push(format!("asked_user: {question}"));
                        match self
                            .consume_pending_steering(
                                task_id,
                                &mut turn_notes,
                                executor,
                                approver,
                                control,
                                &mut all_steps,
                                &mut all_audit,
                                sink,
                            )
                            .await
                        {
                            Ok(Some(new_goal)) => apply_steer_reset!(new_goal),
                            Ok(None) => {}
                            Err(err_msg) => {
                                return AgentLoopReport {
                                    task_id,
                                    final_state: TaskState::Cancelled,
                                    summary,
                                    turns_executed: turn,
                                    steps: all_steps,
                                    audit: all_audit,
                                    error: Some(err_msg),
                                };
                            }
                        }
                        turn += 1;
                        if turn_budget < max_turns + max_turn_budget_extensions {
                            turn_budget += 1;
                        }
                        continue;
                    }
                    Ok(false) => {
                        turn_notes.push(format!("asked_user: {question} (resumed)"));
                        if turn_plan.steps.is_empty() && !turn_plan.done {
                            turn += 1;
                            continue;
                        }
                    }
                    Err(RuntimeError::Cancelled) => {
                        return AgentLoopReport {
                            task_id,
                            final_state: TaskState::Cancelled,
                            summary,
                            turns_executed: turn,
                            steps: all_steps,
                            audit: all_audit,
                            error: Some("task cancelled".to_string()),
                        };
                    }
                    Err(err) => {
                        return AgentLoopReport {
                            task_id,
                            final_state: TaskState::Failed,
                            summary,
                            turns_executed: turn,
                            steps: all_steps,
                            audit: all_audit,
                            error: Some(err.to_string()),
                        };
                    }
                }
            }
            if turn_plan.needs_vision && !turn_plan.done && observer.vision_enabled() {
                next_turn_needs_vision = true;
            }
            let has_annotate_action = all_steps
                .iter()
                .chain(turn_plan.steps.iter())
                .any(|s| matches!(s.action, ActionKind::AnnotateScreen { clear: false, .. }));
            let has_draw_action = all_steps.iter().chain(turn_plan.steps.iter()).any(|s| {
                matches!(
                    s.action,
                    ActionKind::Drag { .. } | ActionKind::DrawCanvas { .. }
                )
            });
            if turn_plan.done
                && !turn_plan.blocked
                && ((final_pre.requires_annotation && !has_annotate_action)
                    || (final_pre.requires_drawing && !has_draw_action))
            {
                missing_outcome_rejections += 1;
                if missing_outcome_rejections > 2 {
                    let msg = if final_pre.requires_annotation {
                        "model reported completion without executing required screen annotation"
                    } else {
                        "model reported completion without executing required canvas drag strokes"
                    };
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Failed,
                        summary: summary.clone(),
                        turns_executed: turn,
                        steps: all_steps,
                        audit: all_audit,
                        error: Some(msg.to_string()),
                    };
                }
                let reason = if final_pre.requires_annotation {
                    format!(
                        "turn {turn} rejected: goal requires an on-screen annotation (annotate_screen clear:false) — use `context.preprocess.pre_matched_targets`, `context.som_marks`, `context.sections`, or `desktop_icons` / reveal desktop ([\"win\",\"d\"] + wait 450ms) and emit `annotate_screen`, or set `blocked:true` if absent"
                    )
                } else {
                    format!(
                        "turn {turn} rejected: goal requires drawing on canvas (`draw_canvas`) — inspect screenshot, ensure a freehand drawing tool is selected, and draw cleanly, or set `blocked:true`"
                    )
                };
                turn_notes.push(reason);
                next_turn_needs_vision = observer.vision_enabled();
                if max_turns > 0
                    && turn >= turn_budget
                    && turn_budget < max_turns + max_turn_budget_extensions
                {
                    turn_budget += 1;
                }
                turn += 1;
                continue;
            }
            if turn_plan.steps.is_empty() {
                if turn_plan.done
                    && !turn_plan.blocked
                    && final_pre.requires_drawing
                    && ink_verification_blocked
                {
                    tool_guard_rejections += 1;
                    if tool_guard_rejections > 3 {
                        return AgentLoopReport {
                            task_id,
                            final_state: TaskState::Failed,
                            summary: summary.clone(),
                            turns_executed: turn,
                            steps: all_steps,
                            audit: all_audit,
                            error: Some(
                                "canvas drawing failed visual ink verification (strokes did not render properly)"
                                    .to_string(),
                            ),
                        };
                    }
                    turn_notes.push(format!(
                        "turn {turn} rejected: previous drawing failed ink stroke verification — clear/undo (`ctrl+z` or `ctrl+n`), ensure a freehand pen/pencil/brush tool is active, and redraw cleanly before setting `done:true`"
                    ));
                    next_turn_needs_vision = observer.vision_enabled();
                    if max_turns > 0
                        && turn >= turn_budget
                        && turn_budget < max_turns + max_turn_budget_extensions
                    {
                        turn_budget += 1;
                    }
                    turn += 1;
                    continue;
                }
                if visual_verification_required
                    && !visual_verification_confirmed
                    && (turn_plan.done || !turn_plan.needs_vision)
                {
                    request_final_visual_verification!();
                }
                if turn_plan.needs_vision && !turn_plan.done {
                    consecutive_vision_requests = consecutive_vision_requests.saturating_add(1);
                    if consecutive_vision_requests >= STUCK_VISION_REQUEST_TURNS {
                        return AgentLoopReport {
                            task_id,
                            final_state: TaskState::Failed,
                            summary,
                            turns_executed: turn,
                            steps: all_steps,
                            audit: all_audit,
                            error: Some(format!(
                                "stopped after {consecutive_vision_requests} consecutive vision requests without progress"
                            )),
                        };
                    }
                    if !observer.vision_enabled() {
                        let msg = format!(
                            "{} (Vision capture is OFF — press [F4] in Seadive to enable screenshots and retry)",
                            summary.trim()
                        );
                        return AgentLoopReport {
                            task_id,
                            final_state: TaskState::Failed,
                            summary: summary.clone(),
                            turns_executed: turn,
                            steps: all_steps,
                            audit: all_audit,
                            error: Some(msg),
                        };
                    }
                    turn_notes.push(format!(
                        "turn {turn}: model flagged needs_vision ({summary}); re-observing with screenshot"
                    ));
                    if max_turns > 0
                        && turn >= turn_budget
                        && turn_budget < max_turns + max_turn_budget_extensions
                    {
                        turn_budget += 1;
                    }
                    turn += 1;
                    continue;
                }
                if turn_plan.done
                    && !turn_plan.blocked
                    && pending_close_state
                        == Some(close_state_signature(
                            &snapshot.observation,
                            snapshot.browser.as_ref(),
                        ))
                {
                    close_confirmation_requests += 1;
                    if close_confirmation_requests > MAX_CLOSE_CONFIRMATION_REQUESTS {
                        return AgentLoopReport {
                            task_id,
                            final_state: TaskState::Failed,
                            summary: summary.clone(),
                            turns_executed: turn,
                            steps: all_steps,
                            audit: all_audit,
                            error: Some(format!(
                                "closing action could not be confirmed after {close_confirmation_requests} re-observations (desktop/browser state unchanged)"
                            )),
                        };
                    }
                    turn_notes.push(format!(
                        "turn {turn} needs confirmation: no desktop/browser change was observed after the previous close action, so the target window/tab still appears open. Focus the intended target and retry the close; do not report done:true until the window/tab is actually gone."
                    ));
                    if max_turns > 0
                        && turn >= turn_budget
                        && turn_budget < max_turns + max_turn_budget_extensions
                    {
                        turn_budget += 1;
                    }
                    turn += 1;
                    continue;
                }
                if config.guide_mode
                    && overlay_guard.clear_on_drop
                    && let Some(ui) = overlay
                {
                    ui.show(OverlayCue {
                        title: "Guide Complete".to_string(),
                        message: summary.clone(),
                        hint: None,
                        intent: OverlayIntent::Completed,
                        step_progress: None,
                        targets: Vec::new(),
                        arrows: Vec::new(),
                        animate_typing: false,
                        centered: false,
                        actions: OverlayActions::Dismiss,
                    });
                    emit(AgentEvent::OverlayUpdated { active: true });
                    tokio::select! {
                        biased;
                        () = cancel.cancelled() => {}
                        () = tokio::time::sleep(Duration::from_millis(120)) => {}
                    }
                }
                return AgentLoopReport {
                    task_id,
                    final_state: TaskState::Completed,
                    summary,
                    turns_executed: turn,
                    steps: all_steps,
                    audit: all_audit,
                    error: None,
                };
            }

            if config.guide_mode {
                let render_rep = apply_annotate_steps_to_overlay(
                    &turn_plan.steps,
                    overlay,
                    &mut overlay_guard.clear_on_drop,
                    &emit,
                );
                let mut annotate_visual = false;
                for s in &turn_plan.steps {
                    if matches!(s.action, ActionKind::AnnotateScreen { .. }) {
                        all_steps.push(s.clone());
                        if plan_has_visual_annotation(std::slice::from_ref(s)) {
                            annotate_visual = true;
                        }
                    }
                }
                if annotate_visual {
                    visual_verification_required = true;
                    visual_verification_confirmed = false;
                    overlay_verification_pending = true;
                    if let Some(rep) = render_rep
                        && rep.visible_pixels == 0
                        && !rep.has_spotlight
                    {
                        turn_notes.push(
                            "overlay_render_warning: local CPU pixel check saw 0 visible drawn pixels (off-screen/blocked SVG/empty bounds); adjust coordinates or markup before claiming done"
                                .to_string(),
                        );
                    }
                }
                let guided_steps: Vec<&ActionStep> = turn_plan
                    .steps
                    .iter()
                    .filter(|s| {
                        !matches!(
                            s.action,
                            ActionKind::Wait { .. }
                                | ActionKind::Observe { .. }
                                | ActionKind::LookAtRegion { .. }
                                | ActionKind::AnnotateScreen { .. }
                        )
                    })
                    .collect();
                if guided_steps.is_empty() {
                    emit(AgentEvent::TurnExecuted {
                        turn,
                        final_state: TaskState::Completed,
                        audit: Vec::new(),
                        error: None,
                    });
                    if turn_plan.done {
                        if visual_verification_required && !visual_verification_confirmed {
                            request_final_visual_verification!();
                        }
                        return AgentLoopReport {
                            task_id,
                            final_state: TaskState::Completed,
                            summary,
                            turns_executed: turn,
                            steps: all_steps,
                            audit: all_audit,
                            error: None,
                        };
                    }
                    turn += 1;
                    continue;
                }
                let total_guided = u32::try_from(guided_steps.len().max(1)).unwrap_or(u32::MAX);
                let mut requested_replan = false;

                for (idx, step) in guided_steps.into_iter().enumerate() {
                    if let Err(RuntimeError::Cancelled) = control.wait_if_paused_or_steered().await
                    {
                        return AgentLoopReport {
                            task_id,
                            final_state: TaskState::Cancelled,
                            summary,
                            turns_executed: turn,
                            steps: all_steps,
                            audit: all_audit,
                            error: Some("task cancelled".to_string()),
                        };
                    }
                    let step_num = u32::try_from(idx + 1).unwrap_or(u32::MAX);
                    let target_rect = resolve_guide_target_rect(
                        &step.action,
                        &snapshot.observation,
                        &ctx,
                        config.cdp_port,
                        cancel,
                    )
                    .await;
                    let targets = target_rect
                        .map(|rect| {
                            vec![OverlayTarget {
                                rect,
                                shape: choose_highlight_shape(rect),
                                intent: OverlayIntent::GuideInstruction,
                                step_number: Some(step_num),
                                label: None,
                            }]
                        })
                        .unwrap_or_default();

                    let step_message = guide_step_message(&summary, step);
                    if let Some(ui) = overlay {
                        ui.show(OverlayCue {
                            title: format!("Step {step_num} of {total_guided}"),
                            message: step_message.clone(),
                            hint: Some(
                                "Click highlight or press Next / Enter | Esc x2 abort".to_string(),
                            ),
                            intent: OverlayIntent::GuideInstruction,
                            step_progress: Some((step_num, total_guided)),
                            targets,
                            arrows: Vec::new(),
                            animate_typing: true,
                            centered: false,
                            actions: OverlayActions::Dismiss,
                        });
                        emit(AgentEvent::OverlayUpdated { active: true });
                    }

                    if config.stdin_prompts {
                        let prompt = format!(
                            "Guide step {step_num}/{total_guided}: {step_message}\nPress Enter to continue (or type 'stop' to cancel): "
                        );
                        let stdin_res = tokio::select! {
                            biased;
                            () = cancel.cancelled() => {
                                return AgentLoopReport {
                                    task_id,
                                    final_state: TaskState::Cancelled,
                                    summary,
                                    turns_executed: turn,
                                    steps: all_steps,
                                    audit: all_audit,
                                    error: Some("task cancelled".to_string()),
                                };
                            }
                            res = tokio::task::spawn_blocking(move || read_stdin_answer(&prompt)) => {
                                res.unwrap_or_else(|e| Err(format!("stdin prompt task failed: {e}")))
                            }
                        };
                        match stdin_res {
                            Ok(answer) => {
                                if cancel.is_cancelled()
                                    || matches!(
                                        answer.trim().to_ascii_lowercase().as_str(),
                                        "stop" | "cancel" | "abort" | "quit"
                                    )
                                {
                                    control.cancel();
                                    return AgentLoopReport {
                                        task_id,
                                        final_state: TaskState::Cancelled,
                                        summary,
                                        turns_executed: turn,
                                        steps: all_steps,
                                        audit: all_audit,
                                        error: Some("task cancelled".to_string()),
                                    };
                                }
                                turn_notes.push(format!(
                                    "guide step {step_num} acknowledged: {}",
                                    step.action.target_summary()
                                ));
                            }
                            Err(err) => {
                                return AgentLoopReport {
                                    task_id,
                                    final_state: TaskState::Failed,
                                    summary,
                                    turns_executed: turn,
                                    steps: all_steps,
                                    audit: all_audit,
                                    error: Some(format!("guide step {step_num}: {err}")),
                                };
                            }
                        }
                        if let Some(ui) = overlay {
                            ui.clear();
                            overlay_guard.clear_on_drop = true;
                            emit(AgentEvent::OverlayUpdated { active: false });
                        }
                        all_steps.push(step.clone());
                        continue;
                    }
                    if !config.interactive_steering {
                        turn_notes.push(format!(
                            "guide step {step_num} displayed: {}",
                            step.action.target_summary()
                        ));
                        if let Some(ui) = overlay {
                            ui.clear();
                            overlay_guard.clear_on_drop = true;
                            emit(AgentEvent::OverlayUpdated { active: false });
                        }
                        all_steps.push(step.clone());
                        continue;
                    }

                    let mut was_mouse_down = false;
                    let mut verify_tick = 0u8;
                    loop {
                        if let Err(RuntimeError::Cancelled) =
                            control.wait_if_paused_or_steered().await
                        {
                            return AgentLoopReport {
                                task_id,
                                final_state: TaskState::Cancelled,
                                summary,
                                turns_executed: turn,
                                steps: all_steps,
                                audit: all_audit,
                                error: Some("task cancelled".to_string()),
                            };
                        }
                        if control.has_pending_steering() {
                            let notes = control.drain_steering();
                            let mut advanced = false;
                            let mut replan_notes = Vec::new();
                            for note in notes {
                                let trimmed = note.trim();
                                if trimmed.is_empty() {
                                    continue;
                                }
                                if !advanced
                                    && replan_notes.is_empty()
                                    && is_guide_advance_command(trimmed)
                                {
                                    advanced = true;
                                    turn_notes.push(format!(
                                        "guide step {step_num} acknowledged ({trimmed}): {}",
                                        step.action.target_summary()
                                    ));
                                    emit(AgentEvent::Steered {
                                        note: format!("guide step {step_num}: {trimmed}"),
                                    });
                                } else {
                                    replan_notes.push(trimmed.to_string());
                                }
                            }
                            if !replan_notes.is_empty() {
                                for note in replan_notes {
                                    turn_notes.push(format!("user_steering: {note}"));
                                    emit(AgentEvent::Steered { note });
                                }
                                requested_replan = true;
                            }
                            if advanced || requested_replan {
                                break;
                            }
                        }
                        if let Some(rect) = target_rect
                            && poll_left_click_inside_rect(rect, &mut was_mouse_down)
                        {
                            turn_notes.push(format!(
                                "user clicked highlighted target for step {step_num}: {}",
                                step.action.target_summary()
                            ));
                            break;
                        }
                        if !matches!(step.verification, VerificationSpec::None) {
                            verify_tick = verify_tick.wrapping_add(1);
                            if verify_tick % 8 == 0 {
                                match run_with_cancel_deadline(
                                    cancel,
                                    Duration::from_millis(250),
                                    executor.verify(&step.verification, Duration::from_millis(250)),
                                )
                                .await
                                {
                                    Ok(()) => {
                                        turn_notes.push(format!(
                                            "guide step {step_num} verified: {}",
                                            step.action.target_summary()
                                        ));
                                        break;
                                    }
                                    Err(err) if err.failure_class() == FailureClass::Cancelled => {
                                        return AgentLoopReport {
                                            task_id,
                                            final_state: TaskState::Cancelled,
                                            summary,
                                            turns_executed: turn,
                                            steps: all_steps,
                                            audit: all_audit,
                                            error: Some("task cancelled".to_string()),
                                        };
                                    }
                                    Err(_) => {}
                                }
                            }
                        }
                        tokio::select! {
                            biased;
                            () = cancel.cancelled() => {
                                return AgentLoopReport {
                                    task_id,
                                    final_state: TaskState::Cancelled,
                                    summary,
                                    turns_executed: turn,
                                    steps: all_steps,
                                    audit: all_audit,
                                    error: Some("task cancelled".to_string()),
                                };
                            }
                            () = tokio::time::sleep(Duration::from_millis(30)) => {}
                        }
                    }

                    if let Some(ui) = overlay {
                        ui.clear();
                        overlay_guard.clear_on_drop = true;
                        emit(AgentEvent::OverlayUpdated { active: false });
                    }
                    all_steps.push(step.clone());
                    if requested_replan {
                        break;
                    }
                }

                emit(AgentEvent::TurnExecuted {
                    turn,
                    final_state: TaskState::Completed,
                    audit: Vec::new(),
                    error: None,
                });
                if turn_plan.done && !requested_replan {
                    if visual_verification_required && !visual_verification_confirmed {
                        request_final_visual_verification!();
                    }
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Completed,
                        summary,
                        turns_executed: turn,
                        steps: all_steps,
                        audit: all_audit,
                        error: None,
                    };
                }
                if requested_replan
                    && max_turns > 0
                    && turn_budget < max_turns + max_turn_budget_extensions
                {
                    turn_budget += 1;
                }
                turn += 1;
                continue;
            }

            let had_browser_step = turn_plan.steps.iter().any(|s| {
                matches!(
                    s.action,
                    ActionKind::BrowserNavigate { .. }
                        | ActionKind::BrowserExtract { .. }
                        | ActionKind::BrowserClick { .. }
                        | ActionKind::BrowserType { .. }
                )
            });
            let had_explicit_capture = turn_plan
                .steps
                .iter()
                .any(|s| matches!(s.action, ActionKind::Observe { capture: true, .. }));
            let requested_look_region = turn_plan.steps.iter().rev().find_map(|s| match s.action {
                ActionKind::LookAtRegion { rect } => Some(rect),
                _ => None,
            });
            if final_pre
                .forbidden_tools
                .iter()
                .any(|t| t == "launch_browser")
                && tool_guard_rejections < 2
                && turn_plan.steps.iter().any(|s| {
                    if let ActionKind::LaunchApp { executable, .. } = &s.action {
                        let name = std::path::Path::new(executable)
                            .file_name()
                            .and_then(|st| st.to_str())
                            .unwrap_or(executable);
                        crate::system::is_browser_hint(name)
                    } else {
                        false
                    }
                })
            {
                tool_guard_rejections += 1;
                let app_hint = final_pre
                    .resolved_app
                    .as_ref()
                    .map(|a| a.name.as_str())
                    .or_else(|| final_pre.app_intent.as_ref().map(|a| a.app_query.as_str()))
                    .unwrap_or("the local application");
                turn_notes.push(format!(
                    "turn {turn} rejected BEFORE execution: forbidden_tools includes `launch_browser` for local app prompt; pass the plain local app name (`{app_hint}`) to `launch_app` with `args: []` instead of launching a web browser"
                ));
                if max_turns > 0
                    && turn >= turn_budget
                    && turn_budget < max_turns + max_turn_budget_extensions
                {
                    turn_budget += 1;
                }
                turn += 1;
                continue;
            }
            if plan_has_canvas_draw(&turn_plan.steps) {
                if snapshot.observation.target_window.is_some()
                    && snapshot.browser.is_none()
                    && plan_mixes_modal_shortcut_with_draw(&turn_plan.steps)
                    && tool_guard_rejections < 3
                {
                    tool_guard_rejections += 1;
                    turn_notes.push(format!(
                        "turn {turn} rejected BEFORE execution: do not combine a document shortcut (`Ctrl+N`/`Ctrl+O`/`Ctrl+W`) and `draw_canvas` in the same turn; emit the shortcut + Wait(500ms) with done=false first so any save/confirmation dialog can be observed and dismissed."
                    ));
                    next_turn_needs_vision = observer.vision_enabled();
                    if max_turns > 0
                        && turn >= turn_budget
                        && turn_budget < max_turns + max_turn_budget_extensions
                    {
                        turn_budget += 1;
                    }
                    turn += 1;
                    continue;
                }
                sanitize_draw_canvas_step_rects(&mut turn_plan.steps, detected_canvas_roi);
            }
            auto_attach_close_verifications(
                &mut turn_plan.steps,
                snapshot
                    .observation
                    .target_window
                    .as_ref()
                    .or(snapshot.observation.active_window.as_ref()),
                &snapshot.observation.windows,
                snapshot.browser.as_ref(),
            );
            if let Err(reason) = guard_close_plan(
                &turn_plan.steps,
                &snapshot.observation,
                snapshot.browser.as_ref(),
                &active_instruction,
                &close_guard,
            ) {
                tool_guard_rejections += 1;
                if tool_guard_rejections > 3 {
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Failed,
                        summary,
                        turns_executed: turn,
                        steps: all_steps,
                        audit: all_audit,
                        error: Some(reason),
                    };
                }
                turn_notes.push(format!("turn {turn} rejected BEFORE execution: {reason}"));
                next_turn_needs_vision = observer.vision_enabled();
                if max_turns > 0
                    && turn >= turn_budget
                    && turn_budget < max_turns + max_turn_budget_extensions
                {
                    turn_budget += 1;
                }
                turn += 1;
                continue;
            }
            if let Err(dup_reason) = check_duplicate_step_guard(
                &turn_plan.steps,
                &launched_targets,
                last_navigated_url.as_deref(),
                snapshot.browser.as_ref().map(|b| b.url.as_str()),
                &sent_text_signatures,
            ) {
                tool_guard_rejections += 1;
                if tool_guard_rejections > 3 {
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Failed,
                        summary,
                        turns_executed: turn,
                        steps: all_steps,
                        audit: all_audit,
                        error: Some(dup_reason),
                    };
                }
                turn_notes.push(format!("turn {turn} duplicate blocked: {dup_reason}"));
                next_turn_needs_vision = observer.vision_enabled();
                if max_turns > 0
                    && turn >= turn_budget
                    && turn_budget < max_turns + max_turn_budget_extensions
                {
                    turn_budget += 1;
                }
                turn += 1;
                continue;
            }
            let step_summaries: Vec<String> = turn_plan
                .steps
                .iter()
                .map(|s| s.action.target_summary())
                .collect();
            let cleared_before_draw = {
                let first_draw = turn_plan.steps.iter().position(|s| {
                    matches!(
                        s.action,
                        ActionKind::DrawCanvas { .. } | ActionKind::Drag { .. }
                    )
                });
                first_draw.is_some_and(|draw_idx| {
                    turn_plan.steps[..draw_idx].iter().any(|s| match &s.action {
                        ActionKind::PressKey { keys } => keys.iter().any(|k| {
                            k.eq_ignore_ascii_case("delete")
                                || k.eq_ignore_ascii_case("backspace")
                                || k.eq_ignore_ascii_case("del")
                        }),
                        _ => false,
                    })
                })
            };
            let pending_pre_draw = if !cleared_before_draw
                && plan_has_canvas_draw(&turn_plan.steps)
                && let Some((raw_f, raw_orig)) = raw_snapshot_for_diff.as_ref()
            {
                let step_roi =
                    extract_canvas_roi_from_steps(&turn_plan.steps).or(detected_canvas_roi);
                let compiled_strokes = collect_compiled_strokes_from_steps(&turn_plan.steps);
                Some(PreDrawSnapshot {
                    frame: Arc::clone(raw_f),
                    origin: *raw_orig,
                    roi: step_roi,
                    compiled_strokes,
                })
            } else {
                None
            };
            let report = self
                .execute_plan_with_control(
                    task_id,
                    turn_plan.steps.clone(),
                    executor,
                    approver,
                    control,
                )
                .await;

            let batch_size = turn_plan.steps.len();
            let batch_aborted = report.final_state != TaskState::Completed && batch_size > 1;
            let step_telemetry: Vec<StepExecTelemetry> = turn_plan
                .steps
                .iter()
                .enumerate()
                .map(|(idx, step)| {
                    let (actuation_ms, verify_ms) =
                        report.step_timings.get(idx).copied().unwrap_or((0, 0));
                    let succeeded = report.audit.get(idx).is_some_and(|a| a.verified);
                    let backend = match &step.action {
                        ActionKind::InvokeControl { .. }
                        | ActionKind::SetControlValue { .. }
                        | ActionKind::SelectControlItem { .. }
                        | ActionKind::FocusWindow { .. }
                        | ActionKind::WindowArrange { .. } => "uia",
                        ActionKind::BrowserNavigate { .. }
                        | ActionKind::BrowserExtract { .. }
                        | ActionKind::BrowserClick { .. }
                        | ActionKind::BrowserType { .. } => "cdp",
                        ActionKind::ClipboardRead | ActionKind::ClipboardWrite { .. } => {
                            "clipboard"
                        }
                        ActionKind::FsList { .. }
                        | ActionKind::FsRead { .. }
                        | ActionKind::FsWrite { .. }
                        | ActionKind::FsDelete { .. }
                        | ActionKind::FsMove { .. }
                        | ActionKind::FsCopy { .. }
                        | ActionKind::EditFile { .. } => "fs",
                        ActionKind::LaunchApp { .. } | ActionKind::RunProcess { .. } => "process",
                        _ => "sendinput",
                    };
                    StepExecTelemetry {
                        step_index: idx,
                        verb: action_verb_label(&step.action).to_string(),
                        backend: backend.to_string(),
                        actuation_ms,
                        verify_ms,
                        succeeded,
                        batch_size,
                        batch_aborted,
                    }
                })
                .collect();
            emit(AgentEvent::StepTelemetry {
                turn,
                steps: step_telemetry,
            });

            all_steps.extend(turn_plan.steps);
            let denied = report
                .audit
                .iter()
                .any(|entry| entry.authorization_result == "denied");
            emit(AgentEvent::TurnExecuted {
                turn,
                final_state: report.final_state,
                audit: report.audit.clone(),
                error: report.error.clone(),
            });
            let turn_audit_start = all_audit.len();
            all_audit.extend(report.audit);

            match report.final_state {
                TaskState::Cancelled => {
                    overlay_guard.clear_on_drop = true;
                    return AgentLoopReport {
                        task_id,
                        final_state: TaskState::Cancelled,
                        summary,
                        turns_executed: turn,
                        steps: all_steps,
                        audit: all_audit,
                        error: report.error,
                    };
                }
                TaskState::Completed => {
                    consecutive_failed_turns = 0;
                    if pending_pre_draw.is_some() {
                        pre_draw_frame = pending_pre_draw;
                    }
                    let executed_slice_start = all_steps.len().saturating_sub(step_summaries.len());
                    let executed_slice = &all_steps[executed_slice_start..];
                    if executed_slice.len() == 1
                        && let (Some(Some(mem)), Some(proc_name), Some((raw_f, raw_orig))) = (
                            icon_memory.as_ref(),
                            active_proc_name.as_deref(),
                            raw_snapshot_for_diff.as_ref(),
                        )
                    {
                        let step = &executed_slice[0];
                        if let ActionKind::Click {
                            target: ActionTarget::ScreenPoint(pt),
                            button: MouseButtonKind::Left,
                        }
                        | ActionKind::DoubleClick {
                            target: ActionTarget::ScreenPoint(pt),
                        } = &step.action
                            && let Some(mark) = ctx
                                .som_marks
                                .iter()
                                .find(|m| m.source == "icon" && m.rect.contains(pt.x, pt.y))
                            && let Some(phrase) = final_pre.target_phrases.first()
                            && let Some(dhash) = compute_icon_dhash(raw_f, *raw_orig, mark.rect)
                        {
                            let _ = mem.remember_icon_label(proc_name, dhash, phrase);
                        }
                    }
                    if executed_slice.iter().any(|s| {
                        matches!(
                            s.action,
                            ActionKind::LaunchApp { .. }
                                | ActionKind::RunProcess { .. }
                                | ActionKind::PressKey { .. }
                                | ActionKind::FocusWindow { .. }
                        )
                    }) {
                        cached_taskbar_items = None;
                    }
                    let executed_visual = plan_has_visual_annotation(executed_slice);
                    let render_rep = apply_annotate_steps_to_overlay(
                        executed_slice,
                        overlay,
                        &mut overlay_guard.clear_on_drop,
                        &emit,
                    );
                    if executed_visual {
                        visual_verification_required = true;
                        visual_verification_confirmed = false;
                        // Unmask annotation/drawing surfaces strictly during the next verification
                        // screenshot (notch, 4 notch buttons, cursor, controls strip, and Y/N stay
                        // permanently `WDA_EXCLUDEFROMCAPTURE`).
                        overlay_verification_pending = true;
                        if let Some(rep) = render_rep
                            && rep.visible_pixels == 0
                            && !rep.has_spotlight
                        {
                            turn_notes.push(
                                "overlay_render_warning: local CPU pixel check saw 0 visible drawn pixels (off-screen/blocked SVG/empty bounds); adjust coordinates or markup before claiming done"
                                    .to_string(),
                            );
                        }
                    }
                    if executed_slice.iter().any(|s| {
                        matches!(
                            s.action.permission_class(),
                            seadive_core::PermissionClass::Modifying
                                | seadive_core::PermissionClass::Consequential
                        )
                    }) {
                        let cur_win = snapshot
                            .observation
                            .target_window
                            .as_ref()
                            .or(snapshot.observation.active_window.as_ref())
                            .map(|w| w.id);
                        let cur_rid = snapshot
                            .observation
                            .focused_element
                            .as_ref()
                            .map(|e| e.runtime_id.clone())
                            .unwrap_or_default();
                        let cur_val = snapshot
                            .observation
                            .focused_element
                            .as_ref()
                            .and_then(|e| e.value.clone());
                        let cur_url = snapshot.browser.as_ref().map(|b| b.url.clone());
                        let cur_dom_n = snapshot.browser.as_ref().map_or(0, |b| b.elements.len());
                        last_action_state = Some(LastActionState {
                            win: cur_win,
                            focus_rid: cur_rid,
                            focus_val: cur_val,
                            url: cur_url,
                            dom_count: cur_dom_n,
                        });
                        last_modifying_summary = Some(step_summaries.join(", "));
                    }
                    let output_preview = summarize_outputs_for_planner(&report.outputs);
                    let note = if output_preview.is_empty() {
                        format!(
                            "turn {turn} ok ({}): {}",
                            step_summaries.join(", "),
                            summary
                        )
                    } else {
                        format!(
                            "turn {turn} ok ({}): {} | results: {output_preview}",
                            step_summaries.join(", "),
                            summary
                        )
                    };
                    turn_notes.push(note);
                    if had_browser_step {
                        prefer_dom_over_vision = true;
                    }
                    if had_explicit_capture {
                        next_turn_needs_vision = true;
                    }
                    if let Some(roi) = requested_look_region {
                        next_look_region = Some(roi);
                        next_turn_needs_vision = true;
                    }
                    let close_request = instruction_has_close_intent(&active_instruction);
                    let close_state =
                        close_state_signature(&snapshot.observation, snapshot.browser.as_ref());
                    close_guard.record_executed(
                        executed_slice,
                        &all_audit[turn_audit_start..],
                        &snapshot.observation,
                        &active_instruction,
                        close_state,
                    );
                    record_executed_signatures(
                        executed_slice,
                        &mut launched_targets,
                        &mut last_navigated_url,
                        &mut last_typed_text,
                        &mut sent_text_signatures,
                    );
                    if control.has_pending_steering() || control.is_paused() {
                        if max_turns > 0 && turn_budget < max_turns + max_turn_budget_extensions {
                            turn_budget += 1;
                        }
                        turn += 1;
                        continue;
                    }
                    let turn_had_steps = !executed_slice.is_empty();
                    let unverified_close = executed_slice
                        .iter()
                        .find(|step| step_is_unverified_close_action(step, close_request))
                        .map(|step| step.action.target_summary());
                    if turn_plan.done
                        && !turn_plan.blocked
                        && !turn_had_steps
                        && pending_close_state == Some(close_state)
                    {
                        close_confirmation_requests += 1;
                        if close_confirmation_requests > MAX_CLOSE_CONFIRMATION_REQUESTS {
                            return AgentLoopReport {
                                task_id,
                                final_state: TaskState::Failed,
                                summary,
                                turns_executed: turn,
                                steps: all_steps,
                                audit: all_audit,
                                error: Some(format!(
                                    "closing action could not be confirmed after {close_confirmation_requests} re-observations (desktop/browser state unchanged)"
                                )),
                            };
                        }
                        turn_notes.push(format!(
                            "turn {turn} needs confirmation: no desktop/browser change was observed after the previous close action, so the target window/tab still appears open. Focus the intended target and retry the close; if it is already closed, return steps:[] and done:true (NEVER close a different window or tab)."
                        ));
                        if max_turns > 0
                            && turn >= turn_budget
                            && turn_budget < max_turns + max_turn_budget_extensions
                        {
                            turn_budget += 1;
                        }
                        turn += 1;
                        continue;
                    }
                    if turn_plan.done
                        && !turn_plan.blocked
                        && let Some(close_summary) = unverified_close
                    {
                        close_confirmation_requests += 1;
                        if close_confirmation_requests > MAX_CLOSE_CONFIRMATION_REQUESTS {
                            return AgentLoopReport {
                                task_id,
                                final_state: TaskState::Failed,
                                summary,
                                turns_executed: turn,
                                steps: all_steps,
                                audit: all_audit,
                                error: Some(format!(
                                    "closing action `{close_summary}` could not be confirmed after {close_confirmation_requests} re-observations"
                                )),
                            };
                        }
                        pending_close_state = Some(close_state);
                        turn_notes.push(format!(
                            "turn {turn} needs confirmation: closing step `{close_summary}` ran without declarative verification; re-observe the updated desktop/browser context and confirm the target window/tab is actually closed before setting done:true. If it is already closed, return steps:[] and done:true (NEVER close a different window or tab)."
                        ));
                        if max_turns > 0
                            && turn >= turn_budget
                            && turn_budget < max_turns + max_turn_budget_extensions
                        {
                            turn_budget += 1;
                        }
                        turn += 1;
                        continue;
                    }
                    if turn_plan.done {
                        if visual_verification_required && !visual_verification_confirmed {
                            request_final_visual_verification!();
                        }
                        let has_enter_or_send = executed_slice.iter().any(|s| {
                            matches!(s.verification, VerificationSpec::None)
                                && match &s.action {
                                    ActionKind::PressKey { keys } => keys.iter().any(|k| {
                                        k.eq_ignore_ascii_case("enter")
                                            || k.eq_ignore_ascii_case("return")
                                    }),
                                    ActionKind::TypeText { text, .. }
                                    | ActionKind::BrowserType { text, .. } => text.contains('\n'),
                                    _ => false,
                                }
                        });
                        let last_type_idx = executed_slice.iter().rposition(|s| {
                            matches!(
                                s.action,
                                ActionKind::TypeText { .. } | ActionKind::BrowserType { .. }
                            )
                        });
                        let has_type_and_click = last_type_idx.is_some_and(|type_idx| {
                            executed_slice.iter().enumerate().any(|(idx, s)| {
                                idx > type_idx
                                    && matches!(
                                        s.action,
                                        ActionKind::Click { .. } | ActionKind::BrowserClick { .. }
                                    )
                            })
                        });
                        let has_unverified_mutation = executed_slice.iter().any(|s| {
                            matches!(s.verification, VerificationSpec::None)
                                && matches!(
                                    s.action,
                                    ActionKind::BrowserClick { .. }
                                        | ActionKind::BrowserType { .. }
                                        | ActionKind::FsWrite { .. }
                                        | ActionKind::FsMove { .. }
                                        | ActionKind::FsCopy { .. }
                                        | ActionKind::EditFile { .. }
                                        | ActionKind::RunProcess { .. }
                                )
                        });
                        let needs_submit_verify = !turn_plan.blocked
                            && submit_confirmation_requests < 1
                            && (has_enter_or_send || has_type_and_click || has_unverified_mutation);
                        if needs_submit_verify {
                            submit_confirmation_requests += 1;
                            tokio::select! {
                                biased;
                                () = cancel.cancelled() => {
                                    return AgentLoopReport {
                                        task_id,
                                        final_state: TaskState::Cancelled,
                                        summary,
                                        turns_executed: turn,
                                        steps: all_steps,
                                        audit: all_audit,
                                        error: Some("task cancelled".to_string()),
                                    };
                                }
                                () = tokio::time::sleep(Duration::from_millis(25)) => {}
                            }
                            turn_notes.push(format!(
                                "turn {turn} needs confirmation: verify the updated screen/DOM confirms the action succeeded before returning done:true — do NOT repeat already-executed typing/sending/clicking"
                            ));
                            next_turn_needs_vision = observer.vision_enabled()
                                && (!had_browser_step || snapshot.browser.is_none());
                            if max_turns > 0
                                && turn >= turn_budget
                                && turn_budget < max_turns + max_turn_budget_extensions
                            {
                                turn_budget += 1;
                            }
                            turn += 1;
                            continue;
                        }
                        return AgentLoopReport {
                            task_id,
                            final_state: TaskState::Completed,
                            summary,
                            turns_executed: turn,
                            steps: all_steps,
                            audit: all_audit,
                            error: None,
                        };
                    }
                }
                TaskState::Failed => {
                    let executed_slice_start = all_steps.len().saturating_sub(step_summaries.len());
                    let executed_slice = &all_steps[executed_slice_start..];
                    let close_state =
                        close_state_signature(&snapshot.observation, snapshot.browser.as_ref());
                    close_guard.record_executed(
                        executed_slice,
                        &all_audit[turn_audit_start..],
                        &snapshot.observation,
                        &active_instruction,
                        close_state,
                    );
                    let verified_steps: Vec<ActionStep> = executed_slice
                        .iter()
                        .filter(|step| {
                            all_audit[turn_audit_start..]
                                .iter()
                                .any(|entry| entry.action_id == step.id && entry.verified)
                        })
                        .cloned()
                        .collect();
                    if !verified_steps.is_empty() {
                        if pending_pre_draw.is_some() && plan_has_canvas_draw(&verified_steps) {
                            pre_draw_frame = pending_pre_draw;
                        }
                        if plan_has_visual_annotation(&verified_steps) {
                            visual_verification_required = true;
                            visual_verification_confirmed = false;
                            overlay_verification_pending = true;
                        }
                        let render_rep = apply_annotate_steps_to_overlay(
                            &verified_steps,
                            overlay,
                            &mut overlay_guard.clear_on_drop,
                            &emit,
                        );
                        if let Some(rep) = render_rep
                            && rep.visible_pixels == 0
                            && !rep.has_spotlight
                        {
                            turn_notes.push(
                                "overlay_render_warning: local CPU pixel check saw 0 visible drawn pixels (off-screen/blocked SVG/empty bounds)"
                                    .to_string(),
                            );
                        }
                    }
                    let err_msg = report
                        .error
                        .unwrap_or_else(|| "turn execution failed".to_string());
                    if denied || turn >= turn_budget {
                        return AgentLoopReport {
                            task_id,
                            final_state: TaskState::Failed,
                            summary,
                            turns_executed: turn,
                            steps: all_steps,
                            audit: all_audit,
                            error: Some(err_msg),
                        };
                    }
                    consecutive_failed_turns = consecutive_failed_turns.saturating_add(1);
                    if consecutive_failed_turns >= STUCK_FAILURE_TURNS {
                        return AgentLoopReport {
                            task_id,
                            final_state: TaskState::Failed,
                            summary,
                            turns_executed: turn,
                            steps: all_steps,
                            audit: all_audit,
                            error: Some(format!(
                                "stopped after {consecutive_failed_turns} consecutive failed turns without progress: {err_msg}"
                            )),
                        };
                    }
                    next_turn_needs_vision = observer.vision_enabled();
                    turn_notes.push(format!(
                        "turn {turn} failed ({}): {err_msg}; re-observing updated screen — do NOT set done:true until the corrected action succeeds and is verified",
                        step_summaries.join(", ")
                    ));
                }
                _ => {
                    return AgentLoopReport {
                        task_id,
                        final_state: report.final_state,
                        summary,
                        turns_executed: turn,
                        steps: all_steps,
                        audit: all_audit,
                        error: report.error,
                    };
                }
            }
            turn += 1;
        }

        AgentLoopReport {
            task_id,
            final_state: TaskState::Failed,
            summary,
            turns_executed: turn.saturating_sub(1),
            steps: all_steps,
            audit: all_audit,
            error: Some(if max_turns == 0 {
                "task stopped without completion".to_string()
            } else {
                format!("task exceeded configured max_turns ({max_turns}) without completing")
            }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn consume_pending_steering(
        &self,
        task_id: TaskId,
        turn_notes: &mut Vec<String>,
        executor: &dyn ActionExecutor,
        approver: Option<&dyn ApprovalHandler>,
        control: &TaskControl,
        all_steps: &mut Vec<ActionStep>,
        all_audit: &mut Vec<AuditEntry>,
        sink: Option<&dyn AgentEventSink>,
    ) -> Result<Option<String>, String> {
        let emit = |event: AgentEvent| {
            if let Some(s) = sink {
                s.on_event(event);
            }
        };
        let mut latest_context_steer: Option<String> = None;
        for raw in control.drain_steering() {
            match parse_steering_command(&raw) {
                SteeringCommand::Abort => {
                    control.cancel();
                    return Err("task cancelled by user steering".to_string());
                }
                SteeringCommand::Pause => {
                    control.pause();
                    emit(AgentEvent::Steered {
                        note: "paused by user".to_string(),
                    });
                }
                SteeringCommand::Resume => {
                    control.resume();
                    emit(AgentEvent::Steered {
                        note: "resumed by user".to_string(),
                    });
                }
                SteeringCommand::NudgeCursor { dx, dy } => {
                    if let Ok(pos) = cursor_position() {
                        let next = ScreenPoint {
                            x: pos.x.saturating_add(dx),
                            y: pos.y.saturating_add(dy),
                        };
                        let move_step = ActionStep {
                            id: ActionId(all_steps.len() as u64 + 1),
                            action: ActionKind::MoveMouse {
                                target: ActionTarget::ScreenPoint(next),
                            },
                            timeout_ms: 2_000,
                            verification: VerificationSpec::None,
                        };
                        let move_report = self
                            .execute_plan_with_control(
                                task_id,
                                vec![move_step.clone()],
                                executor,
                                approver,
                                control,
                            )
                            .await;
                        all_steps.push(move_step);
                        all_audit.extend(move_report.audit);
                        match move_report.final_state {
                            TaskState::Completed => {
                                let msg = format!(
                                    "nudged cursor ({dx:+}, {dy:+}) to ({}, {})",
                                    next.x, next.y
                                );
                                turn_notes.push(format!("user_steering: {msg}"));
                                emit(AgentEvent::Steered { note: msg });
                            }
                            TaskState::Cancelled => {
                                return Err("task cancelled during cursor nudge".to_string());
                            }
                            _ => {
                                let err = move_report
                                    .error
                                    .unwrap_or_else(|| "cursor nudge failed".to_string());
                                let msg = format!("nudge cursor ({dx:+}, {dy:+}) failed: {err}");
                                turn_notes.push(format!("user_steering: {msg}"));
                                emit(AgentEvent::Steered { note: msg });
                            }
                        }
                    }
                }
                SteeringCommand::ClickHere => {
                    if let Ok(pos) = cursor_position() {
                        let click_step = ActionStep {
                            id: ActionId(all_steps.len() as u64 + 1),
                            action: ActionKind::Click {
                                target: ActionTarget::ScreenPoint(pos),
                                button: MouseButtonKind::Left,
                            },
                            timeout_ms: 2_000,
                            verification: VerificationSpec::None,
                        };
                        let click_report = self
                            .execute_plan_with_control(
                                task_id,
                                vec![click_step.clone()],
                                executor,
                                approver,
                                control,
                            )
                            .await;
                        all_steps.push(click_step);
                        all_audit.extend(click_report.audit);
                        match click_report.final_state {
                            TaskState::Completed => {
                                let msg = format!("clicked at ({}, {})", pos.x, pos.y);
                                turn_notes.push(format!("user_steering: {msg}"));
                                emit(AgentEvent::Steered { note: msg });
                            }
                            TaskState::Cancelled => {
                                return Err("task cancelled during click-here steering".to_string());
                            }
                            _ => {
                                let err = click_report
                                    .error
                                    .unwrap_or_else(|| "click failed".to_string());
                                let msg = format!("click at ({}, {}) failed: {err}", pos.x, pos.y);
                                turn_notes.push(format!("user_steering: {msg}"));
                                emit(AgentEvent::Steered { note: msg });
                            }
                        }
                    }
                }
                SteeringCommand::ContextSteer(prompt) => {
                    if !prompt.is_empty() {
                        turn_notes.push(format!("user_steering: {prompt}"));
                        emit(AgentEvent::Steered {
                            note: prompt.clone(),
                        });
                        latest_context_steer = Some(prompt);
                    }
                }
            }
        }
        Ok(latest_context_steer)
    }
}

fn normalize_launch_key(executable: &str, args: &[String]) -> String {
    let exe = executable.trim().to_ascii_lowercase();
    let args_norm: Vec<String> = args.iter().map(|a| a.trim().to_ascii_lowercase()).collect();
    format!("{exe}|{}", args_norm.join("\x1f"))
}

fn normalize_url_key(url: &str) -> String {
    url.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn check_duplicate_step_guard(
    steps: &[ActionStep],
    launched_targets: &HashMap<String, Instant>,
    last_navigated_url: Option<&str>,
    current_browser_url: Option<&str>,
    sent_text_signatures: &HashSet<String>,
) -> Result<(), String> {
    let now = Instant::now();
    for step in steps {
        match &step.action {
            ActionKind::LaunchApp {
                executable, args, ..
            } => {
                let key = normalize_launch_key(executable, args);
                if launched_targets
                    .get(&key)
                    .is_some_and(|when| now.duration_since(*when) < Duration::from_secs(10))
                {
                    return Err(format!(
                        "`{executable}` was already launched moments ago in this task; wait/observe its window instead of opening a second instance or tab"
                    ));
                }
            }
            ActionKind::BrowserNavigate { url, .. } => {
                let norm = normalize_url_key(url);
                let cur_norm = current_browser_url.map(normalize_url_key);
                if last_navigated_url.is_some_and(|prev| prev == norm)
                    && cur_norm.as_deref() == Some(norm.as_str())
                {
                    return Err(format!(
                        "browser already navigated to `{url}` and is currently on it; do NOT reload/open it again"
                    ));
                }
            }
            ActionKind::TypeText { text, .. } | ActionKind::BrowserType { text, .. } => {
                let norm = text.trim().to_ascii_lowercase();
                if norm.chars().count() >= 3 && sent_text_signatures.contains(&norm) {
                    return Err(
                        "that exact text was already typed and submitted earlier in this task; inspect the chat/page instead of sending it twice"
                            .to_string(),
                    );
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn record_executed_signatures(
    steps: &[ActionStep],
    launched_targets: &mut HashMap<String, Instant>,
    last_navigated_url: &mut Option<String>,
    last_typed_text: &mut Option<String>,
    sent_text_signatures: &mut HashSet<String>,
) {
    let now = Instant::now();
    for step in steps {
        match &step.action {
            ActionKind::LaunchApp {
                executable, args, ..
            } => {
                launched_targets.insert(normalize_launch_key(executable, args), now);
            }
            ActionKind::BrowserNavigate { url, .. } => {
                *last_navigated_url = Some(normalize_url_key(url));
            }
            ActionKind::TypeText { text, .. } | ActionKind::BrowserType { text, .. } => {
                let norm = text.trim().to_ascii_lowercase();
                if norm.chars().count() >= 3 {
                    if text.contains('\n') {
                        sent_text_signatures.insert(norm.clone());
                    }
                    *last_typed_text = Some(norm);
                }
            }
            ActionKind::PressKey { keys }
                if keys.iter().any(|k| {
                    k.eq_ignore_ascii_case("enter") || k.eq_ignore_ascii_case("return")
                }) =>
            {
                if let Some(prev) = last_typed_text.take() {
                    sent_text_signatures.insert(prev);
                }
            }
            _ => {}
        }
    }
}

fn format_start_app_launch_target(entry: &seadive_windows::StartAppEntry) -> String {
    if let Some(exe) = resolve_direct_start_app_executable(&entry.aumid) {
        return exe.to_string_lossy().into_owned();
    }
    format!("shell:AppsFolder\\{}", entry.aumid)
}

fn extract_drawing_app_query(instruction: &str) -> Option<&str> {
    let trimmed = instruction
        .trim()
        .trim_end_matches(['.', '!', '?', ',', ';']);
    let lower = trimmed.to_ascii_lowercase();
    let idx = match (lower.rfind(" in "), lower.rfind(" on ")) {
        (Some(a), Some(b)) => a.max(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    let mut candidate = trimmed.get(idx + 4..)?.trim();
    for sep in [" with ", " using ", " and ", " then ", " to ", " for "] {
        let cand_l = candidate.to_ascii_lowercase();
        if let Some(pos) = cand_l.find(sep) {
            candidate = candidate[..pos].trim();
        }
    }
    for pfx in ["the ", "my ", "a ", "an "] {
        if let Some(rest) = candidate.to_ascii_lowercase().strip_prefix(pfx) {
            candidate = candidate[candidate.len() - rest.len()..].trim();
        }
    }
    let cand_l = candidate.to_ascii_lowercase();
    if candidate.is_empty()
        || candidate.len() > 40
        || matches!(
            cand_l.as_str(),
            "canvas"
                | "the canvas"
                | "screen"
                | "window"
                | "page"
                | "browser"
                | "background"
                | "foreground"
                | "app"
        )
    {
        return None;
    }
    Some(candidate)
}

async fn wait_for_launched_app_window(
    pid: u32,
    query: &str,
    existing_ids: &[seadive_core::WindowId],
    timeout: Duration,
    cancel: &CancelToken,
) -> Option<seadive_core::WindowId> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if cancel.is_cancelled() {
            return None;
        }
        let wins = tokio::task::spawn_blocking(|| enumerate_windows().unwrap_or_default())
            .await
            .unwrap_or_default();
        let found = wins
            .iter()
            .find(|w| {
                !existing_ids.contains(&w.id)
                    && !is_host_terminal_or_desktop(w)
                    && !w.title.trim().is_empty()
                    && w.pid == pid
            })
            .or_else(|| {
                let matched = resolve_open_window_for_query(&wins, query)?;
                (!existing_ids.contains(&matched.id)).then_some(matched)
            });
        if let Some(win) = found {
            let id = win.id;
            if !win.is_foreground {
                let _ = tokio::task::spawn_blocking(move || focus_window(id)).await;
            }
            return Some(id);
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return None;
        }
        let wait_for = remaining.min(Duration::from_millis(120));
        tokio::select! {
            biased;
            () = cancel.cancelled() => return None,
            _ = tokio::task::spawn_blocking(move || seadive_windows::wait_for_window_event(wait_for)) => {}
        }
    }
}

/// Crops `frame` (whose top-left sits at physical `origin`) to physical virtual-screen `roi`,
/// returning the cropped frame and its updated physical top-left origin.
fn crop_physical_roi(
    frame: &seadive_core::CapturedFrame,
    origin: ScreenPoint,
    roi: Rect,
) -> Option<(seadive_core::CapturedFrame, ScreenPoint)> {
    if !roi.is_valid()
        || frame.width == 0
        || frame.height == 0
        || frame.bgra_pixels.len()
            != seadive_core::CapturedFrame::expected_len(frame.width, frame.height)
    {
        return None;
    }
    let fw = frame.width as i32;
    let fh = frame.height as i32;
    let x0 = roi.left.saturating_sub(origin.x).clamp(0, fw);
    let y0 = roi.top.saturating_sub(origin.y).clamp(0, fh);
    let x1 = roi.right.saturating_sub(origin.x).clamp(0, fw);
    let y1 = roi.bottom.saturating_sub(origin.y).clamp(0, fh);
    if x1 - x0 < 16 || y1 - y0 < 16 {
        return None;
    }
    let cw = (x1 - x0) as u32;
    let ch = (y1 - y0) as u32;
    let stride = (frame.width as usize) * 4;
    let row_bytes = (cw as usize) * 4;
    let x_off = (x0 as usize) * 4;
    let mut dst = Vec::with_capacity(seadive_core::CapturedFrame::expected_len(cw, ch));
    for y in (y0 as usize)..(y1 as usize) {
        let start = y * stride + x_off;
        dst.extend_from_slice(&frame.bgra_pixels[start..start + row_bytes]);
    }
    Some((
        seadive_core::CapturedFrame {
            width: cw,
            height: ch,
            bgra_pixels: dst,
        },
        ScreenPoint {
            x: origin.x.saturating_add(x0),
            y: origin.y.saturating_add(y0),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_step_guard_blocks_repeated_launch_navigate_and_sent_message() {
        let mut launched = HashMap::new();
        let mut last_url = None;
        let mut last_typed = None;
        let mut sent_texts = HashSet::new();

        let launch_step = ActionStep {
            id: ActionId(1),
            action: ActionKind::LaunchApp {
                executable: "chrome.exe".to_string(),
                args: vec!["https://en.wikipedia.org".to_string()],
                working_dir: None,
            },
            timeout_ms: 4_000,
            verification: VerificationSpec::None,
        };
        assert!(
            check_duplicate_step_guard(
                std::slice::from_ref(&launch_step),
                &launched,
                None,
                None,
                &sent_texts
            )
            .is_ok()
        );
        record_executed_signatures(
            std::slice::from_ref(&launch_step),
            &mut launched,
            &mut last_url,
            &mut last_typed,
            &mut sent_texts,
        );
        assert!(
            check_duplicate_step_guard(
                std::slice::from_ref(&launch_step),
                &launched,
                None,
                None,
                &sent_texts
            )
            .is_err()
        );

        let nav_step = ActionStep {
            id: ActionId(2),
            action: ActionKind::BrowserNavigate {
                endpoint_port: 9222,
                target_id: None,
                url: "https://en.wikipedia.org/wiki/Rust".to_string(),
            },
            timeout_ms: 5_000,
            verification: VerificationSpec::None,
        };
        record_executed_signatures(
            std::slice::from_ref(&nav_step),
            &mut launched,
            &mut last_url,
            &mut last_typed,
            &mut sent_texts,
        );
        assert!(
            check_duplicate_step_guard(
                std::slice::from_ref(&nav_step),
                &launched,
                last_url.as_deref(),
                Some("https://en.wikipedia.org/wiki/Rust/"),
                &sent_texts
            )
            .is_err()
        );

        let type_step = ActionStep {
            id: ActionId(3),
            action: ActionKind::TypeText {
                target: None,
                text: "Hey friend!".to_string(),
            },
            timeout_ms: 2_000,
            verification: VerificationSpec::None,
        };
        let enter_step = ActionStep {
            id: ActionId(4),
            action: ActionKind::PressKey {
                keys: vec!["enter".to_string()],
            },
            timeout_ms: 2_000,
            verification: VerificationSpec::None,
        };
        record_executed_signatures(
            &[type_step.clone(), enter_step],
            &mut launched,
            &mut last_url,
            &mut last_typed,
            &mut sent_texts,
        );
        assert!(
            check_duplicate_step_guard(&[type_step], &launched, None, None, &sent_texts).is_err()
        );
        let different_text = ActionStep {
            id: ActionId(5),
            action: ActionKind::TypeText {
                target: None,
                text: "Another message".to_string(),
            },
            timeout_ms: 2_000,
            verification: VerificationSpec::None,
        };
        assert!(
            check_duplicate_step_guard(&[different_text], &launched, None, None, &sent_texts)
                .is_ok()
        );
    }
}
