use std::time::Duration;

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

        for step in &steps {
            match control.wait_if_paused_or_steered().await {
                Ok(true) => break,
                Ok(false) => {}
                Err(RuntimeError::Cancelled) => {
                    finish_err!(TaskState::Cancelled, "task cancelled".to_string());
                }
                Err(err) => finish_err!(TaskState::Failed, err.to_string()),
            }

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

                if steered_mid_step {
                    step_state!(TaskState::Observation);
                    step_state!(TaskState::Verification);
                    break;
                }

                match timed_exec {
                    Ok(output) => {
                        step_state!(TaskState::Observation);
                        step_state!(TaskState::Verification);

                        let verify_res = run_with_cancel_deadline(
                            cancel,
                            timeout,
                            executor.verify(&step.verification, timeout),
                        )
                        .await;

                        match verify_res {
                            Ok(()) => {
                                let outcome = summarize_action_outcome(&output);
                                outputs.push(output);
                                audit.push(AuditEntry::record(
                                    task_id, step, "approved", outcome, true,
                                ));
                                break;
                            }
                            Err(verr) if verr.failure_class() == FailureClass::Cancelled => {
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
                        step_state!(TaskState::Recovery);
                        let class = err.failure_class();

                        // SPEC.md §10.4 step 3: check whether goal already achieved before retrying.
                        if !matches!(step.verification, VerificationSpec::None)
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
