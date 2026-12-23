use std::collections::VecDeque;

use seadive_agent::AgentEvent;
use seadive_core::TaskState;
use seadive_session::{SessionEvent, ellipsize, format_user_error};

/// Maximum structured timeline entries retained in the current GUI session.
pub const MAX_TIMELINE_ENTRIES: usize = 300;

/// Semantic category for each step in Seadive's execution timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineKind {
    Command,
    Observation,
    Planning,
    Verification,
    Approval,
    Steered,
    Retry,
    Question,
    Completed,
    Warning,
    Failure,
}

impl TimelineKind {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Command => "Task",
            Self::Observation => "Observe",
            Self::Planning => "Plan",
            Self::Verification => "Verify",
            Self::Approval => "Approval",
            Self::Steered => "Steered",
            Self::Retry => "Retry",
            Self::Question => "Question",
            Self::Completed => "Complete",
            Self::Warning => "Warning",
            Self::Failure => "Failed",
        }
    }
}

/// Optional structured details shown when a timeline row is expanded.
#[derive(Debug, Clone, Default)]
pub struct TimelineMeta {
    pub permission_class: Option<String>,
    pub target: Option<String>,
    pub authorization: Option<String>,
    pub outcome: Option<String>,
    pub latency_ms: Option<u64>,
    pub has_screenshot: bool,
    pub turn: Option<usize>,
}

/// Typed, human-readable execution step recorded strictly from live `SessionEvent`s.
/// Never stores raw internal chain-of-thought.
#[derive(Debug, Clone)]
pub struct TimelineEntry {
    pub id: u64,
    pub kind: TimelineKind,
    pub title: String,
    pub detail: Option<String>,
    pub meta: TimelineMeta,
}

impl TimelineEntry {
    #[must_use]
    pub fn has_expandable_details(&self) -> bool {
        self.detail.as_deref().is_some_and(|s| !s.is_empty())
            || self.meta.target.is_some()
            || self.meta.outcome.is_some()
            || self.meta.authorization.is_some()
            || self.meta.permission_class.is_some()
            || self.meta.latency_ms.is_some()
    }
}

/// Maintains the live structured execution timeline for the active GUI session.
#[derive(Default)]
pub struct ExecutionTimeline {
    next_id: u64,
    pub active_instruction: Option<String>,
    pub active_turn: usize,
    pub entries: VecDeque<TimelineEntry>,
}

impl ExecutionTimeline {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.active_instruction = None;
        self.active_turn = 0;
        self.entries.clear();
    }

    pub fn push_command(&mut self, instruction: &str) {
        self.active_instruction = Some(instruction.to_string());
        self.active_turn = 0;
        self.push_entry(
            TimelineKind::Command,
            instruction.to_string(),
            None,
            TimelineMeta::default(),
        );
    }

    fn push_entry(
        &mut self,
        kind: TimelineKind,
        title: String,
        detail: Option<String>,
        meta: TimelineMeta,
    ) {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        if self.entries.len() >= MAX_TIMELINE_ENTRIES {
            self.entries.pop_front();
        }
        self.entries.push_back(TimelineEntry {
            id,
            kind,
            title,
            detail,
            meta,
        });
    }

    /// Consumes a live [`SessionEvent`] reference without mutating `SessionState`.
    pub fn record_event(&mut self, ev: &SessionEvent) {
        match ev {
            SessionEvent::Agent(ae) => match ae {
                AgentEvent::Observing { turn } => {
                    self.active_turn = *turn;
                }
                AgentEvent::Observed {
                    turn,
                    window_title,
                    browser_url,
                    has_screenshot,
                } => {
                    let target = window_title
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .map_or_else(|| "Active desktop".to_string(), |t| ellipsize(t, 88));
                    let detail = match (browser_url.as_deref(), *has_screenshot) {
                        (Some(url), true) if !url.is_empty() => {
                            Some(format!("Browser: {url} · Screenshot captured"))
                        }
                        (Some(url), false) if !url.is_empty() => Some(format!("Browser: {url}")),
                        (_, true) => Some("On-demand screenshot captured".to_string()),
                        _ => None,
                    };
                    self.push_entry(
                        TimelineKind::Observation,
                        format!("Observed {target}"),
                        detail,
                        TimelineMeta {
                            turn: Some(*turn),
                            has_screenshot: *has_screenshot,
                            target: window_title.clone(),
                            ..TimelineMeta::default()
                        },
                    );
                }
                AgentEvent::Planning { turn } => {
                    self.active_turn = *turn;
                }
                AgentEvent::Planned {
                    turn,
                    done,
                    summary,
                    display_text,
                    step_count,
                    model_latency_ms,
                } => {
                    let concise = display_text
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            let s = summary.trim();
                            (!s.is_empty()).then_some(s)
                        })
                        .map(|s| ellipsize(s, 140))
                        .unwrap_or_else(|| {
                            if *done {
                                "Preparing final summary".to_string()
                            } else {
                                format!("Planned {step_count} step(s)")
                            }
                        });
                    let detail = if display_text.is_some()
                        && !summary.trim().is_empty()
                        && summary.trim() != display_text.as_deref().unwrap_or("").trim()
                    {
                        Some(ellipsize(summary.trim(), 220))
                    } else {
                        None
                    };
                    self.push_entry(
                        TimelineKind::Planning,
                        concise,
                        detail,
                        TimelineMeta {
                            turn: Some(*turn),
                            latency_ms: Some(*model_latency_ms),
                            ..TimelineMeta::default()
                        },
                    );
                }
                AgentEvent::TurnExecuted {
                    turn,
                    final_state: _,
                    audit,
                    error,
                } => {
                    for entry in audit {
                        let is_noise_wait = entry.target.starts_with("wait(")
                            || entry.target.starts_with("observe(");
                        if is_noise_wait && entry.verified && entry.authorization_result != "denied"
                        {
                            continue;
                        }
                        let denied = entry.authorization_result == "denied";
                        let kind = if denied {
                            TimelineKind::Warning
                        } else if entry.verified {
                            TimelineKind::Verification
                        } else {
                            TimelineKind::Failure
                        };
                        let outcome_summary = if denied {
                            "Denied by user or policy".to_string()
                        } else {
                            ellipsize(&format_user_error(&entry.outcome), 140)
                        };
                        let title = if denied {
                            format!("Denied {}", ellipsize(&entry.target, 76))
                        } else if entry.verified {
                            format!("Verified {}", ellipsize(&entry.target, 76))
                        } else {
                            format!("Action failed: {}", ellipsize(&entry.target, 70))
                        };
                        self.push_entry(
                            kind,
                            title,
                            Some(outcome_summary.clone()),
                            TimelineMeta {
                                turn: Some(*turn),
                                permission_class: Some(entry.category.to_string()),
                                target: Some(entry.target.clone()),
                                authorization: Some(entry.authorization_result.clone()),
                                outcome: Some(outcome_summary),
                                ..TimelineMeta::default()
                            },
                        );
                    }
                    if let Some(err) = error {
                        let already = audit
                            .last()
                            .is_some_and(|e| !e.verified || e.authorization_result == "denied");
                        if !already {
                            self.push_entry(
                                TimelineKind::Failure,
                                ellipsize(&format_user_error(err), 140),
                                None,
                                TimelineMeta {
                                    turn: Some(*turn),
                                    ..TimelineMeta::default()
                                },
                            );
                        }
                    }
                }
                AgentEvent::Steered { note } => {
                    self.push_entry(
                        TimelineKind::Steered,
                        format!("Steered: {}", ellipsize(note, 110)),
                        None,
                        TimelineMeta::default(),
                    );
                }
                AgentEvent::Retrying { turn, reason } => {
                    self.push_entry(
                        TimelineKind::Retry,
                        "Retrying after rejected plan".to_string(),
                        Some(ellipsize(reason, 180)),
                        TimelineMeta {
                            turn: Some(*turn),
                            ..TimelineMeta::default()
                        },
                    );
                }
                AgentEvent::Question { text } => {
                    self.push_entry(
                        TimelineKind::Question,
                        ellipsize(text, 140),
                        None,
                        TimelineMeta::default(),
                    );
                }
                AgentEvent::OverlayUpdated { .. }
                | AgentEvent::TurnTelemetry { .. }
                | AgentEvent::FastPathTriggered { .. }
                | AgentEvent::ObserveBreakdown { .. }
                | AgentEvent::StepTelemetry { .. } => {}
            },
            SessionEvent::ApprovalNeeded {
                step, fingerprint, ..
            } => {
                let fp = &fingerprint[..12.min(fingerprint.len())];
                self.push_entry(
                    TimelineKind::Approval,
                    format!("Approval requested: {}", step.action.friendly_description()),
                    Some(format!("{} (ID {fp})", step.action.target_summary())),
                    TimelineMeta {
                        permission_class: Some(step.action.permission_class().to_string()),
                        target: Some(step.action.target_summary()),
                        ..TimelineMeta::default()
                    },
                );
            }
            SessionEvent::TaskFinished {
                final_state,
                turns_executed,
                summary,
                error,
            } => {
                if let Some(err) = error {
                    let is_cancel = *final_state == TaskState::Cancelled;
                    self.push_entry(
                        if is_cancel {
                            TimelineKind::Warning
                        } else {
                            TimelineKind::Failure
                        },
                        if is_cancel {
                            format!("Task cancelled after {turns_executed} turn(s)")
                        } else {
                            format!("Task failed after {turns_executed} turn(s)")
                        },
                        Some(ellipsize(&format_user_error(err), 200)),
                        TimelineMeta::default(),
                    );
                } else {
                    self.push_entry(
                        TimelineKind::Completed,
                        format!("Completed in {turns_executed} turn(s)"),
                        (!summary.trim().is_empty()).then(|| summary.trim().to_string()),
                        TimelineMeta::default(),
                    );
                }
            }
            SessionEvent::VoiceTranscript {
                text,
                inference_ms,
                audio_duration_ms,
                ..
            } => {
                self.push_entry(
                    TimelineKind::Command,
                    format!("Voice: \"{}\"", ellipsize(text, 110)),
                    Some(format!(
                        "Transcribed locally in {inference_ms} ms ({audio_duration_ms} ms audio)"
                    )),
                    TimelineMeta {
                        latency_ms: Some(*inference_ms),
                        ..TimelineMeta::default()
                    },
                );
            }
            SessionEvent::VoiceError { error, .. } => {
                self.push_entry(
                    TimelineKind::Warning,
                    "Voice capture error".to_string(),
                    Some(ellipsize(error, 180)),
                    TimelineMeta::default(),
                );
            }
            SessionEvent::VoiceSilence { .. }
            | SessionEvent::VoiceSttLoaded(_)
            | SessionEvent::VoiceModelReady(_)
            | SessionEvent::HandsFreeSpeechStarted { .. }
            | SessionEvent::HandsFreeStarted { .. }
            | SessionEvent::Notch(_)
            | SessionEvent::Overlay(_)
            | SessionEvent::RuntimeWarmed { .. }
            | SessionEvent::ProviderModelsLoaded { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_records_structured_agent_lifecycle() {
        let mut tl = ExecutionTimeline::new();
        tl.push_command("Open Notepad");
        tl.record_event(&SessionEvent::Agent(AgentEvent::Observed {
            turn: 1,
            window_title: Some("Desktop".to_string()),
            browser_url: None,
            has_screenshot: false,
        }));
        tl.record_event(&SessionEvent::Agent(AgentEvent::Planned {
            turn: 1,
            done: false,
            summary: "Launch Notepad".to_string(),
            display_text: Some("Opening Notepad now.".to_string()),
            step_count: 1,
            model_latency_ms: 420,
        }));
        tl.record_event(&SessionEvent::TaskFinished {
            final_state: TaskState::Completed,
            turns_executed: 1,
            summary: "Notepad is open.".to_string(),
            error: None,
        });
        assert_eq!(tl.entries.len(), 4);
        assert_eq!(tl.entries[0].kind, TimelineKind::Command);
        assert_eq!(tl.entries[1].kind, TimelineKind::Observation);
        assert_eq!(tl.entries[2].kind, TimelineKind::Planning);
        assert_eq!(tl.entries[2].title, "Opening Notepad now.");
        assert_eq!(tl.entries[3].kind, TimelineKind::Completed);
    }
}
