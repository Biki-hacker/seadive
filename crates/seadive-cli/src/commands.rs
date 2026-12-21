use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::sync::Arc;

use anyhow::Context;
use seadive_agent::{
    AgentLoopConfig, DesktopExecutor, DesktopLoopObserver, FilesystemScope,
    LazyWindowsUiOverlaySink, LoopObserver, Orchestrator, UiOverlaySink,
    default_chrome_profile_dir, enrich_context_with_som_and_scale, live_precondition_context,
    to_compact_browser,
};
use seadive_core::{AppConfig, TaskId, WindowInfo};
use seadive_intelligence::{
    ICON_DETECT_MODEL_DOWNLOAD_URL, IntelligenceProvider, MOONSHINE_MEDIUM_DOWNLOAD_URL,
    OpenAiProvider, analyze_prompt, build_compact_context_with_analysis,
    download_icon_detect_model, download_moonshine_medium_model, ground_prompt,
    resolve_icon_detect_model_path, resolve_moonshine_model_dir_with_override,
};
use seadive_memory::{MemoryStore, TaskDetail, TaskRecord, WorkflowRecord, default_database_path};
use seadive_perception::DesktopObservation;
use seadive_runtime::{CancelToken, TaskControl};
use seadive_safety::{ApprovalDecision, ApprovalHandler, ApprovalMode, PolicyApprovalHandler};
use seadive_session::{
    AskReport, BenchmarkReport, DoctorReport, EnvCredResolver, LatencyStats,
    active_provider_display_name, build_vision_status_report, build_voice_status_report,
    format_user_error, persist_task_execution, transcribe_wav_file,
};
use seadive_windows::EscAbortGuard;
use serde::Serialize;

use crate::{VisionAction, VoiceAction, WorkflowAction};

struct InteractiveTerminalApprover;

impl ApprovalHandler for InteractiveTerminalApprover {
    fn decide(&self, step: &seadive_core::ActionStep, fingerprint: &str) -> ApprovalDecision {
        if !std::io::stdin().is_terminal() {
            return ApprovalDecision::Deny {
                reason: "non-interactive stdin cannot approve modifying/consequential actions"
                    .to_string(),
            };
        }
        let mut stderr = std::io::stderr();
        let _ = write!(
            stderr,
            "Approve {} action {} `{}` [{}]? [y/N]: ",
            step.action.permission_class(),
            step.id,
            step.action.target_summary(),
            &fingerprint[..12.min(fingerprint.len())]
        );
        let _ = stderr.flush();
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_ok()
            && matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
        {
            ApprovalDecision::Approve
        } else {
            ApprovalDecision::Deny {
                reason: "user declined approval".to_string(),
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_ask_command<W: Write>(
    config: &AppConfig,
    config_path: Option<&std::path::Path>,
    env_keys: HashMap<String, String>,
    instruction: &str,
    dry_run: bool,
    vision: bool,
    no_som: bool,
    max_turns: usize,
    cdp_port: u16,
    approval_mode: ApprovalMode,
    json: bool,
    out: &mut W,
) -> anyhow::Result<()> {
    let mut recent_context: Vec<String> = Vec::new();
    let som_enabled = !no_som;

    let cdp_opt = (cdp_port > 0).then_some(cdp_port);
    let observer = DesktopLoopObserver::connect(cdp_opt, vision)
        .context("failed to initialize desktop/browser observer")?;
    let mut intel_cfg = config.intelligence.clone();
    intel_cfg.vision_enabled = vision;
    let creds = Arc::new(EnvCredResolver::new_with_config_path(
        &intel_cfg,
        env_keys,
        config_path,
    ));
    let provider = OpenAiProvider::new(intel_cfg, creds)
        .context("failed to initialize intelligence provider")?;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("failed to build async runtime")?;

    let cancel = CancelToken::new();
    let chrome_profile_dir = config
        .paths
        .data_dir
        .as_ref()
        .map(|d| d.join("chrome-profile"))
        .or_else(default_chrome_profile_dir);

    let report = if dry_run {
        let analysis = analyze_prompt(instruction);
        let snapshot = rt
            .block_on(observer.observe_with_plan(
                1,
                &analysis.observation_plan,
                false,
                false,
                analysis.observation_plan.need_full_monitor,
                &cancel,
            ))
            .context("failed to observe desktop/browser state")?;
        if let Ok(scope) = FilesystemScope::with_user_defaults(&config.paths.fs_roots) {
            recent_context.push(format!("user_paths_hint: {}", scope.summary_hint()));
        }
        if snapshot.browser.is_none()
            && let Some(browser) = seadive_windows::resolve_browser_executable(Some("chrome"))
            && browser.supports_cdp
            && let Some(profile_dir) = seadive_agent::resolve_chromium_profile_directory(
                &browser.executable,
                Some(instruction),
            )
        {
            recent_context.push(format!(
                "optional_browser_launch_args: --profile-directory={profile_dir}"
            ));
        }
        let mut ctx = build_compact_context_with_analysis(
            instruction,
            &analysis,
            &snapshot.observation,
            &recent_context,
            48,
            snapshot.screenshot,
        );
        if let Some(br) = &snapshot.browser {
            ctx = ctx.with_browser(to_compact_browser(br));
        }
        if som_enabled && ctx.screenshot.is_some() {
            let mut icon_session = None;
            let _ = enrich_context_with_som_and_scale(
                &mut ctx,
                snapshot.frame_origin,
                config.paths.data_dir.as_deref(),
                &mut icon_session,
                1568,
            );
        }
        let pre = ground_prompt(
            &analysis,
            &ctx.windows,
            &ctx.elements,
            &ctx.som_marks,
            ctx.browser.as_ref(),
            &[],
            &ctx.sections,
        );
        ctx = ctx.with_preprocess(pre);
        let turn_plan = rt
            .block_on(provider.plan_turn(&ctx, &cancel))
            .map_err(|e| anyhow::anyhow!("{}", format_user_error(&e.to_string())))?;
        let dry_err = if turn_plan.blocked {
            Some(format!("model reported blocked: {}", turn_plan.summary))
        } else {
            turn_plan
                .question
                .as_deref()
                .map(str::trim)
                .filter(|q| !q.is_empty())
                .map(|q| format!("AI requested clarification: {q}"))
        };
        AskReport {
            instruction: instruction.to_string(),
            summary: turn_plan.summary,
            dry_run: true,
            turns_executed: 1,
            final_state: None,
            steps: turn_plan.steps,
            audit: Vec::new(),
            error: dry_err,
        }
    } else {
        let executor = DesktopExecutor::connect_with_user_scope(&config.paths.fs_roots)
            .context("failed to connect desktop executor with user folder scope")?;
        let user_paths_hint = executor
            .filesystem_scope()
            .map(|s| s.summary_hint().to_string());
        let orchestrator = Orchestrator::default();
        let approver = PolicyApprovalHandler::new(approval_mode, InteractiveTerminalApprover);
        let loop_cfg = AgentLoopConfig {
            max_turns,
            max_uia_elements: 48,
            cdp_port: cdp_opt,
            chrome_profile_dir,
            user_paths_hint,
            som_enabled,
            data_dir: config.paths.data_dir.clone(),
            guide_mode: approval_mode == ApprovalMode::Guide,
            stdin_prompts: !json && std::io::stdin().is_terminal(),
            interactive_steering: false,
        };
        let control = TaskControl::new(cancel.clone());
        let overlay = if !json || approval_mode == ApprovalMode::Guide {
            Some(LazyWindowsUiOverlaySink::new())
        } else {
            None
        };
        let _esc_guard = EscAbortGuard::start({
            let esc_ctrl = control.clone();
            move || esc_ctrl.cancel()
        })
        .ok();
        let loop_report = rt.block_on(orchestrator.execute_interactive_task_with_overlay(
            TaskId(1),
            instruction,
            &recent_context,
            &loop_cfg,
            &observer,
            &provider,
            &executor,
            Some(&approver),
            None,
            &control,
            overlay.as_ref().map(|o| o as &dyn UiOverlaySink),
        ));
        seadive_windows::hide_agent_cursor();
        persist_task_execution(
            None,
            config,
            "ask",
            instruction,
            &loop_report.summary,
            loop_report.final_state,
            &loop_report.audit,
            loop_report.error.as_deref(),
        );
        AskReport {
            instruction: instruction.to_string(),
            summary: loop_report.summary,
            dry_run: false,
            turns_executed: loop_report.turns_executed,
            final_state: Some(loop_report.final_state),
            steps: loop_report.steps,
            audit: loop_report.audit,
            error: loop_report.error,
        }
    };

    if json {
        write_json(&report, out)?;
        if let Some(err) = &report.error {
            anyhow::bail!("{}", format_user_error(err));
        }
        return Ok(());
    }
    writeln!(
        out,
        "Plan ({} turn(s)): {}",
        report.turns_executed, report.summary
    )?;
    writeln!(out, "Steps ({}):", report.steps.len())?;
    for step in &report.steps {
        writeln!(
            out,
            "  - {} [{}]: {}",
            step.id,
            step.action.permission_class(),
            step.action.target_summary()
        )?;
    }
    if let Some(state) = report.final_state {
        writeln!(out, "Outcome: {state}")?;
    }
    if let Some(err) = &report.error {
        anyhow::bail!("{}", format_user_error(err));
    }
    Ok(())
}

pub(crate) fn write_json<T: Serialize + ?Sized, W: Write>(
    value: &T,
    out: &mut W,
) -> anyhow::Result<()> {
    serde_json::to_writer_pretty(&mut *out, value).context("failed to serialize JSON output")?;
    writeln!(out).context("failed to write trailing newline")?;
    Ok(())
}

pub(crate) fn write_doctor_report<W: Write>(
    report: &DoctorReport,
    json: bool,
    out: &mut W,
) -> anyhow::Result<()> {
    if json {
        return write_json(report, out);
    }

    let config_file = report
        .source
        .config_file
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "<none>".to_string());
    let data_dir = report
        .config
        .paths
        .data_dir
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "<default>".to_string());

    writeln!(out, "Seadive Doctor")?;
    writeln!(out, "  version: {}", report.version)?;
    writeln!(out, "  platform: {}/{}", report.os, report.arch)?;
    writeln!(out, "  wgc_supported: {}", report.wgc_supported)?;
    writeln!(
        out,
        "  config_file: {} (loaded: {})",
        config_file, report.source.config_file_loaded
    )?;
    writeln!(out, "  logging.level: {}", report.config.logging.level)?;
    writeln!(out, "  logging.format: {}", report.config.logging.format)?;
    writeln!(out, "  paths.data_dir: {}", data_dir)?;
    writeln!(
        out,
        "  intelligence.provider: {} ({})",
        active_provider_display_name(&report.config.intelligence),
        report.config.intelligence.provider
    )?;
    writeln!(
        out,
        "  intelligence.base_url: {}",
        report.config.intelligence.base_url
    )?;
    writeln!(
        out,
        "  intelligence.model: {}",
        report.config.intelligence.model
    )?;
    writeln!(
        out,
        "  intelligence.custom_providers: {}",
        report.config.intelligence.custom_providers.len()
    )?;
    writeln!(
        out,
        "  env_overrides: {}",
        format_list(&report.source.env_overrides)
    )?;
    writeln!(
        out,
        "  cli_overrides: {}",
        format_list(&report.source.cli_overrides)
    )?;
    if !report.source.config_file_loaded {
        writeln!(
            out,
            "  hint: No config.toml loaded yet — run `seadive setup` (or launch `seadive ui`) to configure a provider."
        )?;
    }
    Ok(())
}

pub(crate) fn write_windows<W: Write>(
    windows: &[WindowInfo],
    json: bool,
    out: &mut W,
) -> anyhow::Result<()> {
    if json {
        return write_json(windows, out);
    }
    for w in windows {
        let marker = if w.is_foreground { "*" } else { " " };
        let proc = w.process_name.as_deref().unwrap_or("?");
        writeln!(
            out,
            "{marker} {} | pid={:<6} | dpi={:<3} | {}x{} | {} | {}",
            w.id,
            w.pid,
            w.dpi,
            w.rect.width(),
            w.rect.height(),
            proc,
            w.title
        )?;
    }
    Ok(())
}

pub(crate) fn write_observation<W: Write>(
    obs: &DesktopObservation,
    json: bool,
    out: &mut W,
) -> anyhow::Result<()> {
    if json {
        return write_json(obs, out);
    }
    if let Some(win) = &obs.target_window {
        writeln!(
            out,
            "Target window: {} ({}) [{}] {}x{} @ DPI {}",
            win.id,
            win.process_name.as_deref().unwrap_or("?"),
            win.title,
            win.rect.width(),
            win.rect.height(),
            win.dpi
        )?;
    } else {
        writeln!(out, "Target window: <none>")?;
    }
    if let Some(focused) = &obs.focused_element {
        writeln!(
            out,
            "Focused element: `{}` ({}) id=`{}`",
            focused.name, focused.control_type_name, focused.automation_id
        )?;
    }
    writeln!(out, "UIA nodes ({}):", obs.tree.len())?;
    for node in &obs.tree {
        let indent = "  ".repeat(node.depth + 1);
        writeln!(
            out,
            "{indent}- [{}] `{}` (id=`{}`)",
            node.element.control_type_name, node.element.name, node.element.automation_id
        )?;
    }
    if let Some(cap) = &obs.capture {
        writeln!(
            out,
            "Capture: {}x{} ({} bytes BGRA8)",
            cap.width, cap.height, cap.byte_len
        )?;
    }
    Ok(())
}

pub(crate) fn write_benchmark_report<W: Write>(
    report: &BenchmarkReport,
    json: bool,
    out: &mut W,
) -> anyhow::Result<()> {
    if json {
        return write_json(report, out);
    }
    writeln!(
        out,
        "idle_memory          ws={:.2} MiB private={:.2} MiB idle_cpu={:.2}%",
        report.idle_memory.working_set_mb, report.idle_memory.private_mb, report.idle_cpu_percent
    )?;
    writeln!(
        out,
        "active_memory        ws={:.2} MiB private={:.2} MiB",
        report.active_memory.working_set_mb, report.active_memory.private_mb
    )?;
    write_stat_line("window_enumeration", &report.window_enumeration, out)?;
    write_stat_line("local_dispatch", &report.local_action_dispatch, out)?;
    if let Some(uia) = &report.uia_shallow_tree {
        write_stat_line("uia_shallow_tree", uia, out)?;
    }
    if let Some(cap) = &report.wgc_capture {
        write_stat_line("wgc_capture_primary", cap, out)?;
    }
    Ok(())
}

fn write_stat_line<W: Write>(name: &str, s: &LatencyStats, out: &mut W) -> anyhow::Result<()> {
    writeln!(
        out,
        "{name:<20} n={:<3} min={:.2}ms p50={:.2}ms p95={:.2}ms p99={:.2}ms max={:.2}ms mean={:.2}ms",
        s.samples, s.min_ms, s.p50_ms, s.p95_ms, s.p99_ms, s.max_ms, s.mean_ms
    )?;
    Ok(())
}

fn format_list(items: &[String]) -> String {
    if items.is_empty() {
        "<none>".to_string()
    } else {
        items.join(", ")
    }
}

pub(crate) fn run_history_command<W: Write>(
    config: &AppConfig,
    limit: usize,
    task_id: Option<i64>,
    json: bool,
    out: &mut W,
) -> anyhow::Result<()> {
    let store =
        MemoryStore::open(&default_database_path(config)).context("failed to open memory store")?;
    if let Some(id) = task_id {
        let detail: TaskDetail = store
            .get_task_detail(id)
            .with_context(|| format!("failed to load task {id}"))?;
        if json {
            return write_json(&detail, out);
        }
        writeln!(
            out,
            "Task #{}: [{}] {}",
            detail.task.id, detail.task.final_state, detail.task.instruction
        )?;
        for a in &detail.actions {
            writeln!(
                out,
                "  #{}: [{}] {} ({}) -> {} (verified={})",
                a.step_order,
                a.permission_class,
                a.target,
                a.authorization_result,
                a.outcome,
                a.verified
            )?;
        }
        return Ok(());
    }

    let tasks: Vec<TaskRecord> = store
        .list_recent_tasks(limit)
        .context("failed to query recent tasks")?;
    if json {
        return write_json(&tasks, out);
    }
    if tasks.is_empty() {
        writeln!(out, "No recorded tasks.")?;
    } else {
        for t in tasks {
            writeln!(out, "#{} | {} | {}", t.id, t.final_state, t.instruction)?;
        }
    }
    Ok(())
}

pub(crate) fn run_workflow_command<W: Write>(
    config: &AppConfig,
    action: WorkflowAction,
    out: &mut W,
) -> anyhow::Result<()> {
    let store =
        MemoryStore::open(&default_database_path(config)).context("failed to open memory store")?;
    match action {
        WorkflowAction::List { limit, json } => {
            let workflows: Vec<WorkflowRecord> = store
                .list_workflows(limit)
                .context("failed to list workflows")?;
            if json {
                return write_json(&workflows, out);
            }
            if workflows.is_empty() {
                writeln!(out, "No saved workflows.")?;
            } else {
                for wf in workflows {
                    writeln!(
                        out,
                        "{} ({} steps) — {}",
                        wf.name,
                        wf.steps.len(),
                        wf.description
                    )?;
                }
            }
            Ok(())
        }
        WorkflowAction::Show { name, json } => {
            let wf = store
                .get_workflow(&name)
                .with_context(|| format!("failed to load workflow `{name}`"))?;
            if json {
                return write_json(&wf, out);
            }
            writeln!(out, "Workflow `{}`: {}", wf.name, wf.description)?;
            for (idx, s) in wf.steps.iter().enumerate() {
                writeln!(
                    out,
                    "  {idx}: [{}] {}",
                    s.step.action.permission_class(),
                    s.step.action.target_summary()
                )?;
            }
            Ok(())
        }
        WorkflowAction::Replay { name, json } => {
            let wf = store
                .get_workflow(&name)
                .with_context(|| format!("failed to load workflow `{name}`"))?;
            let steps = wf.steps.into_iter().map(|s| s.step).collect();
            let executor = DesktopExecutor::connect_with_user_scope(&config.paths.fs_roots)
                .context("failed to connect desktop executor with user folder scope")?;
            let orchestrator = Orchestrator::default();
            let approver = InteractiveTerminalApprover;
            let ctx = live_precondition_context(true);
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .context("failed to build async runtime")?;
            let cancel = CancelToken::new();
            let _esc_guard = EscAbortGuard::start({
                let esc_cancel = cancel.clone();
                move || esc_cancel.cancel()
            })
            .ok();
            let exec_report = rt
                .block_on(orchestrator.replay_workflow(
                    &store,
                    &name,
                    &ctx,
                    &executor,
                    Some(&approver),
                    &cancel,
                ))
                .with_context(|| format!("failed to replay workflow `{name}`"))?;

            let summary = AskReport {
                instruction: format!("replay workflow: {name}"),
                summary: format!("Replayed workflow `{name}`"),
                dry_run: false,
                turns_executed: 1,
                final_state: Some(exec_report.final_state),
                steps,
                audit: exec_report.audit,
                error: exec_report.error,
            };
            if json {
                write_json(&summary, out)?;
                if let Some(err) = summary.error {
                    anyhow::bail!("{err}");
                }
                return Ok(());
            }
            writeln!(out, "Workflow `{name}` outcome: {:?}", summary.final_state)?;
            if let Some(err) = summary.error {
                anyhow::bail!("{err}");
            }
            Ok(())
        }
        WorkflowAction::Delete { name } => {
            store
                .delete_workflow(&name)
                .with_context(|| format!("failed to delete workflow `{name}`"))?;
            writeln!(out, "deleted workflow `{name}`")?;
            Ok(())
        }
    }
}

pub(crate) fn run_voice_command<W: Write>(
    config: &AppConfig,
    model_override: Option<&str>,
    action: VoiceAction,
    out: &mut W,
) -> anyhow::Result<()> {
    let override_path = model_override.map(std::path::Path::new);
    match action {
        VoiceAction::Status { json } => {
            let report = build_voice_status_report(config, model_override);
            if json {
                return write_json(&report, out);
            }
            writeln!(out, "Engine: {}", report.engine)?;
            writeln!(out, "Model Dir: {}", report.model_dir.display())?;
            writeln!(out, "Installed: {}", report.installed)?;
            writeln!(
                out,
                "Recommended CPU Threads: {}",
                report.recommended_cpu_threads
            )?;
            if !report.missing_files.is_empty() {
                writeln!(out, "Missing Files: {}", report.missing_files.join(", "))?;
                writeln!(out, "Run `seadive voice download` to install (~257 MiB).")?;
            }
            Ok(())
        }
        VoiceAction::Download { dir } => {
            let dest_dir = dir.unwrap_or_else(|| {
                resolve_moonshine_model_dir_with_override(
                    config.paths.data_dir.as_deref(),
                    override_path,
                )
            });
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .context("failed to build async runtime")?;
            writeln!(
                out,
                "Downloading Moonshine Medium CPU model from {MOONSHINE_MEDIUM_DOWNLOAD_URL} to {}...",
                dest_dir.display()
            )?;
            let installed = rt
                .block_on(download_moonshine_medium_model(
                    &dest_dir,
                    &CancelToken::new(),
                ))
                .with_context(|| {
                    format!(
                        "failed downloading Moonshine model to `{}`",
                        dest_dir.display()
                    )
                })?;
            writeln!(
                out,
                "Moonshine Medium CPU model ready at {}",
                installed.display()
            )?;
            Ok(())
        }
        VoiceAction::Transcribe {
            path,
            threads,
            json,
        } => {
            let report = transcribe_wav_file(config, model_override, &path, threads)?;
            if json {
                return write_json(&report, out);
            }
            writeln!(out, "Transcript: {}", report.transcript)?;
            writeln!(
                out,
                "Timing: load={}ms | inference={}ms | audio={}ms | threads={}",
                report.cold_load_ms,
                report.inference_ms,
                report.audio_duration_ms,
                report.threads_used
            )?;
            writeln!(
                out,
                "RAM (Working Set): {:.1} MiB -> {:.1} MiB (after load) -> {:.1} MiB (after infer)",
                report.working_set_before_bytes as f64 / (1024.0 * 1024.0),
                report.working_set_after_load_bytes as f64 / (1024.0 * 1024.0),
                report.working_set_after_infer_bytes as f64 / (1024.0 * 1024.0),
            )?;
            Ok(())
        }
    }
}

pub(crate) fn run_update_command<W: Write>(check_only: bool, out: &mut W) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("failed to build async runtime")?;
    let cancel = CancelToken::new();
    let current = env!("CARGO_PKG_VERSION");
    writeln!(
        out,
        "Checking GitHub Releases for Seadive updates (current v{current})..."
    )?;
    let release = rt
        .block_on(seadive_session::check_latest_release(current, &cancel))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    if !release.update_available {
        writeln!(
            out,
            "Seadive CLI is up to date (v{}).",
            release.current_version
        )?;
        return Ok(());
    }
    writeln!(
        out,
        "Update available: v{} -> v{} ({})",
        release.current_version, release.latest_version, release.release_url
    )?;
    if check_only {
        writeln!(out, "Run `seadive update` to download and install.")?;
        return Ok(());
    }
    writeln!(out, "Downloading & verifying seadive.exe via SHA-256...")?;
    let report = rt
        .block_on(seadive_session::install_release_update(
            &release, false, &cancel,
        ))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    writeln!(
        out,
        "Updated seadive.exe to v{} at {}. Restart Seadive to use the new version.",
        report.version,
        report.primary_path.display()
    )?;
    Ok(())
}

pub(crate) fn run_vision_command<W: Write>(
    config: &AppConfig,
    action: VisionAction,
    out: &mut W,
) -> anyhow::Result<()> {
    match action {
        VisionAction::Status { json } => {
            let report = build_vision_status_report(config);
            if json {
                return write_json(&report, out);
            }
            writeln!(
                out,
                "Windows OCR: built-in (`Windows.Media.Ocr`, zero download)"
            )?;
            writeln!(
                out,
                "Icon Detector (`OmniParser-icon_detect` INT8 CPU ONNX): {}",
                if report.icon_detect_installed {
                    "installed"
                } else {
                    "not downloaded (heuristic fallback active)"
                }
            )?;
            writeln!(out, "Model Path: {}", report.icon_detect_path.display())?;
            writeln!(
                out,
                "Recommended CPU Threads: {}",
                report.recommended_cpu_threads
            )?;
            if !report.icon_detect_installed {
                writeln!(
                    out,
                    "Run `seadive vision download` to install optional `model_int8.onnx` (~3.08 MiB)."
                )?;
            }
            Ok(())
        }
        VisionAction::Download { path } => {
            let dest_path = path.unwrap_or_else(|| {
                resolve_icon_detect_model_path(config.paths.data_dir.as_deref())
            });
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .context("failed to build async runtime")?;
            writeln!(
                out,
                "Downloading OmniParser icon_detect INT8 ONNX from {ICON_DETECT_MODEL_DOWNLOAD_URL} to {}...",
                dest_path.display()
            )?;
            let installed = rt
                .block_on(download_icon_detect_model(&dest_path, &CancelToken::new()))
                .with_context(|| {
                    format!(
                        "failed downloading icon_detect model to `{}`",
                        dest_path.display()
                    )
                })?;
            writeln!(
                out,
                "Icon detector CPU model ready at {}",
                installed.display()
            )?;
            Ok(())
        }
    }
}
