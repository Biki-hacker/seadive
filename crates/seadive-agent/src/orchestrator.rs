use std::path::Path;
use std::time::Duration;

use futures_util::future::join_all;

use crate::error::AgentError;
use crate::executor::{ActionExecutor, ActionOutput};
use crate::helpers::{
    extract_approval_records, run_with_cancel_deadline, summarize_action_outcome,
};
use seadive_core::{ActionKind, ActionStep, FailureClass, TaskId, TaskState, VerificationSpec};
use seadive_memory::{MemoryStore, WorkflowPreconditionContext, validate_workflow};
use seadive_runtime::{CancelToken, RuntimeError, RuntimeScheduler, TaskControl};
use seadive_safety::{ApprovalHandler, AuditEntry, SafetyEngine};

/// Complete report summarizing an orchestrated task execution.
#[derive(Debug, Clone)]
pub struct TaskReport {
    pub task_id: TaskId,
    pub final_state: TaskState,
    pub state_history: Vec<TaskState>,
    pub outputs: Vec<ActionOutput>,
    pub audit: Vec<AuditEntry>,
    pub step_timings: Vec<(u64, u64)>,
    pub error: Option<String>,
}

/// Orchestrates multi-step deterministic plans through lifecycle, safety, timeout, cancellation, and bounded recovery.
#[derive(Debug)]
pub struct Orchestrator {
    pub(crate) scheduler: RuntimeScheduler,
    pub(crate) safety: SafetyEngine,
    pub(crate) max_recovery_attempts: usize,
    pub(crate) permit_timeout: Duration,
}

impl Default for Orchestrator {
    fn default() -> Self {
        Self::new(2)
    }
}

impl Orchestrator {
    /// Creates an orchestrator enforcing single active desktop execution and bounded recovery.
    #[must_use]
    pub fn new(max_recovery_attempts: usize) -> Self {
        Self {
            scheduler: RuntimeScheduler::new(1),
            safety: SafetyEngine::new(),
            max_recovery_attempts,
            permit_timeout: Duration::from_secs(5),
        }
    }

    /// Executes `steps` sequentially while enforcing authorization, cancellation, deadlines, and verification.
    pub async fn execute_plan(
        &self,
        task_id: TaskId,
        steps: Vec<ActionStep>,
        executor: &dyn ActionExecutor,
        approver: Option<&dyn ApprovalHandler>,
        cancel: &CancelToken,
    ) -> TaskReport {
        let control = TaskControl::new(cancel.clone());
        self.execute_plan_with_control(task_id, steps, executor, approver, &control)
            .await
    }

    /// Executes `steps` sequentially while honoring mid-flight pause/resume/steer on `control`.
    pub async fn execute_plan_with_control(
        &self,
        task_id: TaskId,
        steps: Vec<ActionStep>,
        executor: &dyn ActionExecutor,
        approver: Option<&dyn ApprovalHandler>,
        control: &TaskControl,
    ) -> TaskReport {
        let cancel = control.cancel_token();
        let mut history = vec![TaskState::Idle];
        let mut state = TaskState::Idle;
        let mut outputs = Vec::new();
        let mut audit = Vec::new();
        let mut step_timings = Vec::new();

        macro_rules! finish_err {
            ($target_state:expr, $msg:expr) => {{
                if let Ok(next) = state.transition($target_state) {
                    state = next;
                    history.push(state);
                }
                return TaskReport {
                    task_id,
                    final_state: state,
                    state_history: history,
                    outputs,
                    audit,
                    step_timings,
                    error: Some($msg),
                };
            }};
        }

        macro_rules! step_state {
            ($next:expr) => {{
                if cancel.is_cancelled() {
                    finish_err!(TaskState::Cancelled, "task cancelled".to_string());
                }
                match state.transition($next) {
                    Ok(s) => {
                        state = s;
                        history.push(state);
                    }
                    Err(e) => finish_err!(TaskState::Failed, e.to_string()),
                }
            }};
        }

        step_state!(TaskState::Understanding);
        step_state!(TaskState::Planning);

        if steps.is_empty() {
            finish_err!(
                TaskState::Failed,
                "task plan must contain at least one action step".to_string()
            );
        }

        let _permit = match self
            .scheduler
            .acquire_desktop_permit(cancel, self.permit_timeout)
            .await
        {
            Ok(p) => p,
            Err(RuntimeError::Cancelled) => {
                finish_err!(
                    TaskState::Cancelled,
                    "task cancelled while waiting for permit".to_string()
                )
            }
            Err(err) => finish_err!(TaskState::Failed, err.to_string()),
        };

        let waves = partition_waves(&steps);
        for wave in waves {
            match control.wait_if_paused_or_steered().await {
                Ok(true) => break,
                Ok(false) => {}
                Err(RuntimeError::Cancelled) => {
                    finish_err!(TaskState::Cancelled, "task cancelled".to_string());
                }
                Err(err) => finish_err!(TaskState::Failed, err.to_string()),
            }

            if wave.len() > 1 {
                let mut steered_mid_wave = false;
                step_state!(TaskState::Authorization);
                let mut approved_steps: Vec<&ActionStep> = Vec::with_capacity(wave.len());
                for step in &wave {
                    if let Err(safety_err) =
                        self.safety
                            .authorize_cancellable(step, approver, Some(cancel))
                    {
                        let final_state = if cancel.is_cancelled() {
                            TaskState::Cancelled
                        } else {
                            TaskState::Failed
                        };
                        audit.push(AuditEntry::record(
                            task_id,
                            step,
                            "denied",
                            safety_err.to_string(),
                            false,
                        ));
                        finish_err!(final_state, safety_err.to_string());
                    }
                    approved_steps.push(step);
                }

                step_state!(TaskState::Execution);
                let mut baselines = Vec::with_capacity(approved_steps.len());
                for step in &approved_steps {
                    let b = if verification_applies_to_action(&step.action, &step.verification)
                        && step.verification.needs_baseline()
                    {
                        let b_timeout = Duration::from_millis(step.timeout_ms.max(50));
                        run_with_cancel_deadline(
                            cancel,
                            b_timeout,
                            executor.capture_baseline(&step.verification, cancel),
                        )
                        .await
                        .unwrap_or_default()
                    } else {
                        crate::executor::AssertionBaseline::default()
                    };
                    baselines.push(b);
                }
                let wave_exec_t0 = std::time::Instant::now();
                let exec_futs = approved_steps.iter().map(|step| {
                    let timeout = Duration::from_millis(step.timeout_ms.max(50));
                    run_with_cancel_deadline(
                        cancel,
                        timeout,
                        executor.execute(&step.action, cancel),
                    )
                });
                let exec_results = join_all(exec_futs).await;
                let wave_exec_ms = wave_exec_t0.elapsed().as_millis() as u64;

                step_state!(TaskState::Observation);
                step_state!(TaskState::Verification);

                let wave_verify_t0 = std::time::Instant::now();
                let verify_futs = approved_steps
                    .iter()
                    .zip(exec_results.iter())
                    .zip(baselines.iter())
                    .map(|((step, res), baseline)| {
                        let timeout = Duration::from_millis(step.timeout_ms.max(50));
                        async move {
                            if res.is_ok()
                                && verification_applies_to_action(&step.action, &step.verification)
                            {
                                run_with_cancel_deadline(
                                    cancel,
                                    timeout,
                                    executor.verify_with_baseline_cancellable(
                                        &step.verification,
                                        baseline,
                                        timeout,
                                        cancel,
                                    ),
                                )
                                .await
                            } else {
                                Ok(())
                            }
                        }
                    });
                let verify_results = join_all(verify_futs).await;
                let wave_verify_ms = wave_verify_t0.elapsed().as_millis() as u64;

                let mut first_err: Option<(TaskState, String)> = None;
                for ((step, exec_res), verify_res) in approved_steps
                    .into_iter()
                    .zip(exec_results)
                    .zip(verify_results)
                {
                    step_timings.push((wave_exec_ms, wave_verify_ms));
                    match (exec_res, verify_res) {
                        (Ok(output), Ok(())) => {
                            let outcome = summarize_action_outcome(&output);
                            outputs.push(output);
                            audit
                                .push(AuditEntry::record(task_id, step, "approved", outcome, true));
                        }
                        (Ok(_), Err(verr)) => {
                            let st = if verr.failure_class() == FailureClass::Cancelled {
                                TaskState::Cancelled
                            } else {
                                TaskState::Failed
                            };
                            audit.push(AuditEntry::record(
                                task_id,
                                step,
                                "approved",
                                verr.to_string(),
                                false,
                            ));
                            if first_err.is_none() {
                                first_err = Some((st, verr.to_string()));
                            }
                        }
                        (Err(err), _) => {
                            let st = if err.failure_class() == FailureClass::Cancelled {
                                TaskState::Cancelled
                            } else {
                                TaskState::Failed
                            };
                            audit.push(AuditEntry::record(
                                task_id,
                                step,
                                "approved",
                                err.to_string(),
                                false,
                            ));
                            if first_err.is_none() {
                                first_err = Some((st, err.to_string()));
                            }
                        }
                    }
                }
                if let Some((st, msg)) = first_err {
                    finish_err!(st, msg);
                }
                if control.has_pending_steering() {
                    steered_mid_wave = true;
                }
                if steered_mid_wave {
                    break;
                }
                continue;
            }

            let step = wave[0];
            let mut attempt = 0usize;
            let mut steered_mid_step = false;
            loop {
                step_state!(TaskState::Authorization);

                if let Err(safety_err) =
                    self.safety
                        .authorize_cancellable(step, approver, Some(cancel))
                {
                    let final_state = if cancel.is_cancelled() {
                        TaskState::Cancelled
                    } else {
                        TaskState::Failed
                    };
                    audit.push(AuditEntry::record(
                        task_id,
                        step,
                        "denied",
                        safety_err.to_string(),
                        false,
                    ));
                    finish_err!(final_state, safety_err.to_string());
                }

                step_state!(TaskState::Execution);
                let timeout = Duration::from_millis(step.timeout_ms.max(50));
                let apply_verify = verification_applies_to_action(&step.action, &step.verification);
                let baseline = if apply_verify && step.verification.needs_baseline() {
                    match run_with_cancel_deadline(
                        cancel,
                        timeout,
                        executor.capture_baseline(&step.verification, cancel),
                    )
                    .await
                    {
                        Ok(b) => b,
                        Err(err) if err.failure_class() == FailureClass::Cancelled => {
                            finish_err!(TaskState::Cancelled, err.to_string());
                        }
                        Err(_) => crate::executor::AssertionBaseline::default(),
                    }
                } else {
                    crate::executor::AssertionBaseline::default()
                };

                let step_exec_t0 = std::time::Instant::now();
                let timed_exec = if let ActionKind::Wait { duration_ms } = step.action {
                    let mut remaining = Duration::from_millis(duration_ms);
                    loop {
                        let started = tokio::time::Instant::now();
                        let wait_action = ActionKind::Wait {
                            duration_ms: remaining.as_millis().max(1) as u64,
                        };
                        let outcome = tokio::select! {
                            biased;
                            res = run_with_cancel_deadline(cancel, timeout.max(remaining), executor.execute(&wait_action, cancel)) => Some(res),
                            () = control.wait_for_interrupt() => None,
                        };
                        if let Some(res) = outcome {
                            break res;
                        }
                        remaining = remaining.saturating_sub(started.elapsed());
                        if cancel.is_cancelled() {
                            finish_err!(TaskState::Cancelled, "task cancelled".to_string());
                        }
                        match control.wait_if_paused_or_steered().await {
                            Ok(true) => {
                                steered_mid_step = true;
                                break Ok(ActionOutput::None);
                            }
                            Ok(false) => {
                                if remaining.is_zero() {
                                    break Ok(ActionOutput::None);
                                }
                            }
                            Err(RuntimeError::Cancelled) => {
                                finish_err!(TaskState::Cancelled, "task cancelled".to_string());
                            }
                            Err(err) => finish_err!(TaskState::Failed, err.to_string()),
                        }
                    }
                } else {
                    run_with_cancel_deadline(
                        cancel,
                        timeout,
                        executor.execute(&step.action, cancel),
                    )
                    .await
                };
                let step_exec_ms = step_exec_t0.elapsed().as_millis() as u64;

                if steered_mid_step {
                    step_state!(TaskState::Observation);
                    step_state!(TaskState::Verification);
                    break;
                }

                match timed_exec {
                    Ok(output) => {
                        step_state!(TaskState::Observation);
                        step_state!(TaskState::Verification);

                        let step_verify_t0 = std::time::Instant::now();
                        let verify_res = if apply_verify {
                            run_with_cancel_deadline(
                                cancel,
                                timeout,
                                executor.verify_with_baseline_cancellable(
                                    &step.verification,
                                    &baseline,
                                    timeout,
                                    cancel,
                                ),
                            )
                            .await
                        } else {
                            Ok(())
                        };
                        let step_verify_ms = step_verify_t0.elapsed().as_millis() as u64;

                        match verify_res {
                            Ok(()) => {
                                let outcome = summarize_action_outcome(&output);
                                outputs.push(output);
                                step_timings.push((step_exec_ms, step_verify_ms));
                                audit.push(AuditEntry::record(
                                    task_id, step, "approved", outcome, true,
                                ));
                                break;
                            }
                            Err(verr) if verr.failure_class() == FailureClass::Cancelled => {
                                step_timings.push((step_exec_ms, step_verify_ms));
                                audit.push(AuditEntry::record(
                                    task_id,
                                    step,
                                    "approved",
                                    "cancelled during verification",
                                    false,
                                ));
                                finish_err!(TaskState::Cancelled, verr.to_string());
                            }
                            Err(verr) => {
                                step_timings.push((step_exec_ms, step_verify_ms));
                                step_state!(TaskState::Recovery);
                                let class = verr.failure_class();
                                if attempt < self.max_recovery_attempts
                                    && class.is_retryable()
                                    && step.action.is_safe_to_retry()
                                {
                                    attempt += 1;
                                    tracing::debug!(
                                        %task_id,
                                        action_id = %step.id,
                                        attempt,
                                        %class,
                                        "retrying after verification failure"
                                    );
                                    tokio::select! {
                                        () = cancel.cancelled() => {
                                            finish_err!(TaskState::Cancelled, "cancelled during recovery".to_string());
                                        }
                                        () = tokio::time::sleep(Duration::from_millis(25 * attempt as u64)) => {}
                                    }
                                    step_state!(TaskState::Replanning);
                                    continue;
                                }
                                audit.push(AuditEntry::record(
                                    task_id,
                                    step,
                                    "approved",
                                    verr.to_string(),
                                    false,
                                ));
                                finish_err!(TaskState::Failed, verr.to_string());
                            }
                        }
                    }
                    Err(err) if err.failure_class() == FailureClass::Cancelled => {
                        step_timings.push((step_exec_ms, 0));
                        audit.push(AuditEntry::record(
                            task_id,
                            step,
                            "approved",
                            "cancelled",
                            false,
                        ));
                        finish_err!(TaskState::Cancelled, err.to_string());
                    }
                    Err(err) => {
                        step_timings.push((step_exec_ms, 0));
                        step_state!(TaskState::Recovery);
                        let class = err.failure_class();

                        // SPEC.md §10.4 step 3: check whether goal already achieved before retrying.
                        if !matches!(step.verification, VerificationSpec::None)
                            && !step.verification.needs_baseline()
                            && !cancel.is_cancelled()
                            && run_with_cancel_deadline(
                                cancel,
                                Duration::from_millis(200),
                                executor.verify(&step.verification, Duration::from_millis(200)),
                            )
                            .await
                            .is_ok()
                        {
                            step_state!(TaskState::Verification);
                            outputs.push(ActionOutput::None);
                            audit.push(AuditEntry::record(
                                task_id,
                                step,
                                "approved",
                                "recovered: goal already satisfied",
                                true,
                            ));
                            break;
                        }

                        if attempt < self.max_recovery_attempts
                            && class.is_retryable()
                            && step.action.is_safe_to_retry()
                        {
                            attempt += 1;
                            tracing::debug!(
                                %task_id,
                                action_id = %step.id,
                                attempt,
                                %class,
                                "retrying safe action after failure"
                            );
                            tokio::select! {
                                () = cancel.cancelled() => {
                                    finish_err!(TaskState::Cancelled, "cancelled during recovery".to_string());
                                }
                                () = tokio::time::sleep(Duration::from_millis(25 * attempt as u64)) => {}
                            }
                            step_state!(TaskState::Replanning);
                            continue;
                        }

                        audit.push(AuditEntry::record(
                            task_id,
                            step,
                            "approved",
                            err.to_string(),
                            false,
                        ));
                        finish_err!(TaskState::Failed, err.to_string());
                    }
                }
            }
            if steered_mid_step || control.has_pending_steering() {
                break;
            }
        }

        step_state!(TaskState::Completed);
        TaskReport {
            task_id,
            final_state: state,
            state_history: history,
            outputs,
            audit,
            step_timings,
            error: None,
        }
    }

    /// Revalidates recorded workflow preconditions and replays steps through safety authorization.
    pub async fn replay_workflow(
        &self,
        store: &MemoryStore,
        workflow_name: &str,
        ctx: &WorkflowPreconditionContext,
        executor: &dyn ActionExecutor,
        approver: Option<&dyn ApprovalHandler>,
        cancel: &CancelToken,
    ) -> Result<TaskReport, AgentError> {
        if cancel.is_cancelled() {
            return Err(AgentError::Runtime(RuntimeError::Cancelled));
        }
        let workflow = store.get_workflow(workflow_name)?;
        let validation = validate_workflow(&workflow, ctx);
        if !validation.passed {
            return Err(AgentError::Failure {
                class: FailureClass::ValidationFailed,
                detail: format!(
                    "workflow `{workflow_name}` preconditions failed: {}",
                    validation.failures.join("; ")
                ),
            });
        }

        let steps: Vec<ActionStep> = workflow.steps.iter().map(|s| s.step.clone()).collect();
        let session = store.begin_session("workflow_replay", "{}")?;
        let task_id = TaskId(u64::try_from(workflow.id).unwrap_or(1));
        let report = self
            .execute_plan(task_id, steps, executor, approver, cancel)
            .await;

        let approvals = extract_approval_records(&report.audit);
        let summary = format!("workflow `{}` ({})", workflow.name, report.final_state);
        store.record_task_execution(
            &session.id,
            &format!("replay workflow: {}", workflow.name),
            Some(&summary),
            report.final_state,
            &report.audit,
            &approvals,
            report.error.as_deref(),
        )?;
        if let Err(err) = store.end_session(&session.id) {
            tracing::warn!(session_id = %session.id, error = %err, "failed to end workflow replay session");
        }

        if report.final_state == TaskState::Completed {
            store.touch_workflow_last_run(&workflow.name)?;
        }
        Ok(report)
    }
}

/// Rejects incompatible `assert_dom_change` specs attached to non-browser actions (e.g. a UIA
/// click on the browser's native New Tab button, where polling the previous tab's DOM stalls
/// until timeout and causes recovery to misfire) and `assert_screen_change` on headless actions.
fn verification_applies_to_action(action: &ActionKind, spec: &VerificationSpec) -> bool {
    match spec {
        VerificationSpec::AssertDomChange { .. } => matches!(
            action,
            ActionKind::BrowserNavigate { .. }
                | ActionKind::BrowserClick { .. }
                | ActionKind::BrowserType { .. }
        ),
        VerificationSpec::AssertScreenChange { .. } => !matches!(
            action,
            ActionKind::FsList { .. }
                | ActionKind::FsRead { .. }
                | ActionKind::FsWrite { .. }
                | ActionKind::FsDelete { .. }
                | ActionKind::FsMove { .. }
                | ActionKind::FsCopy { .. }
                | ActionKind::EditFile { .. }
                | ActionKind::ClipboardRead
                | ActionKind::ClipboardWrite { .. }
                | ActionKind::RunProcess { .. }
                | ActionKind::Wait { .. }
                | ActionKind::Observe { .. }
                | ActionKind::LookAtRegion { .. }
                | ActionKind::BrowserNavigate { .. }
                | ActionKind::BrowserExtract { .. }
        ),
        _ => true,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum StepLane<'a> {
    Barrier,
    Desktop,
    Launch,
    Process,
    Browser {
        port: u16,
        target_id: Option<&'a str>,
    },
    Fs {
        path: &'a Path,
        is_write: bool,
    },
}

fn classify_lane(action: &ActionKind) -> StepLane<'_> {
    match action {
        ActionKind::Wait { .. }
        | ActionKind::Observe { .. }
        | ActionKind::LookAtRegion { .. }
        | ActionKind::FocusWindow { .. }
        | ActionKind::WindowArrange { .. }
        | ActionKind::AnnotateScreen { .. } => StepLane::Barrier,
        ActionKind::LaunchApp { .. } => StepLane::Launch,
        ActionKind::RunProcess { .. } => StepLane::Process,
        ActionKind::BrowserNavigate {
            endpoint_port,
            target_id,
            ..
        }
        | ActionKind::BrowserExtract {
            endpoint_port,
            target_id,
            ..
        }
        | ActionKind::BrowserClick {
            endpoint_port,
            target_id,
            ..
        }
        | ActionKind::BrowserType {
            endpoint_port,
            target_id,
            ..
        } => StepLane::Browser {
            port: *endpoint_port,
            target_id: target_id.as_deref(),
        },
        ActionKind::FsList { path } | ActionKind::FsRead { path } => StepLane::Fs {
            path: path.as_path(),
            is_write: false,
        },
        ActionKind::FsWrite { path, .. }
        | ActionKind::FsDelete { path }
        | ActionKind::FsMove { to: path, .. }
        | ActionKind::FsCopy { to: path, .. }
        | ActionKind::EditFile { path, .. } => StepLane::Fs {
            path: path.as_path(),
            is_write: true,
        },
        ActionKind::ClipboardRead | ActionKind::ClipboardWrite { .. } => StepLane::Barrier,
        ActionKind::MoveMouse { .. }
        | ActionKind::Click { .. }
        | ActionKind::DoubleClick { .. }
        | ActionKind::Drag { .. }
        | ActionKind::DrawCanvas { .. }
        | ActionKind::Scroll { .. }
        | ActionKind::MouseHold { .. }
        | ActionKind::TypeText { .. }
        | ActionKind::PressKey { .. }
        | ActionKind::KeyHold { .. }
        | ActionKind::InvokeControl { .. }
        | ActionKind::SetControlValue { .. }
        | ActionKind::SelectControlItem { .. } => StepLane::Desktop,
    }
}

fn paths_overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn lanes_conflict(a: &StepLane<'_>, b: &StepLane<'_>) -> bool {
    use StepLane::*;
    match (a, b) {
        (Barrier, _) | (_, Barrier) => true,
        (Desktop, Desktop) => true,
        (Process, Fs { .. }) | (Fs { .. }, Process) | (Process, Process) => true,
        (
            Browser {
                port: p1,
                target_id: t1,
            },
            Browser {
                port: p2,
                target_id: t2,
            },
        ) => p1 == p2 && (t1.is_none() || t2.is_none() || t1 == t2),
        (
            Fs {
                path: p1,
                is_write: w1,
            },
            Fs {
                path: p2,
                is_write: w2,
            },
        ) => (*w1 || *w2) && paths_overlap(p1, p2),
        _ => false,
    }
}

/// Groups consecutive steps into conflict-free waves while keeping ordering barriers exact.
fn partition_waves(steps: &[ActionStep]) -> Vec<Vec<&ActionStep>> {
    let mut waves: Vec<Vec<&ActionStep>> = Vec::new();
    let mut cur_wave: Vec<&ActionStep> = Vec::new();
    let mut cur_lanes: Vec<StepLane<'_>> = Vec::new();

    for step in steps {
        let lane = classify_lane(&step.action);
        if matches!(lane, StepLane::Barrier) {
            if !cur_wave.is_empty() {
                waves.push(std::mem::take(&mut cur_wave));
                cur_lanes.clear();
            }
            waves.push(vec![step]);
            continue;
        }
        if cur_lanes
            .iter()
            .any(|existing| lanes_conflict(existing, &lane))
        {
            waves.push(std::mem::take(&mut cur_wave));
            cur_lanes.clear();
        }
        cur_lanes.push(lane);
        cur_wave.push(step);
    }
    if !cur_wave.is_empty() {
        waves.push(cur_wave);
    }
    waves
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use seadive_core::{ActionId, WindowId};

    use super::*;

    fn mk(id: u64, action: ActionKind) -> ActionStep {
        ActionStep {
            id: ActionId(id),
            action,
            timeout_ms: 1000,
            verification: VerificationSpec::None,
        }
    }

    #[test]
    fn assert_dom_change_applies_only_to_browser_actions() {
        let dom_assert = VerificationSpec::AssertDomChange {
            endpoint_port: 9222,
            target_id: None,
        };
        assert!(verification_applies_to_action(
            &ActionKind::BrowserClick {
                endpoint_port: 9222,
                target_id: None,
                selector: "#btn".to_string(),
            },
            &dom_assert
        ));
        assert!(verification_applies_to_action(
            &ActionKind::BrowserNavigate {
                endpoint_port: 9222,
                target_id: None,
                url: "https://example.com".to_string(),
            },
            &dom_assert
        ));
        assert!(
            !verification_applies_to_action(
                &ActionKind::InvokeControl {
                    target: seadive_core::UiTargetRef {
                        window: WindowId(1),
                        runtime_id: vec![1],
                        fallback_query: seadive_core::UiQuery {
                            name: Some("New Tab".to_string()),
                            automation_id: None,
                            control_type: None,
                            max_results: 4,
                        },
                    },
                },
                &dom_assert
            ),
            "UIA New Tab click must not poll old-tab DOM for assert_dom_change"
        );
        assert!(verification_applies_to_action(
            &ActionKind::Click {
                target: seadive_core::ActionTarget::ScreenPoint(seadive_core::ScreenPoint {
                    x: 10,
                    y: 10,
                }),
                button: seadive_core::MouseButtonKind::Left,
            },
            &VerificationSpec::AssertScreenChange {
                rect: None,
                min_change_ratio_bps: None,
            }
        ));
    }

    #[test]
    fn assert_screen_change_skipped_for_headless_actions() {
        let screen_assert = VerificationSpec::AssertScreenChange {
            rect: None,
            min_change_ratio_bps: None,
        };
        for headless in [
            ActionKind::RunProcess {
                executable: "python".to_string(),
                args: vec!["-c".to_string(), "pass".to_string()],
                working_dir: None,
            },
            ActionKind::FsWrite {
                path: PathBuf::from("a.txt"),
                content: "ok".to_string(),
                create_dirs: false,
            },
            ActionKind::FsList {
                path: PathBuf::from("."),
            },
            ActionKind::FsRead {
                path: PathBuf::from("a.txt"),
            },
            ActionKind::EditFile {
                path: PathBuf::from("a.txt"),
                old_text: "a".to_string(),
                new_text: "b".to_string(),
                replace_all: false,
            },
            ActionKind::BrowserExtract {
                endpoint_port: 9222,
                target_id: None,
                selector: "body".to_string(),
            },
        ] {
            assert!(
                !verification_applies_to_action(&headless, &screen_assert),
                "headless action {headless:?} must not block on assert_screen_change"
            );
        }
        assert!(verification_applies_to_action(
            &ActionKind::DrawCanvas {
                canvas_rect: seadive_core::Rect {
                    left: 0,
                    top: 0,
                    right: 100,
                    bottom: 100,
                },
                preserve_aspect: true,
                strokes: Vec::new(),
            },
            &screen_assert
        ));
    }

    #[test]
    fn partitions_disjoint_lanes_in_parallel_and_keeps_dependencies_serial() {
        let steps = vec![
            mk(
                1,
                ActionKind::LaunchApp {
                    executable: "notepad.exe".to_string(),
                    args: Vec::new(),
                    working_dir: None,
                },
            ),
            mk(
                2,
                ActionKind::FsWrite {
                    path: PathBuf::from("C:/tmp/a.txt"),
                    content: "hi".to_string(),
                    create_dirs: false,
                },
            ),
            mk(
                3,
                ActionKind::BrowserNavigate {
                    endpoint_port: 9222,
                    target_id: Some("tab-1".to_string()),
                    url: "https://example.com".to_string(),
                },
            ),
            mk(
                4,
                ActionKind::BrowserExtract {
                    endpoint_port: 9222,
                    target_id: Some("tab-2".to_string()),
                    selector: "h1".to_string(),
                },
            ),
            mk(
                5,
                ActionKind::BrowserClick {
                    endpoint_port: 9222,
                    target_id: Some("tab-1".to_string()),
                    selector: "button".to_string(),
                },
            ),
            mk(
                6,
                ActionKind::FsRead {
                    path: PathBuf::from("C:/tmp/a.txt"),
                },
            ),
            mk(
                7,
                ActionKind::RunProcess {
                    executable: "cmd.exe".to_string(),
                    args: vec!["/C".to_string(), "echo".to_string(), "ok".to_string()],
                    working_dir: None,
                },
            ),
            mk(
                8,
                ActionKind::FocusWindow {
                    window: WindowId(10),
                },
            ),
            mk(
                9,
                ActionKind::PressKey {
                    keys: vec!["enter".to_string()],
                },
            ),
        ];

        let waves = partition_waves(&steps);
        assert_eq!(waves.len(), 5);
        assert_eq!(waves[0].len(), 4); // launch + fs_write(a) + nav(tab-1) + extract(tab-2)
        assert_eq!(waves[1].len(), 2); // click(tab-1) + fs_read(a)
        assert_eq!(waves[2].len(), 1); // run_process (conflicts with fs)
        assert_eq!(waves[3].len(), 1); // focus_window (barrier)
        assert_eq!(waves[4].len(), 1); // press_key
    }

    #[tokio::test]
    async fn executes_disjoint_lane_wave_concurrently_and_preserves_output_order() {
        use std::future::Future;
        use std::pin::Pin;
        use std::time::Instant;

        struct DelayExec;
        impl ActionExecutor for DelayExec {
            fn execute<'a>(
                &'a self,
                action: &'a ActionKind,
                _cancel: &'a CancelToken,
            ) -> Pin<Box<dyn Future<Output = Result<ActionOutput, AgentError>> + Send + 'a>>
            {
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    Ok(ActionOutput::Text(action.target_summary()))
                })
            }

            fn verify<'a>(
                &'a self,
                _spec: &'a VerificationSpec,
                _timeout: Duration,
            ) -> Pin<Box<dyn Future<Output = Result<(), AgentError>> + Send + 'a>> {
                Box::pin(async { Ok(()) })
            }
        }

        let steps = vec![
            mk(
                1,
                ActionKind::LaunchApp {
                    executable: "app-a".to_string(),
                    args: Vec::new(),
                    working_dir: None,
                },
            ),
            mk(
                2,
                ActionKind::BrowserExtract {
                    endpoint_port: 9222,
                    target_id: Some("tab-1".to_string()),
                    selector: "h1".to_string(),
                },
            ),
            mk(
                3,
                ActionKind::BrowserExtract {
                    endpoint_port: 9222,
                    target_id: Some("tab-2".to_string()),
                    selector: "h2".to_string(),
                },
            ),
        ];

        let t0 = Instant::now();
        let report = Orchestrator::default()
            .execute_plan(TaskId(99), steps, &DelayExec, None, &CancelToken::new())
            .await;
        let elapsed = t0.elapsed();

        assert_eq!(report.final_state, TaskState::Completed);
        assert_eq!(report.outputs.len(), 3);
        assert!(
            matches!(&report.outputs[0], ActionOutput::Text(s) if s.contains("app-a"))
                && matches!(&report.outputs[1], ActionOutput::Text(s) if s.contains("h1"))
                && matches!(&report.outputs[2], ActionOutput::Text(s) if s.contains("h2"))
        );
        // 3 x 60ms sequential = 180ms+; parallel wave must finish well under 150ms.
        assert!(
            elapsed < Duration::from_millis(150),
            "expected concurrent wave execution (<150ms), took {elapsed:?}"
        );
    }
}
