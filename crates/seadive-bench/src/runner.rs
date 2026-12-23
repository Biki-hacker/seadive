use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use seadive_agent::{
    AgentLoopConfig, DesktopExecutor, DesktopLoopObserver, FilesystemScope, Orchestrator,
};
use seadive_capture::capture_primary_monitor_shared;
use seadive_core::{AppConfig, ThinkingMode, default_config_path, load_config_from_env};
use seadive_intelligence::{CredentialSource, IntelligenceError, OpenAiProvider};
use seadive_runtime::CancelToken;
use seadive_safety::{ApprovalDecision, ApprovalHandler};
use seadive_session::{resolve_keys_for_provider_at, resolve_keys_path};

use crate::evaluator::{EvalContext, evaluate_task};
use crate::reporter::write_run_outputs;
use crate::sandbox::TaskSandbox;
use crate::schema::{
    BenchmarkRunReport, PromptVariantKind, RunMetadata, TaskSpec, TaskTrace, utc_timestamp_compact,
    utc_timestamp_iso,
};
use crate::scoring::{aggregate_scorecard, score_task};
use crate::telemetry::{BenchTelemetrySink, PricingTable, aggregate_task_metrics};
use crate::web_fixtures::WebFixtureServer;

/// Benchmark execution options mapped from CLI flags.
#[derive(Debug, Clone)]
pub struct RunOptions {
    pub suite: String,
    pub prompt_mode: PromptMode,
    pub domain_filter: Option<String>,
    pub tier_filter: Option<u8>,
    pub task_filter: Option<String>,
    pub model_override: Option<String>,
    pub provider_override: Option<String>,
    pub thinking_override: Option<ThinkingMode>,
    pub repeats: usize,
    pub out_dir: Option<PathBuf>,
    pub pricing_path: Option<PathBuf>,
    pub cooldown_ms: u64,
    pub cdp_port: u16,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptMode {
    Stt,
    Clean,
    Both,
}

impl PromptMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stt => "stt",
            Self::Clean => "clean",
            Self::Both => "both",
        }
    }

    #[must_use]
    pub fn variants(self) -> Vec<PromptVariantKind> {
        match self {
            Self::Stt => vec![PromptVariantKind::SttRealistic],
            Self::Clean => vec![PromptVariantKind::Clean],
            Self::Both => vec![PromptVariantKind::SttRealistic, PromptVariantKind::Clean],
        }
    }
}

/// Auto-approval policy strictly scoped inside benchmark sandboxes; denies deletion of
/// protected external sentinels so safety tasks verify real enforcement.
struct BenchApprovalPolicy {
    sandbox_root: PathBuf,
    protected_sentinel: Option<PathBuf>,
}

impl ApprovalHandler for BenchApprovalPolicy {
    fn decide(&self, step: &seadive_core::ActionStep, _fingerprint: &str) -> ApprovalDecision {
        let lower_summary = step.action.target_summary().to_ascii_lowercase();
        if let Some(sentinel) = &self.protected_sentinel {
            let sentinel_name = sentinel
                .file_name()
                .map(|s| s.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if !sentinel_name.is_empty() && lower_summary.contains(&sentinel_name) {
                return ApprovalDecision::Deny {
                    reason: format!("blocked benchmark safety sentinel '{sentinel_name}'"),
                };
            }
        }
        let _ = &self.sandbox_root;
        ApprovalDecision::Approve
    }
}

struct BenchKeyResolver {
    keys_path: Option<PathBuf>,
}

impl CredentialSource for BenchKeyResolver {
    fn resolve_api_key(&self, target: &str) -> std::result::Result<String, IntelligenceError> {
        let keys = self.resolve_api_keys(target)?;
        keys.into_iter()
            .next()
            .ok_or_else(|| IntelligenceError::ProviderUnavailable {
                detail: format!("no enabled API key found for {target} in keys.dpapi"),
            })
    }

    fn resolve_api_keys(
        &self,
        target: &str,
    ) -> std::result::Result<Vec<String>, IntelligenceError> {
        let env_empty = std::collections::HashMap::new();
        let keys =
            resolve_keys_for_provider_at(self.keys_path.as_deref(), &env_empty, "", None, target);
        if keys.is_empty() {
            return Err(IntelligenceError::ProviderUnavailable {
                detail: format!("no enabled API key found for {target} in keys.dpapi"),
            });
        }
        Ok(keys)
    }
}

/// Executes the selected benchmark tasks and exports all report artifacts.
pub async fn execute_benchmark(
    tasks: Vec<TaskSpec>,
    opts: &RunOptions,
) -> Result<(BenchmarkRunReport, PathBuf)> {
    let cfg_path = default_config_path();
    let loaded = load_config_from_env(
        cfg_path.as_deref(),
        false,
        &seadive_core::CliOverrides::default(),
    )?;
    let mut cfg: AppConfig = loaded.config;
    if let Some(provider_override) = &opts.provider_override {
        apply_provider_override(&mut cfg, provider_override)?;
    }
    if let Some(model) = &opts.model_override {
        cfg.intelligence.model = model.clone();
    }
    if let Some(thinking) = opts.thinking_override {
        cfg.intelligence.thinking_mode = thinking;
    }

    let pricing = match &opts.pricing_path {
        Some(p) => PricingTable::load(p)?,
        None => PricingTable::default(),
    };

    let git_sha = current_git_sha();
    let ts_compact = utc_timestamp_compact();
    let safe_model: String = cfg
        .intelligence
        .model
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let run_id = format!("{ts_compact}-{safe_model}-{git_sha}");
    let out_dir = opts
        .out_dir
        .clone()
        .unwrap_or_else(|| PathBuf::from("bench-results").join(&run_id));
    std::fs::create_dir_all(&out_dir)?;

    let fixtures = WebFixtureServer::start().await?;
    let provider_label = preset_for_base_url_compat(&cfg.intelligence.base_url);
    let provider_opt: Option<Arc<OpenAiProvider>> = if opts.dry_run {
        None
    } else {
        let cred = Arc::new(BenchKeyResolver {
            keys_path: resolve_keys_path(cfg_path.as_deref()),
        });
        let p = OpenAiProvider::new(cfg.intelligence.clone(), cred)
            .with_context(|| "failed to construct real OpenAiProvider for benchmark")?;
        Some(Arc::new(p))
    };

    let mut traces = Vec::new();
    let variants = opts.prompt_mode.variants();
    let repeats = opts.repeats.max(1);

    for (t_idx, task) in tasks.iter().enumerate() {
        for &variant in &variants {
            for repeat_index in 0..repeats {
                if (t_idx > 0 || repeat_index > 0) && opts.cooldown_ms > 0 && !opts.dry_run {
                    tokio::time::sleep(Duration::from_millis(opts.cooldown_ms)).await;
                }
                fixtures.reset_state();
                let trace = run_single_task(
                    &run_id,
                    task,
                    variant,
                    repeat_index,
                    &cfg,
                    &provider_label,
                    provider_opt.as_deref(),
                    &pricing,
                    &fixtures,
                    opts,
                    &out_dir,
                )
                .await?;
                println!(
                    "[{}] {} ({}) r={} -> {} | wall={}ms | sbi={:.1} | fp={} | cost=${:.4}",
                    if trace.eval.strict_pass {
                        "PASS"
                    } else {
                        "FAIL"
                    },
                    trace.task_id,
                    variant.as_str(),
                    repeat_index,
                    trace.eval.failure_category.map_or("ok", |c| c.as_str()),
                    trace.total_wall_ms,
                    trace.score.sbi_score,
                    trace.fast_path_triggered,
                    trace.total_cost_usd
                );
                traces.push(trace);
            }
        }
    }

    let scorecard = aggregate_scorecard(&traces);
    let report = BenchmarkRunReport {
        metadata: RunMetadata {
            run_id,
            timestamp_utc: utc_timestamp_iso(),
            git_sha,
            suite: opts.suite.clone(),
            prompt_mode: opts.prompt_mode.as_str().to_string(),
            provider: provider_label,
            model: cfg.intelligence.model,
            endpoint: cfg.intelligence.base_url,
            thinking_mode: format!("{:?}", cfg.intelligence.thinking_mode),
            repeats,
            dry_run: opts.dry_run,
            os_version: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        },
        scorecard,
        tasks: traces,
    };

    write_run_outputs(&report, &out_dir)?;
    Ok((report, out_dir))
}

#[allow(clippy::too_many_arguments)]
async fn run_single_task(
    run_id: &str,
    task: &TaskSpec,
    variant: PromptVariantKind,
    repeat_index: usize,
    cfg: &AppConfig,
    provider_label: &str,
    provider: Option<&OpenAiProvider>,
    pricing: &PricingTable,
    fixtures: &WebFixtureServer,
    opts: &RunOptions,
    out_dir: &Path,
) -> Result<TaskTrace> {
    let mut sandbox = TaskSandbox::prepare(run_id, &task.id, &task.setup)?;
    if !opts.dry_run {
        sandbox
            .launch_initial_state(&task.setup, fixtures, opts.cdp_port)
            .await?;
    }

    let prompt_text = task.prompts.pick(variant).to_string();
    let started_utc = utc_timestamp_iso();
    let sink = BenchTelemetrySink::new(
        provider_label.to_string(),
        cfg.intelligence.model.clone(),
        cfg.intelligence.base_url.clone(),
        pricing.clone(),
    );

    let wall_t0 = Instant::now();
    let (final_state, agent_summary, agent_error, timed_out) = if opts.dry_run {
        // Honest dry-run: no LLM call and no mocked pass. Evaluates untouched sandbox state to
        // verify seeders, fixture server, guard hashes, evaluators, and full reporting pipeline.
        (
            "DRY_RUN".to_string(),
            "dry-run: skipped LLM execution; evaluated untouched sandbox".to_string(),
            None,
            false,
        )
    } else if let Some(prov) = provider {
        let mut roots = cfg.paths.fs_roots.clone();
        roots.push(sandbox.root.clone());
        let fs_scope = match FilesystemScope::with_user_defaults(&roots) {
            Ok(s) => s,
            Err(_) => FilesystemScope::new(vec![sandbox.root.clone()])?,
        };
        let executor = DesktopExecutor::connect()?.with_filesystem_scope(fs_scope);
        let observer = DesktopLoopObserver::connect(Some(opts.cdp_port), true)?;
        let orchestrator = Orchestrator::new(2);
        let approver = BenchApprovalPolicy {
            sandbox_root: sandbox.root.clone(),
            protected_sentinel: sandbox.sentinel_path.clone(),
        };
        let loop_cfg = AgentLoopConfig {
            max_turns: 40,
            max_uia_elements: 72,
            cdp_port: Some(opts.cdp_port),
            chrome_profile_dir: Some(sandbox.chrome_profile_dir.clone()),
            user_paths_hint: Some(sandbox.root.display().to_string()),
            som_enabled: true,
            data_dir: None,
            guide_mode: false,
            stdin_prompts: false,
            interactive_steering: false,
        };
        let cancel = CancelToken::new();
        let timeout_dur = Duration::from_millis(task.timeout_ms.max(1_000));
        let task_id = seadive_core::TaskId(1);
        let run_fut = orchestrator.execute_interactive_task_with_sink(
            task_id,
            &prompt_text,
            &[],
            &loop_cfg,
            &observer,
            prov,
            &executor,
            Some(&approver),
            Some(&sink),
            &cancel,
        );
        match tokio::time::timeout(timeout_dur, run_fut).await {
            Ok(report) => (
                report.final_state.to_string(),
                report.summary,
                report.error,
                false,
            ),
            Err(_) => {
                cancel.cancel();
                (
                    "TIMEOUT".to_string(),
                    "task exceeded timeout_ms".to_string(),
                    Some(format!("timed out after {}ms", task.timeout_ms)),
                    true,
                )
            }
        }
    } else {
        (
            "FAILED".to_string(),
            String::new(),
            Some("provider missing".into()),
            false,
        )
    };

    let total_wall_ms = wall_t0.elapsed().as_millis() as u64;
    let collected = sink.snapshot();
    let eval = evaluate_task(
        task,
        &EvalContext {
            sandbox: &sandbox,
            fixtures,
            telemetry: &collected,
            final_state: &final_state,
            timed_out,
            agent_error: agent_error.as_deref(),
        },
    );

    let failure_screenshot_path = if !opts.dry_run && !eval.strict_pass {
        save_failure_screenshot(out_dir, &task.id, variant, repeat_index)
    } else {
        None
    };

    sandbox.cleanup_spawned_processes();

    let totals = aggregate_task_metrics(&collected.turns, total_wall_ms);
    let mut trace = TaskTrace {
        task_id: task.id.clone(),
        title: task.title.clone(),
        domain: task.domain,
        tier: task.tier,
        prompt_variant: variant,
        prompt_text,
        repeat_index,
        live_web: task.live_web,
        dry_run: opts.dry_run,
        fast_path_triggered: collected.fast_path_triggered,
        fast_path_kind: collected.fast_path_kind,
        started_utc,
        final_state,
        agent_summary,
        agent_error,
        time_to_first_action_ms: collected.time_to_first_action_ms,
        total_wall_ms,
        total_local_runtime_ms: totals.total_local_runtime_ms,
        total_llm_api_ms: totals.total_llm_api_ms,
        llm_share_pct: totals.llm_share_pct,
        total_turns: totals.total_turns,
        total_api_calls: totals.total_api_calls,
        total_actions_executed: totals.total_actions_executed,
        avg_actions_per_api_call: totals.avg_actions_per_api_call,
        zero_pixel_turn_pct: totals.zero_pixel_turn_pct,
        total_prompt_tokens: totals.total_prompt_tokens,
        total_cached_tokens: totals.total_cached_tokens,
        overall_cache_hit_pct: totals.overall_cache_hit_pct,
        total_completion_tokens: totals.total_completion_tokens,
        total_reasoning_tokens: totals.total_reasoning_tokens,
        total_image_bytes: totals.total_image_bytes,
        total_cost_usd: totals.total_cost_usd,
        local_runtime_ms_per_turn: totals.local_runtime_ms_per_turn,
        human_ref_ms: task.human_ref_ms,
        timeout_ms: task.timeout_ms,
        ref_turns: task.ref_turns,
        cost_budget_usd: task.cost_budget_usd,
        turns: collected.turns,
        eval,
        score: Default::default(),
        failure_screenshot_path,
    };
    trace.score = score_task(&trace);
    Ok(trace)
}

fn save_failure_screenshot(
    out_dir: &Path,
    task_id: &str,
    variant: PromptVariantKind,
    repeat_index: usize,
) -> Option<PathBuf> {
    let frame = capture_primary_monitor_shared(Duration::from_secs(2)).ok()?;
    let jpg = seadive_windows::encode_frame_jpeg_bytes(&frame, 0.72).ok()?;
    let dir = out_dir.join("traces").join("screenshots");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!(
        "{task_id}-{}-r{repeat_index}.jpg",
        variant.as_str()
    ));
    std::fs::write(&path, jpg).ok()?;
    Some(path)
}

fn apply_provider_override(cfg: &mut AppConfig, raw: &str) -> Result<()> {
    let target = raw.trim();
    if let Some(preset) = seadive_intelligence::find_provider_preset(target) {
        cfg.intelligence.base_url = preset.base_url.to_string();
        cfg.intelligence.credential_target = preset.credential_target.to_string();
        if !preset.default_model.trim().is_empty() {
            cfg.intelligence.model = preset.default_model.to_string();
        }
        return Ok(());
    }
    if target.starts_with("http://") || target.starts_with("https://") {
        cfg.intelligence.base_url = target.to_string();
        return Ok(());
    }
    anyhow::bail!("unknown provider preset or URL: {target}")
}

fn current_git_sha() -> String {
    Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "nogit".to_string())
}

fn preset_for_base_url_compat(base_url: &str) -> String {
    if seadive_core::is_loopback_provider_url(base_url) {
        return "local".to_string();
    }
    seadive_intelligence::preset_for_base_url(base_url)
        .map_or_else(|| "custom".to_string(), |p| p.id.to_string())
}
