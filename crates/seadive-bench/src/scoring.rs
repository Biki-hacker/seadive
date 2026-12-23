use std::collections::BTreeMap;

use crate::schema::{
    Domain, FailureCategory, PromptVariantKind, ScoreCard, TaskScoreCard, TaskTrace, Tier,
};

/// Computes the accuracy-gated task scorecard implementing the exact SBI formula.
#[must_use]
pub fn score_task(trace: &TaskTrace) -> TaskScoreCard {
    let strict_val = if trace.eval.strict_pass { 100.0 } else { 0.0 };
    let accuracy_score = (0.70 * strict_val + 0.30 * trace.eval.milestone_score
        - trace.eval.side_effect_penalty)
        .clamp(0.0, 100.0);

    // Engine speed index is measured independently of LLM latency & pass/fail so native Rust
    // engine overhead regressions remain visible across commits.
    let engine_speed_index = engine_speed_from_local_ms(trace.local_runtime_ms_per_turn);

    // Strict accuracy gating: fast or cheap failures MUST score 0.0 on Speed and Efficiency.
    let (speed_score, efficiency_score) = if !trace.eval.strict_pass {
        (0.0, 0.0)
    } else {
        let s = compute_speed_score(trace.total_wall_ms, trace.human_ref_ms, trace.timeout_ms);
        let e = compute_efficiency_score(
            trace.ref_turns,
            trace.total_turns,
            trace.total_cost_usd,
            trace.cost_budget_usd,
            trace.overall_cache_hit_pct / 100.0,
            trace.zero_pixel_turn_pct / 100.0,
        );
        (s, e)
    };

    let sbi_score =
        (0.55 * accuracy_score + 0.30 * speed_score + 0.15 * efficiency_score).clamp(0.0, 100.0);

    TaskScoreCard {
        accuracy_score,
        speed_score,
        efficiency_score,
        engine_speed_index,
        sbi_score,
    }
}

/// Computes task speed score (`0..=100`) from `r = total_wall_ms / human_ref_ms`.
#[must_use]
pub fn compute_speed_score(total_wall_ms: u64, human_ref_ms: u64, timeout_ms: u64) -> f64 {
    let ref_ms = human_ref_ms.max(1) as f64;
    let wall_ms = total_wall_ms as f64;
    let t_ms = timeout_ms.max(human_ref_ms.saturating_mul(3)) as f64;
    let r = wall_ms / ref_ms;

    if r <= 0.50 {
        100.0
    } else if r <= 1.00 {
        100.0 - ((r - 0.50) / 0.50) * 20.0
    } else if r <= 2.50 {
        80.0 - ((r - 1.00) / 1.50) * 45.0
    } else if wall_ms >= t_ms {
        0.0
    } else {
        let start = 2.50 * ref_ms;
        let span = (t_ms - start).max(1.0);
        (35.0 * (1.0 - (wall_ms - start) / span)).clamp(0.0, 35.0)
    }
}

/// Computes task efficiency & cost score (`0..=100`).
#[must_use]
pub fn compute_efficiency_score(
    ref_turns: usize,
    actual_turns: usize,
    total_cost_usd: f64,
    cost_budget_usd: f64,
    cache_hit_ratio: f64,
    zero_pixel_ratio: f64,
) -> f64 {
    let turn_ratio = if actual_turns == 0 {
        1.0
    } else {
        (ref_turns.max(1) as f64 / actual_turns as f64).min(1.0)
    };
    let turn_eff = turn_ratio * 40.0;

    let budget = cost_budget_usd.max(1e-9);
    let cost_eff = (1.0 - (total_cost_usd / budget).max(0.0) * 0.5).clamp(0.0, 1.0) * 35.0;

    let cache_eff =
        (0.5 * cache_hit_ratio.clamp(0.0, 1.0) + 0.5 * zero_pixel_ratio.clamp(0.0, 1.0)) * 25.0;
    (turn_eff + cost_eff + cache_eff).clamp(0.0, 100.0)
}

/// Maps local Rust engine runtime per turn (ms) to `0..=100`:
/// `<=25ms => 100`, `100ms => 75`, `250ms => 40`, `>=500ms => 0`.
#[must_use]
pub fn engine_speed_from_local_ms(local_ms_per_turn: f64) -> f64 {
    let ms = local_ms_per_turn.max(0.0);
    if ms <= 25.0 {
        100.0
    } else if ms <= 100.0 {
        100.0 - ((ms - 25.0) / 75.0) * 25.0
    } else if ms <= 250.0 {
        75.0 - ((ms - 100.0) / 150.0) * 35.0
    } else if ms < 500.0 {
        40.0 - ((ms - 250.0) / 250.0) * 40.0
    } else {
        0.0
    }
}

/// Computes percentile (`0.0..=100.0`) on a slice of `u64` values using linear nearest-rank.
#[must_use]
pub fn percentile_u64(values: &[u64], pct: f64) -> u64 {
    if values.is_empty() {
        return 0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let idx = ((pct.clamp(0.0, 100.0) / 100.0) * (sorted.len().saturating_sub(1) as f64)).round()
        as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// Aggregates run-level [`ScoreCard`] across all recorded [`TaskTrace`] entries.
#[must_use]
pub fn aggregate_scorecard(tasks: &[TaskTrace]) -> ScoreCard {
    if tasks.is_empty() {
        return ScoreCard::default();
    }

    let total = tasks.len();
    let passed = tasks.iter().filter(|t| t.eval.strict_pass).count();
    let strict_pass_rate_pct = (passed as f64 / total as f64) * 100.0;

    let stt_tasks: Vec<&TaskTrace> = tasks
        .iter()
        .filter(|t| t.prompt_variant == PromptVariantKind::SttRealistic)
        .collect();
    let clean_tasks: Vec<&TaskTrace> = tasks
        .iter()
        .filter(|t| t.prompt_variant == PromptVariantKind::Clean)
        .collect();
    let stt_pass_rate_pct = (!stt_tasks.is_empty()).then(|| {
        (stt_tasks.iter().filter(|t| t.eval.strict_pass).count() as f64 / stt_tasks.len() as f64)
            * 100.0
    });
    let clean_pass_rate_pct = (!clean_tasks.is_empty()).then(|| {
        (clean_tasks.iter().filter(|t| t.eval.strict_pass).count() as f64
            / clean_tasks.len() as f64)
            * 100.0
    });
    let stt_robustness_retention_pct = match (stt_pass_rate_pct, clean_pass_rate_pct) {
        (Some(stt), Some(clean)) if clean > 0.0 => Some((stt / clean) * 100.0),
        _ => None,
    };

    let mean_accuracy = tasks.iter().map(|t| t.score.accuracy_score).sum::<f64>() / total as f64;
    let mean_speed = tasks.iter().map(|t| t.score.speed_score).sum::<f64>() / total as f64;
    let mean_efficiency =
        tasks.iter().map(|t| t.score.efficiency_score).sum::<f64>() / total as f64;
    let sbi = 0.55 * mean_accuracy + 0.30 * mean_speed + 0.15 * mean_efficiency;

    let wall_samples: Vec<u64> = tasks.iter().map(|t| t.total_wall_ms).collect();
    let ttfa_samples: Vec<u64> = tasks
        .iter()
        .filter_map(|t| t.time_to_first_action_ms)
        .collect();
    let local_samples: Vec<u64> = tasks
        .iter()
        .map(|t| t.local_runtime_ms_per_turn.round() as u64)
        .collect();

    let p50_local_overhead_ms = percentile_u64(&local_samples, 50.0);
    let p95_local_overhead_ms = percentile_u64(&local_samples, 95.0);
    let engine_speed_index = engine_speed_from_local_ms(p50_local_overhead_ms as f64);

    let total_api_calls: usize = tasks.iter().map(|t| t.total_api_calls).sum();
    let total_actions_executed: usize = tasks.iter().map(|t| t.total_actions_executed).sum();
    let avg_actions_per_api_call = if total_api_calls > 0 {
        total_actions_executed as f64 / total_api_calls as f64
    } else {
        0.0
    };
    let total_prompt_tokens: u64 = tasks.iter().map(|t| t.total_prompt_tokens).sum();
    let total_cached_tokens: u64 = tasks.iter().map(|t| t.total_cached_tokens).sum();
    let total_completion_tokens: u64 = tasks.iter().map(|t| t.total_completion_tokens).sum();
    let total_image_bytes: usize = tasks.iter().map(|t| t.total_image_bytes).sum();
    let total_cost_usd: f64 = tasks.iter().map(|t| t.total_cost_usd).sum();
    let cache_hit_pct = if total_prompt_tokens > 0 {
        (total_cached_tokens as f64 / total_prompt_tokens as f64) * 100.0
    } else {
        0.0
    };
    let zero_pixel_turn_pct =
        tasks.iter().map(|t| t.zero_pixel_turn_pct).sum::<f64>() / total as f64;
    let fast_path_count = tasks.iter().filter(|t| t.fast_path_triggered).count();

    let mut failure_breakdown: BTreeMap<String, usize> = BTreeMap::new();
    for t in tasks {
        if !t.eval.strict_pass {
            let cat = t
                .eval
                .failure_category
                .unwrap_or(FailureCategory::PartialCompletion);
            *failure_breakdown
                .entry(cat.as_str().to_string())
                .or_insert(0) += 1;
        }
    }

    let mut domain_pass_rates: BTreeMap<String, f64> = BTreeMap::new();
    for d in Domain::all() {
        let bucket: Vec<&TaskTrace> = tasks.iter().filter(|t| t.domain == d).collect();
        if !bucket.is_empty() {
            let ok = bucket.iter().filter(|t| t.eval.strict_pass).count();
            domain_pass_rates.insert(
                d.as_str().to_string(),
                (ok as f64 / bucket.len() as f64) * 100.0,
            );
        }
    }

    let mut tier_pass_rates: BTreeMap<String, f64> = BTreeMap::new();
    for tier in Tier::all() {
        let bucket: Vec<&TaskTrace> = tasks.iter().filter(|t| t.tier == tier).collect();
        if !bucket.is_empty() {
            let ok = bucket.iter().filter(|t| t.eval.strict_pass).count();
            tier_pass_rates.insert(
                format!("T{}", tier.as_u8()),
                (ok as f64 / bucket.len() as f64) * 100.0,
            );
        }
    }

    ScoreCard {
        total_tasks: total,
        passed_tasks: passed,
        strict_pass_rate_pct,
        stt_pass_rate_pct,
        clean_pass_rate_pct,
        stt_robustness_retention_pct,
        mean_accuracy,
        mean_speed,
        mean_efficiency,
        sbi,
        engine_speed_index,
        median_wall_ms: percentile_u64(&wall_samples, 50.0),
        p95_wall_ms: percentile_u64(&wall_samples, 95.0),
        median_ttfa_ms: (!ttfa_samples.is_empty()).then(|| percentile_u64(&ttfa_samples, 50.0)),
        p50_local_overhead_ms,
        p95_local_overhead_ms,
        total_api_calls,
        total_actions_executed,
        avg_actions_per_api_call,
        cache_hit_pct,
        zero_pixel_turn_pct,
        total_prompt_tokens,
        total_cached_tokens,
        total_completion_tokens,
        total_image_bytes,
        total_cost_usd,
        fast_path_count,
        failure_breakdown,
        domain_pass_rates,
        tier_pass_rates,
    }
}
