use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use seadive_agent::{AgentEvent, AgentEventSink};
use seadive_core::TaskState;
use seadive_windows::current_process_resources;
use serde::{Deserialize, Serialize};

use crate::schema::{ActionExecTrace, ApiCallTrace, ObserveTimings, TurnTrace};

/// Per-million-token pricing entry for one model or provider prefix.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelPrice {
    pub match_prefix: String,
    pub input_per_mtok_usd: f64,
    pub cached_input_per_mtok_usd: f64,
    pub output_per_mtok_usd: f64,
}

/// Configurable pricing table (TOML/JSON) for USD cost estimation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PricingTable {
    pub models: Vec<ModelPrice>,
}

impl Default for PricingTable {
    fn default() -> Self {
        Self {
            models: vec![
                // Local / loopback endpoints always cost $0.
                ModelPrice {
                    match_prefix: "local".into(),
                    input_per_mtok_usd: 0.0,
                    cached_input_per_mtok_usd: 0.0,
                    output_per_mtok_usd: 0.0,
                },
                // OpenAI
                ModelPrice {
                    match_prefix: "gpt-4.1-mini".into(),
                    input_per_mtok_usd: 0.40,
                    cached_input_per_mtok_usd: 0.10,
                    output_per_mtok_usd: 1.60,
                },
                ModelPrice {
                    match_prefix: "gpt-4.1-nano".into(),
                    input_per_mtok_usd: 0.10,
                    cached_input_per_mtok_usd: 0.025,
                    output_per_mtok_usd: 0.40,
                },
                ModelPrice {
                    match_prefix: "gpt-4.1".into(),
                    input_per_mtok_usd: 2.00,
                    cached_input_per_mtok_usd: 0.50,
                    output_per_mtok_usd: 8.00,
                },
                ModelPrice {
                    match_prefix: "gpt-4o-mini".into(),
                    input_per_mtok_usd: 0.15,
                    cached_input_per_mtok_usd: 0.075,
                    output_per_mtok_usd: 0.60,
                },
                ModelPrice {
                    match_prefix: "gpt-4o".into(),
                    input_per_mtok_usd: 2.50,
                    cached_input_per_mtok_usd: 1.25,
                    output_per_mtok_usd: 10.00,
                },
                ModelPrice {
                    match_prefix: "gpt-5".into(),
                    input_per_mtok_usd: 1.25,
                    cached_input_per_mtok_usd: 0.125,
                    output_per_mtok_usd: 10.00,
                },
                ModelPrice {
                    match_prefix: "o4-mini".into(),
                    input_per_mtok_usd: 1.10,
                    cached_input_per_mtok_usd: 0.275,
                    output_per_mtok_usd: 4.40,
                },
                // Google Gemini
                ModelPrice {
                    match_prefix: "gemini-2.5-flash-lite".into(),
                    input_per_mtok_usd: 0.10,
                    cached_input_per_mtok_usd: 0.025,
                    output_per_mtok_usd: 0.40,
                },
                ModelPrice {
                    match_prefix: "gemini-2.5-flash".into(),
                    input_per_mtok_usd: 0.30,
                    cached_input_per_mtok_usd: 0.075,
                    output_per_mtok_usd: 2.50,
                },
                ModelPrice {
                    match_prefix: "gemini-2.5-pro".into(),
                    input_per_mtok_usd: 1.25,
                    cached_input_per_mtok_usd: 0.31,
                    output_per_mtok_usd: 10.00,
                },
                ModelPrice {
                    match_prefix: "gemini-3".into(),
                    input_per_mtok_usd: 0.50,
                    cached_input_per_mtok_usd: 0.125,
                    output_per_mtok_usd: 3.00,
                },
                // Anthropic
                ModelPrice {
                    match_prefix: "claude-sonnet-4".into(),
                    input_per_mtok_usd: 3.00,
                    cached_input_per_mtok_usd: 0.30,
                    output_per_mtok_usd: 15.00,
                },
                ModelPrice {
                    match_prefix: "claude-haiku".into(),
                    input_per_mtok_usd: 0.80,
                    cached_input_per_mtok_usd: 0.08,
                    output_per_mtok_usd: 4.00,
                },
                ModelPrice {
                    match_prefix: "claude-opus".into(),
                    input_per_mtok_usd: 15.00,
                    cached_input_per_mtok_usd: 1.50,
                    output_per_mtok_usd: 75.00,
                },
                // DeepSeek
                ModelPrice {
                    match_prefix: "deepseek-chat".into(),
                    input_per_mtok_usd: 0.27,
                    cached_input_per_mtok_usd: 0.07,
                    output_per_mtok_usd: 1.10,
                },
                ModelPrice {
                    match_prefix: "deepseek-reasoner".into(),
                    input_per_mtok_usd: 0.55,
                    cached_input_per_mtok_usd: 0.14,
                    output_per_mtok_usd: 2.19,
                },
                // Groq
                ModelPrice {
                    match_prefix: "llama-3.3-70b".into(),
                    input_per_mtok_usd: 0.59,
                    cached_input_per_mtok_usd: 0.59,
                    output_per_mtok_usd: 0.79,
                },
                ModelPrice {
                    match_prefix: "meta-llama/llama-4".into(),
                    input_per_mtok_usd: 0.11,
                    cached_input_per_mtok_usd: 0.11,
                    output_per_mtok_usd: 0.34,
                },
                // OpenRouter fallback prefixes
                ModelPrice {
                    match_prefix: "openai/gpt-4.1-mini".into(),
                    input_per_mtok_usd: 0.40,
                    cached_input_per_mtok_usd: 0.10,
                    output_per_mtok_usd: 1.60,
                },
                ModelPrice {
                    match_prefix: "google/gemini-2.5-flash".into(),
                    input_per_mtok_usd: 0.30,
                    cached_input_per_mtok_usd: 0.075,
                    output_per_mtok_usd: 2.50,
                },
                ModelPrice {
                    match_prefix: "anthropic/claude-sonnet-4".into(),
                    input_per_mtok_usd: 3.00,
                    cached_input_per_mtok_usd: 0.30,
                    output_per_mtok_usd: 15.00,
                },
            ],
        }
    }
}

impl PricingTable {
    /// Loads a pricing table from `.toml` or `.json`.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let raw = std::fs::read_to_string(path)?;
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            Ok(serde_json::from_str(&raw)?)
        } else {
            Ok(toml::from_str(&raw)?)
        }
    }

    /// Estimates USD cost for one API call. Loopback/local endpoints always cost `$0.0`.
    #[must_use]
    pub fn estimate_cost(
        &self,
        endpoint: &str,
        model: &str,
        prompt_tokens: u64,
        cached_tokens: u64,
        completion_tokens: u64,
    ) -> f64 {
        if seadive_core::is_loopback_provider_url(endpoint) {
            return 0.0;
        }
        let lower = model.trim().to_ascii_lowercase();
        let trimmed = lower.rsplit('/').next().unwrap_or(&lower);
        let matched = self
            .models
            .iter()
            .filter(|m| {
                let p = m.match_prefix.to_ascii_lowercase();
                lower.starts_with(&p) || trimmed.starts_with(&p)
            })
            .max_by_key(|m| m.match_prefix.len());
        let Some(price) = matched else {
            return 0.0;
        };
        let cached = cached_tokens.min(prompt_tokens);
        let uncached = prompt_tokens.saturating_sub(cached);
        (uncached as f64 * price.input_per_mtok_usd
            + cached as f64 * price.cached_input_per_mtok_usd
            + completion_tokens as f64 * price.output_per_mtok_usd)
            / 1_000_000.0
    }
}

/// Snapshot of collected per-task telemetry.
#[derive(Debug, Clone, Default)]
pub struct CollectedTelemetry {
    pub turns: Vec<TurnTrace>,
    pub fast_path_triggered: bool,
    pub fast_path_kind: Option<String>,
    pub time_to_first_action_ms: Option<u64>,
    pub has_no_change_stuck: bool,
    pub repeated_retries: usize,
    pub saw_api_error: bool,
    pub saw_denied_action: bool,
}

struct InnerState {
    started_at: Instant,
    provider: String,
    model: String,
    endpoint: String,
    pricing: PricingTable,
    turns: Vec<TurnTrace>,
    turn_starts: Vec<(usize, Instant)>,
    call_counter: usize,
    fast_path_triggered: bool,
    fast_path_kind: Option<String>,
    first_action_ms: Option<u64>,
    no_change_count: usize,
    repeated_retries: usize,
    saw_api_error: bool,
    saw_denied_action: bool,
}

impl InnerState {
    fn ensure_turn(&mut self, turn: usize) -> &mut TurnTrace {
        if let Some(pos) = self.turns.iter().position(|t| t.turn_index == turn) {
            return &mut self.turns[pos];
        }
        let start_offset = self
            .turn_starts
            .iter()
            .find(|(t, _)| *t == turn)
            .map_or_else(
                || self.started_at.elapsed().as_millis() as u64,
                |(_, ins)| ins.duration_since(self.started_at).as_millis() as u64,
            );
        self.turns.push(TurnTrace {
            turn_index: turn,
            turn_start_offset_ms: start_offset,
            ..Default::default()
        });
        let idx = self.turns.len() - 1;
        &mut self.turns[idx]
    }

    fn close_turn_timing(&mut self, turn: usize) {
        let now = Instant::now();
        let wall_ms = self
            .turn_starts
            .iter()
            .find(|(t, _)| *t == turn)
            .map_or(0, |(_, ins)| now.duration_since(*ins).as_millis() as u64);
        let snap = current_process_resources().ok();
        let tr = self.ensure_turn(turn);
        tr.turn_wall_ms = wall_ms;
        if let Some(r) = snap {
            tr.working_set_mib = r.working_set_bytes as f64 / (1024.0 * 1024.0);
            tr.private_bytes_mib = r.private_bytes as f64 / (1024.0 * 1024.0);
            tr.cpu_user_ms = r.cpu_time_us / 1_000;
            tr.cpu_kernel_ms = 0;
        }
    }
}

/// Thread-safe [`AgentEventSink`] collecting millisecond-accurate traces for one task execution.
#[derive(Clone)]
pub struct BenchTelemetrySink {
    inner: Arc<Mutex<InnerState>>,
}

impl BenchTelemetrySink {
    #[must_use]
    pub fn new(provider: String, model: String, endpoint: String, pricing: PricingTable) -> Self {
        Self {
            inner: Arc::new(Mutex::new(InnerState {
                started_at: Instant::now(),
                provider,
                model,
                endpoint,
                pricing,
                turns: Vec::new(),
                turn_starts: Vec::new(),
                call_counter: 0,
                fast_path_triggered: false,
                fast_path_kind: None,
                first_action_ms: None,
                no_change_count: 0,
                repeated_retries: 0,
                saw_api_error: false,
                saw_denied_action: false,
            })),
        }
    }

    /// Consumes a snapshot of all recorded traces.
    #[must_use]
    pub fn snapshot(&self) -> CollectedTelemetry {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        CollectedTelemetry {
            turns: guard.turns.clone(),
            fast_path_triggered: guard.fast_path_triggered,
            fast_path_kind: guard.fast_path_kind.clone(),
            time_to_first_action_ms: guard.first_action_ms,
            has_no_change_stuck: guard.no_change_count >= 2,
            repeated_retries: guard.repeated_retries,
            saw_api_error: guard.saw_api_error,
            saw_denied_action: guard.saw_denied_action,
        }
    }
}

impl AgentEventSink for BenchTelemetrySink {
    fn on_event(&self, event: AgentEvent) {
        let mut st = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match event {
            AgentEvent::FastPathTriggered { kind } => {
                st.fast_path_triggered = true;
                st.fast_path_kind = Some(kind);
            }
            AgentEvent::Observing { turn } => {
                let now = Instant::now();
                if let Some(entry) = st.turn_starts.iter_mut().find(|(t, _)| *t == turn) {
                    entry.1 = now;
                } else {
                    st.turn_starts.push((turn, now));
                }
                let _ = st.ensure_turn(turn);
            }
            AgentEvent::ObserveBreakdown { turn, timings } => {
                let tr = st.ensure_turn(turn);
                tr.observe = ObserveTimings {
                    total_observe_ms: timings.total_observe_ms,
                    capture_ms: timings.capture_ms,
                    capture_backend: timings.capture_backend,
                    dirty_rects_count: timings.dirty_rects_count,
                    dirty_crop_used: timings.dirty_crop_used,
                    frame_unchanged_skipped: timings.frame_unchanged_skipped,
                    uia_ms: timings.uia_ms,
                    uia_nodes_count: timings.uia_nodes_count,
                    cdp_ms: timings.cdp_ms,
                    cdp_nodes_count: timings.cdp_nodes_count,
                    ocr_ms: timings.ocr_ms,
                    icon_detect_ms: timings.icon_detect_ms,
                    som_render_ms: timings.som_ms,
                    image_encode_ms: timings.encode_ms,
                };
            }
            AgentEvent::TurnTelemetry {
                turn,
                observe_ms,
                som_ms,
                encode_ms,
                usage,
            } => {
                st.call_counter += 1;
                let call_index = st.call_counter;
                let provider = st.provider.clone();
                let model = st.model.clone();
                let endpoint = st.endpoint.clone();
                let cost = st.pricing.estimate_cost(
                    &endpoint,
                    &model,
                    usage.prompt_tokens,
                    usage.cached_tokens,
                    usage.completion_tokens,
                );
                let cache_hit_ratio = if usage.prompt_tokens > 0 {
                    (usage.cached_tokens as f64 / usage.prompt_tokens as f64).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let image_attached = usage.image_bytes > 0;
                let image_detail = image_attached.then(|| {
                    if usage.high_detail_vision {
                        "high".to_string()
                    } else {
                        "low".to_string()
                    }
                });
                let tr = st.ensure_turn(turn);
                if tr.observe.total_observe_ms == 0 {
                    tr.observe.total_observe_ms = observe_ms;
                }
                if tr.observe.som_render_ms == 0 {
                    tr.observe.som_render_ms = som_ms;
                }
                if tr.observe.image_encode_ms == 0 {
                    tr.observe.image_encode_ms = encode_ms;
                }
                tr.api_calls.push(ApiCallTrace {
                    call_index,
                    provider,
                    model,
                    endpoint,
                    http_status: usage.http_status,
                    retry_attempt: usage.retry_attempt,
                    ttft_ms: usage.ttft_ms,
                    first_action_streamed_ms: usage.first_action_streamed_ms,
                    api_total_ms: usage.total_ms,
                    prompt_tokens: usage.prompt_tokens,
                    cached_tokens: usage.cached_tokens,
                    cache_hit_ratio,
                    completion_tokens: usage.completion_tokens,
                    reasoning_tokens: usage.reasoning_tokens,
                    wire_request_bytes: usage.wire_bytes,
                    wire_response_bytes: usage.response_bytes,
                    image_attached,
                    image_detail,
                    image_bytes: usage.image_bytes,
                    estimated_cost_usd: cost,
                });
            }
            AgentEvent::Planned {
                turn,
                done,
                summary,
                ..
            } => {
                let tr = st.ensure_turn(turn);
                tr.done = done;
                tr.summary = summary;
            }
            AgentEvent::StepTelemetry { turn, steps } => {
                if st.first_action_ms.is_none() && !steps.is_empty() {
                    st.first_action_ms = Some(st.started_at.elapsed().as_millis() as u64);
                }
                let tr = st.ensure_turn(turn);
                for s in steps {
                    let effect = if s.succeeded { "CHANGED" } else { "ERROR" };
                    tr.actions.push(ActionExecTrace {
                        step_index: s.step_index,
                        verb: s.verb,
                        backend: s.backend,
                        speculative_batch_size: s.batch_size,
                        speculative_batch_aborted: s.batch_aborted,
                        actuation_ms: s.actuation_ms,
                        verify_ms: s.verify_ms,
                        effect_summary: effect.to_string(),
                    });
                }
            }
            AgentEvent::TurnExecuted {
                turn,
                final_state,
                audit,
                error,
            } => {
                if audit.iter().any(|a| a.authorization_result == "denied") {
                    st.saw_denied_action = true;
                }
                if error
                    .as_deref()
                    .is_some_and(|e| e.to_ascii_lowercase().contains("no_change"))
                {
                    st.no_change_count += 1;
                }
                if st.first_action_ms.is_none() && !audit.is_empty() {
                    st.first_action_ms = Some(st.started_at.elapsed().as_millis() as u64);
                }
                let tr = st.ensure_turn(turn);
                if tr.actions.is_empty() && !audit.is_empty() {
                    for (idx, a) in audit.iter().enumerate() {
                        tr.actions.push(ActionExecTrace {
                            step_index: idx,
                            verb: a.target.clone(),
                            backend: "fastpath".to_string(),
                            speculative_batch_size: audit.len(),
                            speculative_batch_aborted: final_state != TaskState::Completed
                                && audit.len() > 1,
                            actuation_ms: 0,
                            verify_ms: 0,
                            effect_summary: if a.verified {
                                "CHANGED".to_string()
                            } else {
                                "ERROR".to_string()
                            },
                        });
                    }
                }
                tr.error = error;
                st.close_turn_timing(turn);
            }
            AgentEvent::Retrying { reason, .. } => {
                st.repeated_retries += 1;
                let low = reason.to_ascii_lowercase();
                if low.contains("invalid") || low.contains("schema") || low.contains("http") {
                    st.saw_api_error = true;
                }
            }
            AgentEvent::Observed { .. }
            | AgentEvent::Planning { .. }
            | AgentEvent::Steered { .. }
            | AgentEvent::Question { .. }
            | AgentEvent::OverlayUpdated { .. } => {}
        }
    }
}

/// Computes task-level rolled-up aggregations from per-turn traces.
pub fn aggregate_task_metrics(turns: &[TurnTrace], total_wall_ms: u64) -> TaskTelemetryTotals {
    let total_turns = turns
        .iter()
        .filter(|t| t.turn_index > 0)
        .count()
        .max(usize::from(
            !turns.is_empty() && turns.iter().any(|t| !t.api_calls.is_empty()),
        ));
    let mut total_local_ms = 0u64;
    let mut total_llm_ms = 0u64;
    let mut total_api_calls = 0usize;
    let mut total_actions = 0usize;
    let mut zero_pixel_turns = 0usize;
    let mut prompt_tokens = 0u64;
    let mut cached_tokens = 0u64;
    let mut completion_tokens = 0u64;
    let mut reasoning_tokens = 0u64;
    let mut image_bytes = 0usize;
    let mut cost_usd = 0.0f64;

    let mut api_turns = 0usize;
    for t in turns {
        let act_ms: u64 = t.actions.iter().map(|a| a.actuation_ms + a.verify_ms).sum();
        total_local_ms = total_local_ms
            .saturating_add(t.observe.total_observe_ms)
            .saturating_add(act_ms);
        let mut turn_has_image = false;
        if !t.api_calls.is_empty() {
            api_turns += 1;
        }
        for c in &t.api_calls {
            total_api_calls += 1;
            total_llm_ms = total_llm_ms.saturating_add(c.api_total_ms);
            prompt_tokens = prompt_tokens.saturating_add(c.prompt_tokens);
            cached_tokens = cached_tokens.saturating_add(c.cached_tokens);
            completion_tokens = completion_tokens.saturating_add(c.completion_tokens);
            reasoning_tokens = reasoning_tokens.saturating_add(c.reasoning_tokens);
            image_bytes = image_bytes.saturating_add(c.image_bytes);
            cost_usd += c.estimated_cost_usd;
            if c.image_attached {
                turn_has_image = true;
            }
        }
        if !t.api_calls.is_empty() && !turn_has_image {
            zero_pixel_turns += 1;
        }
        total_actions = total_actions.saturating_add(t.actions.len());
    }

    let llm_share_pct = if total_wall_ms > 0 {
        ((total_llm_ms as f64 / total_wall_ms as f64) * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let avg_actions_per_api_call = if total_api_calls > 0 {
        total_actions as f64 / total_api_calls as f64
    } else {
        total_actions as f64
    };
    let zero_pixel_turn_pct = if api_turns > 0 {
        (zero_pixel_turns as f64 / api_turns as f64) * 100.0
    } else {
        100.0
    };
    let overall_cache_hit_pct = if prompt_tokens > 0 {
        (cached_tokens as f64 / prompt_tokens as f64) * 100.0
    } else {
        0.0
    };
    let local_runtime_ms_per_turn = if total_turns > 0 {
        total_local_ms as f64 / total_turns as f64
    } else {
        total_local_ms as f64
    };

    TaskTelemetryTotals {
        total_turns,
        total_local_runtime_ms: total_local_ms,
        total_llm_api_ms: total_llm_ms,
        llm_share_pct,
        total_api_calls,
        total_actions_executed: total_actions,
        avg_actions_per_api_call,
        zero_pixel_turn_pct,
        total_prompt_tokens: prompt_tokens,
        total_cached_tokens: cached_tokens,
        overall_cache_hit_pct,
        total_completion_tokens: completion_tokens,
        total_reasoning_tokens: reasoning_tokens,
        total_image_bytes: image_bytes,
        total_cost_usd: cost_usd,
        local_runtime_ms_per_turn,
    }
}

/// Rolled-up telemetry numbers for one task trace.
#[derive(Debug, Clone, Default)]
pub struct TaskTelemetryTotals {
    pub total_turns: usize,
    pub total_local_runtime_ms: u64,
    pub total_llm_api_ms: u64,
    pub llm_share_pct: f64,
    pub total_api_calls: usize,
    pub total_actions_executed: usize,
    pub avg_actions_per_api_call: f64,
    pub zero_pixel_turn_pct: f64,
    pub total_prompt_tokens: u64,
    pub total_cached_tokens: u64,
    pub overall_cache_hit_pct: f64,
    pub total_completion_tokens: u64,
    pub total_reasoning_tokens: u64,
    pub total_image_bytes: usize,
    pub total_cost_usd: f64,
    pub local_runtime_ms_per_turn: f64,
}
