use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use seadive_runtime::CancelToken;

use crate::context::CompactContext;
use crate::error::IntelligenceError;
use crate::parser::{AgentPlan, Interpretation, RecoveryPlan, TurnPlan};
use crate::provider::{IntelligenceProvider, RecoveryContext};

/// Deterministic offline provider used in tests and offline dry runs (`SPEC.md` §6.2).
#[derive(Debug, Clone)]
pub struct MockProvider {
    plan: AgentPlan,
    turn_plans: Option<Arc<Mutex<VecDeque<TurnPlan>>>>,
    interpretation: Interpretation,
    recovery: RecoveryPlan,
    transcript: String,
}

impl MockProvider {
    /// Creates a single-shot [`MockProvider`] returning `plan`.
    #[must_use]
    pub fn with_plan(plan: AgentPlan) -> Self {
        Self {
            plan,
            turn_plans: None,
            interpretation: Interpretation {
                summary: "mock interpretation".to_string(),
                needs_vision: false,
                target_candidates: Vec::new(),
            },
            recovery: RecoveryPlan {
                should_retry: false,
                reason: "mock recovery disabled".to_string(),
                replacement_steps: Vec::new(),
            },
            transcript: "mock voice command".to_string(),
        }
    }

    /// Creates a stateful iterative [`MockProvider`] yielding queued [`TurnPlan`] items sequentially.
    #[must_use]
    pub fn with_turn_plans(turns: Vec<TurnPlan>) -> Self {
        let fallback = turns.first().map_or_else(
            || AgentPlan {
                summary: "empty mock plan".to_string(),
                steps: Vec::new(),
            },
            |t| AgentPlan {
                summary: t.summary.clone(),
                steps: t.steps.clone(),
            },
        );
        let mut provider = Self::with_plan(fallback);
        provider.turn_plans = Some(Arc::new(Mutex::new(turns.into())));
        provider
    }

    /// Sets the synthetic voice transcript returned by `transcribe_wav`.
    #[must_use]
    pub fn with_transcript(mut self, transcript: impl Into<String>) -> Self {
        self.transcript = transcript.into();
        self
    }
}

impl IntelligenceProvider for MockProvider {
    fn plan<'a>(
        &'a self,
        _ctx: &'a CompactContext,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<AgentPlan, IntelligenceError>> + Send + 'a>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(IntelligenceError::Cancelled);
            }
            Ok(self.plan.clone())
        })
    }

    fn plan_turn<'a>(
        &'a self,
        _ctx: &'a CompactContext,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnPlan, IntelligenceError>> + Send + 'a>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(IntelligenceError::Cancelled);
            }
            if let Some(queue) = &self.turn_plans {
                let mut guard =
                    queue
                        .lock()
                        .map_err(|_| IntelligenceError::ProviderUnavailable {
                            detail: "mock turn queue poisoned".to_string(),
                        })?;
                if let Some(next) = guard.pop_front() {
                    return Ok(next);
                }
                return Ok(TurnPlan {
                    done: true,
                    summary: "mock turns exhausted".to_string(),
                    display_text: None,
                    question: None,
                    needs_vision: false,
                    blocked: false,
                    steps: Vec::new(),
                });
            }
            Ok(TurnPlan {
                done: true,
                summary: self.plan.summary.clone(),
                display_text: None,
                question: None,
                needs_vision: false,
                blocked: false,
                steps: self.plan.steps.clone(),
            })
        })
    }

    fn interpret<'a>(
        &'a self,
        _ctx: &'a CompactContext,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<Interpretation, IntelligenceError>> + Send + 'a>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(IntelligenceError::Cancelled);
            }
            Ok(self.interpretation.clone())
        })
    }

    fn recover<'a>(
        &'a self,
        _ctx: &'a CompactContext,
        _failure: &'a RecoveryContext,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<RecoveryPlan, IntelligenceError>> + Send + 'a>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(IntelligenceError::Cancelled);
            }
            Ok(self.recovery.clone())
        })
    }

    fn transcribe_wav<'a>(
        &'a self,
        _wav_bytes: &'a [u8],
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<String, IntelligenceError>> + Send + 'a>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(IntelligenceError::Cancelled);
            }
            Ok(self.transcript.clone())
        })
    }
}
