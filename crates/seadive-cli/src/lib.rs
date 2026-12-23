#![forbid(unsafe_code)]
//! CLI entry point, desktop inspection, and benchmarks for Seadive.

use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand, ValueEnum};
use seadive_core::{CliOverrides, LogFormat, LogLevel, WindowId, default_config_path, load_config};
use seadive_intelligence::{
    ModelBytes, configure_model_bytes_loader, configure_ort_hardware_hint_ex,
};
use seadive_perception::observe_desktop;
use seadive_safety::ApprovalMode;
use seadive_telemetry::init_logging;
use seadive_windows::{
    MappedFile, UiaClient, enable_per_monitor_v2_dpi, enumerate_windows, ort_llc_thread_config,
};

mod commands;
mod providers;
pub mod tui;

pub use seadive_session::{
    AskReport, BenchmarkReport, DoctorReport, DoctorSourceInfo, LatencyStats, ProviderSummary,
    ResourceMetrics, VisionStatusReport, VoiceStatusReport, VoiceTranscribeReport,
    build_provider_summaries,
};

use crate::commands::{
    run_ask_command, run_history_command, run_update_command, run_vision_command,
    run_voice_command, run_workflow_command, write_benchmark_report, write_doctor_report,
    write_observation, write_windows,
};
use crate::providers::{run_credentials_command, run_provider_command, run_setup_command};
use crate::tui::run_interactive_ui;
use seadive_session::{
    build_doctor_report, cleanup_old_update_artifacts, collect_provider_env_keys,
    resolve_saved_approval_mode, run_native_benchmarks, sync_current_install_version,
};

/// CLI selectable approval policy (`confirm`, `auto-ui`, `full-auto`, or `guide`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum CliApprovalMode {
    /// Default: prompt for confirmation on all modifying and consequential actions.
    #[default]
    Confirm,
    /// Auto-approve UI and browser steps; prompt only for file/process actions.
    AutoUi,
    /// Execute all validated steps automatically without Y/N prompts (safety validation active).
    FullAuto,
    /// Guide ("Show Me"): display animated overlays and step numbers without injecting input.
    Guide,
}

impl From<CliApprovalMode> for ApprovalMode {
    fn from(value: CliApprovalMode) -> Self {
        match value {
            CliApprovalMode::Confirm => Self::Confirm,
            CliApprovalMode::AutoUi => Self::AutoUi,
            CliApprovalMode::FullAuto => Self::FullAuto,
            CliApprovalMode::Guide => Self::Guide,
        }
    }
}

/// Seadive native Windows computer-use agent CLI.
#[derive(Debug, Parser)]
#[command(
    name = "seadive",
    version,
    about = "Seadive Windows computer-use runtime"
)]
pub struct Cli {
    /// Path to an explicit TOML configuration file.
    #[arg(long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Override configured log level (error, warn, info, debug, trace).
    #[arg(long, global = true, value_name = "LEVEL")]
    pub log_level: Option<LogLevel>,

    /// Override configured log format (compact, pretty, json).
    #[arg(long, global = true, value_name = "FORMAT")]
    pub log_format: Option<LogFormat>,

    /// Override the data directory path.
    #[arg(long, global = true, value_name = "PATH")]
    pub data_dir: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Command>,
}

/// Parses a hexadecimal (`0x...`) or decimal window handle into [`WindowId`].
pub fn parse_window_id(raw: &str) -> Result<WindowId, String> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        isize::from_str_radix(hex, 16)
            .map(WindowId)
            .map_err(|e| format!("invalid hex HWND `{raw}`: {e}"))
    } else {
        trimmed
            .parse::<isize>()
            .map(WindowId)
            .map_err(|e| format!("invalid decimal HWND `{raw}`: {e}"))
    }
}

/// Available CLI subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Inspect resolved configuration and runtime environment.
    Doctor {
        /// Emit diagnostics as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Enumerate visible top-level desktop windows.
    Windows {
        /// Emit window list as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Inspect the active or specified window via UI Automation and optional capture.
    Observe {
        /// Target window handle (decimal or 0x-prefixed hex); defaults to foreground window.
        #[arg(long, value_parser = parse_window_id)]
        window: Option<WindowId>,
        /// Maximum UI Automation subtree depth.
        #[arg(long, default_value_t = 2)]
        depth: usize,
        /// Maximum UI Automation nodes to return.
        #[arg(long, default_value_t = 32)]
        max_nodes: usize,
        /// Capture a single on-demand Windows Graphics Capture frame.
        #[arg(long)]
        capture: bool,
        /// Emit observation as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Measure native Windows operation latencies (P50/P95/P99).
    Benchmark {
        /// Number of timed iterations per operation.
        #[arg(long, default_value_t = 10)]
        iterations: usize,
        /// Also benchmark Windows Graphics Capture primary display readback.
        #[arg(long)]
        capture: bool,
        /// Emit benchmark results as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Plan and execute a natural-language instruction via iterative hybrid intelligence.
    Ask {
        /// Natural-language instruction to plan and execute.
        instruction: String,
        /// Plan and validate without executing desktop actions.
        #[arg(long)]
        dry_run: bool,
        /// Include on-demand WGC screenshots across observation turns.
        #[arg(long)]
        vision: bool,
        /// Force screenshot capture off even when enabled in config.toml.
        #[arg(long, conflicts_with = "vision")]
        no_vision: bool,
        /// Disable Set-of-Marks (Windows OCR + icon detection) screenshot tagging.
        #[arg(long)]
        no_som: bool,
        /// Optional safety ceiling on observe -> plan -> execute iterations (0 = unlimited/default).
        #[arg(long, default_value_t = 0)]
        max_turns: usize,
        /// Local Chrome DevTools Protocol port for DOM inspection and actions (0 disables).
        #[arg(long, default_value_t = 9222)]
        cdp_port: u16,
        /// Execution approval policy override (`confirm`, `auto-ui`, `full-auto`, or `guide`). Defaults to saved preference.
        #[arg(long, value_enum)]
        mode: Option<CliApprovalMode>,
        /// Emit plan and execution report as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Manage provider API keys in the shared encrypted store (`keys.dpapi`).
    Credentials {
        #[command(subcommand)]
        action: CredentialAction,
    },
    /// Configure popular Top 10 OpenAI-compatible providers, custom endpoints, and models.
    Provider {
        #[command(subcommand)]
        action: ProviderAction,
    },
    /// List compatible chat/planning models from the active or specified provider.
    Models {
        /// Built-in preset ID/name or saved custom provider name (defaults to active).
        provider: Option<String>,
        /// Override base URL directly for ad-hoc model listing.
        #[arg(long)]
        base_url: Option<String>,
        /// Emit listed models as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Inspect persisted task execution history.
    History {
        /// Maximum number of recent tasks to display.
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Show detailed action records for a single task ID.
        #[arg(long)]
        task_id: Option<i64>,
        /// Emit output as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Inspect, replay, or delete saved workflows.
    Workflow {
        #[command(subcommand)]
        action: WorkflowAction,
    },
    /// Launch the interactive Ratatui dashboard with push-to-talk voice commands.
    Ui {
        /// Enable on-demand WGC screenshots during observation turns.
        #[arg(long)]
        vision: bool,
        /// Force screenshot capture off even when enabled in config.toml.
        #[arg(long, conflicts_with = "vision")]
        no_vision: bool,
        /// Disable Set-of-Marks (Windows OCR + icon detection) screenshot tagging.
        #[arg(long)]
        no_som: bool,
        /// Enable continuous Hands-Free English listening (Silero VAD + Moonshine CPU).
        #[arg(long)]
        hands_free: bool,
        /// Open the first-run setup wizard on launch.
        #[arg(long)]
        setup: bool,
        /// Local Chrome DevTools Protocol port for DOM inspection (0 disables).
        #[arg(long, default_value_t = 9222)]
        cdp_port: u16,
        /// Optional safety ceiling on observe -> plan -> execute turns (0 = unlimited/default).
        #[arg(long, default_value_t = 0)]
        max_turns: usize,
        /// Initial execution approval policy override (`confirm`, `auto-ui`, `full-auto`, or `guide`). Defaults to saved preference.
        #[arg(long, value_enum)]
        mode: Option<CliApprovalMode>,
    },
    /// Run the interactive first-time setup wizard (provider, API key, model, safety mode).
    Setup,
    /// Manage and test the on-device CPU Moonshine speech-to-text engine.
    Voice {
        #[command(subcommand)]
        action: VoiceAction,
    },
    /// Inspect built-in Windows OCR and manage optional Set-of-Marks icon detector weights.
    Vision {
        #[command(subcommand)]
        action: VisionAction,
    },
    /// Check GitHub Releases and self-update the Seadive CLI binary.
    Update {
        /// Only check if a newer release is available without installing.
        #[arg(long)]
        check: bool,
    },
}

/// Subcommands for CPU Set-of-Marks vision setup (built-in Windows OCR + optional icon_detect).
#[derive(Debug, Subcommand)]
pub enum VisionAction {
    /// Inspect Windows OCR readiness and optional `OmniParser-icon_detect` status.
    Status {
        /// Emit output as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Download and install optional `OmniParser-icon_detect` INT8 CPU ONNX (~3.08 MiB).
    Download {
        /// Optional destination path for `model_int8.onnx`.
        #[arg(long)]
        path: Option<PathBuf>,
    },
}

/// Subcommands for local CPU Moonshine speech-to-text setup and transcription.
#[derive(Debug, Subcommand)]
pub enum VoiceAction {
    /// Inspect local Moonshine model availability and CPU thread settings.
    Status {
        /// Emit output as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Download and verify the `moonshine-medium-streaming-en` CPU model (~257 MiB).
    Download {
        /// Optional custom destination directory for model files.
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Transcribe a 16 kHz PCM16 WAV file strictly on CPU and report memory/latency stats.
    Transcribe {
        /// Path to the 16 kHz PCM16 `.wav` audio file.
        path: PathBuf,
        /// Override CPU intra-op thread count.
        #[arg(long)]
        threads: Option<usize>,
        /// Emit output as formatted JSON.
        #[arg(long)]
        json: bool,
    },
}

/// Subcommands for saved workflow management and precondition-checked replay.
#[derive(Debug, Subcommand)]
pub enum WorkflowAction {
    /// List recorded workflows.
    List {
        /// Maximum number of workflows to return.
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Emit output as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show detailed steps and preconditions for a saved workflow.
    Show {
        /// Workflow name.
        name: String,
        /// Emit output as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Revalidate preconditions and replay a saved workflow.
    Replay {
        /// Workflow name.
        name: String,
        /// Emit replay report as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Delete a saved workflow.
    Delete {
        /// Workflow name.
        name: String,
    },
}

/// Subcommands for the shared DPAPI-encrypted multi-key store (`keys.dpapi`).
#[derive(Debug, Subcommand)]
pub enum CredentialAction {
    /// Check whether at least one enabled key exists (never prints the secret).
    Status {
        /// Credential target name override.
        #[arg(long)]
        target: Option<String>,
        /// Built-in preset ID/name or saved custom provider name.
        #[arg(long)]
        provider: Option<String>,
    },
    /// List saved keys (name, enabled state, priority order, masked hint) for a provider.
    List {
        /// Credential target name override.
        #[arg(long)]
        target: Option<String>,
        /// Built-in preset ID/name or saved custom provider name.
        #[arg(long)]
        provider: Option<String>,
        /// Emit key metadata as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Add a named API key from standard input to `keys.dpapi` (enabled by default).
    AddStdin {
        /// Credential target name override.
        #[arg(long)]
        target: Option<String>,
        /// Built-in preset ID/name or saved custom provider name.
        #[arg(long)]
        provider: Option<String>,
        /// Display name for this API key (e.g. "Personal", "Backup").
        #[arg(long)]
        name: Option<String>,
    },
    /// Store an API key from standard input into the shared DPAPI key store (`keys.dpapi`).
    SetStdin {
        /// Credential target name override.
        #[arg(long)]
        target: Option<String>,
        /// Built-in preset ID/name or saved custom provider name.
        #[arg(long)]
        provider: Option<String>,
        /// Optional display name for this API key.
        #[arg(long)]
        name: Option<String>,
    },
    /// Rename an existing saved API key by ID.
    Rename {
        /// Key ID from `seadive credentials list`.
        #[arg(long)]
        id: u64,
        /// New display name for the key.
        #[arg(long)]
        name: String,
        /// Credential target name override.
        #[arg(long)]
        target: Option<String>,
        /// Built-in preset ID/name or saved custom provider name.
        #[arg(long)]
        provider: Option<String>,
    },
    /// Toggle a saved API key ON by ID.
    Enable {
        /// Key ID from `seadive credentials list`.
        #[arg(long)]
        id: u64,
        /// Credential target name override.
        #[arg(long)]
        target: Option<String>,
        /// Built-in preset ID/name or saved custom provider name.
        #[arg(long)]
        provider: Option<String>,
    },
    /// Toggle a saved API key OFF by ID (refuses to disable the last enabled key).
    Disable {
        /// Key ID from `seadive credentials list`.
        #[arg(long)]
        id: u64,
        /// Credential target name override.
        #[arg(long)]
        target: Option<String>,
        /// Built-in preset ID/name or saved custom provider name.
        #[arg(long)]
        provider: Option<String>,
    },
    /// Reorder a saved API key up or down in failover priority order.
    Move {
        /// Key ID from `seadive credentials list`.
        #[arg(long)]
        id: u64,
        /// Direction: `up` (higher priority) or `down` (lower priority).
        #[arg(long)]
        direction: String,
        /// Credential target name override.
        #[arg(long)]
        target: Option<String>,
        /// Built-in preset ID/name or saved custom provider name.
        #[arg(long)]
        provider: Option<String>,
    },
    /// Delete a specific key by `--id` (or clear all keys for the provider when omitted).
    Delete {
        /// Optional key ID from `seadive credentials list`.
        #[arg(long)]
        id: Option<u64>,
        /// Credential target name override.
        #[arg(long)]
        target: Option<String>,
        /// Built-in preset ID/name or saved custom provider name.
        #[arg(long)]
        provider: Option<String>,
    },
}

/// Subcommands for managing OpenAI-compatible providers, custom endpoints, and listed models.
#[derive(Debug, Subcommand)]
pub enum ProviderAction {
    /// List the Top 10 built-in OpenAI-compatible providers and any saved custom providers.
    List {
        /// Emit provider summaries as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Fetch and display compatible models from a provider's `/models` endpoint.
    Models {
        /// Built-in preset ID/name or saved custom provider name (defaults to active).
        provider: Option<String>,
        /// Override base URL directly for ad-hoc model listing.
        #[arg(long)]
        base_url: Option<String>,
        /// Emit listed models as formatted JSON.
        #[arg(long)]
        json: bool,
    },
    /// Switch the active provider (built-in preset or saved custom provider) and save config.
    Use {
        /// Built-in preset ID/name (e.g. `openai`, `google`, `groq`, `ollama`) or custom name.
        provider: String,
        /// Model ID to activate (defaults to provider default model).
        #[arg(long)]
        model: Option<String>,
    },
    /// Save a custom OpenAI-compatible provider (HTTPS remote or local loopback URL).
    Add {
        /// Saved display name for this custom provider (e.g. "LM Studio").
        name: String,
        /// Base endpoint URL (e.g. "http://localhost:1234/v1" or "https://api.example.com/v1").
        #[arg(long)]
        base_url: String,
        /// Optional default model ID for this provider.
        #[arg(long)]
        model: Option<String>,
        /// Read API key from stdin and store securely in `keys.dpapi` (Windows DPAPI).
        #[arg(long)]
        api_key_stdin: bool,
        /// Mark authentication optional (automatic for localhost when no key is supplied).
        #[arg(long)]
        no_auth: bool,
        /// Also activate this custom provider immediately.
        #[arg(long)]
        r#use: bool,
    },
    /// Remove a saved custom provider profile (and delete its stored credential if present).
    Remove {
        /// Saved custom provider name to remove.
        name: String,
    },
}

/// Executes the parsed CLI against an environment lookup and output writer.
pub fn run_cli<F, W>(
    cli: Cli,
    env_lookup: F,
    out: &mut W,
    init_global_logging: bool,
) -> anyhow::Result<()>
where
    F: Fn(&str) -> Option<String>,
    W: Write,
{
    enable_per_monitor_v2_dpi();
    cleanup_old_update_artifacts();
    sync_current_install_version();

    let (config_path, explicit_file) = match cli.config {
        Some(path) => (Some(path), true),
        None => (default_config_path(), false),
    };

    let overrides = CliOverrides {
        log_level: cli.log_level,
        log_format: cli.log_format,
        data_dir: cli.data_dir,
    };

    let loaded = load_config(
        config_path.as_deref(),
        explicit_file,
        &env_lookup,
        &overrides,
    )
    .context("failed to load configuration")?;

    if init_global_logging {
        init_logging(&loaded.config.logging).context("failed to initialize logging")?;
        tracing::debug!(
            version = env!("CARGO_PKG_VERSION"),
            log_level = %loaded.config.logging.level,
            log_format = %loaded.config.logging.format,
            "seadive initialized"
        );
    }

    let needs_ort = matches!(
        &cli.command,
        Some(
            Command::Ask { .. }
                | Command::Ui { .. }
                | Command::Voice { .. }
                | Command::Vision { .. }
        ) | None
    );
    if needs_ort {
        let llc_cfg = ort_llc_thread_config();
        configure_ort_hardware_hint_ex(
            llc_cfg.encoder_threads,
            llc_cfg.decoder_threads,
            llc_cfg.encoder_affinities,
            llc_cfg.decoder_affinities,
        );
        configure_model_bytes_loader(std::sync::Arc::new(|path| {
            MappedFile::open(path)
                .ok()
                .map(|m| std::sync::Arc::new(m) as ModelBytes)
        }));
    }

    match cli.command {
        Some(Command::Doctor { json }) => {
            let report =
                build_doctor_report(env!("CARGO_PKG_VERSION"), loaded.config, loaded.source);
            write_doctor_report(&report, json, out)
        }
        Some(Command::Windows { json }) => {
            let windows = enumerate_windows().context("failed to enumerate desktop windows")?;
            write_windows(&windows, json, out)
        }
        Some(Command::Observe {
            window,
            depth,
            max_nodes,
            capture,
            json,
        }) => {
            let uia = UiaClient::connect().context("failed to connect to UI Automation")?;
            let timeout = if capture {
                Some(Duration::from_secs(3))
            } else {
                None
            };
            let obs = observe_desktop(&uia, window, depth, max_nodes, timeout)
                .context("failed to observe desktop state")?;
            write_observation(&obs, json, out)
        }
        Some(Command::Benchmark {
            iterations,
            capture,
            json,
        }) => {
            let report = run_native_benchmarks(iterations, capture)?;
            write_benchmark_report(&report, json, out)
        }
        Some(Command::Ask {
            instruction,
            dry_run,
            vision,
            no_vision,
            no_som,
            max_turns,
            cdp_port,
            mode,
            json,
        }) => {
            if instruction.trim().is_empty() {
                anyhow::bail!("instruction must not be empty");
            }
            let effective_vision = if no_vision {
                false
            } else {
                vision || loaded.config.intelligence.vision_enabled
            };
            let env_keys = collect_provider_env_keys(&env_lookup);
            let effective_mode = mode
                .map(ApprovalMode::from)
                .unwrap_or_else(|| resolve_saved_approval_mode(&loaded.config));
            run_ask_command(
                &loaded.config,
                config_path.as_deref(),
                env_keys,
                &instruction,
                dry_run,
                effective_vision,
                no_som,
                max_turns,
                cdp_port,
                effective_mode,
                json,
                out,
            )
        }
        Some(Command::Credentials { action }) => {
            run_credentials_command(&loaded.config, config_path.as_deref(), action, out)
        }
        Some(Command::Provider { action }) => {
            let env_keys = collect_provider_env_keys(&env_lookup);
            run_provider_command(
                loaded.config,
                config_path.as_deref(),
                &env_keys,
                action,
                out,
            )
        }
        Some(Command::Models {
            provider,
            base_url,
            json,
        }) => {
            let env_keys = collect_provider_env_keys(&env_lookup);
            run_provider_command(
                loaded.config,
                config_path.as_deref(),
                &env_keys,
                ProviderAction::Models {
                    provider,
                    base_url,
                    json,
                },
                out,
            )
        }
        Some(Command::History {
            limit,
            task_id,
            json,
        }) => run_history_command(&loaded.config, limit, task_id, json, out),
        Some(Command::Workflow { action }) => run_workflow_command(&loaded.config, action, out),
        Some(Command::Setup) => {
            let env_keys = collect_provider_env_keys(&env_lookup);
            run_setup_command(loaded.config, config_path.as_deref(), &env_keys, out)
        }
        Some(Command::Ui {
            vision,
            no_vision,
            no_som,
            hands_free,
            setup,
            cdp_port,
            max_turns,
            mode,
        }) => {
            let effective_vision = if no_vision {
                false
            } else {
                vision || loaded.config.intelligence.vision_enabled
            };
            let env_keys = collect_provider_env_keys(&env_lookup);
            let effective_mode = mode
                .map(ApprovalMode::from)
                .unwrap_or_else(|| resolve_saved_approval_mode(&loaded.config));
            run_interactive_ui(
                &loaded.config,
                config_path,
                env_keys,
                effective_vision,
                !no_som,
                hands_free,
                cdp_port,
                max_turns,
                effective_mode,
                setup || !loaded.source.config_file_loaded,
            )
        }
        Some(Command::Voice { action }) => {
            let model_override = env_lookup("SEADIVE_MOONSHINE_MODEL_DIR");
            run_voice_command(&loaded.config, model_override.as_deref(), action, out)
        }
        Some(Command::Vision { action }) => run_vision_command(&loaded.config, action, out),
        Some(Command::Update { check }) => run_update_command(check, out),
        None => {
            if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
                let env_keys = collect_provider_env_keys(&env_lookup);
                let saved_mode = resolve_saved_approval_mode(&loaded.config);
                return run_interactive_ui(
                    &loaded.config,
                    config_path,
                    env_keys,
                    loaded.config.intelligence.vision_enabled,
                    true,
                    false,
                    9222,
                    0,
                    saved_mode,
                    !loaded.source.config_file_loaded,
                );
            }
            writeln!(
                out,
                "Seadive v{} (Windows desktop automation runtime)\nRun `seadive setup`, `seadive ui`, `seadive provider list`, `seadive models`, `seadive doctor`, `seadive windows`, `seadive observe`, `seadive ask [--mode guide]`, `seadive history`, `seadive workflow`, `seadive voice`, `seadive vision`, or `seadive --help`.",
                env!("CARGO_PKG_VERSION")
            )
            .context("failed to write CLI status output")?;
            Ok(())
        }
    }
}
