#![forbid(unsafe_code)]

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use seadive_bench::reporter::{compare_reports, regenerate_reports};
use seadive_bench::runner::{PromptMode, RunOptions, execute_benchmark};
use seadive_bench::sandbox::TaskSandbox;
use seadive_bench::schema::{BenchmarkRunReport, Domain, Tier};
use seadive_bench::tasks::filter_tasks;
use seadive_capture::is_capture_supported;
use seadive_core::{CliOverrides, ThinkingMode, default_config_path, load_config_from_env};
use seadive_session::{resolve_keys_for_provider_at, resolve_keys_path};
use seadive_windows::{UiaClient, resolve_browser_executable, virtual_screen_bounds, window_dpi};

#[derive(Parser)]
#[command(
    name = "seadive-bench",
    about = "Universal Real-World Windows Computer-Use Benchmark Suite"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Checks Windows environment, UIA, DXGI/WGC capture, Chromium, sandbox permissions, and provider config.
    VerifyEnv,
    /// Lists tasks in the 60-task benchmark catalog.
    List {
        #[arg(long, default_value = "all")]
        domain: String,
        #[arg(long)]
        tier: Option<u8>,
        #[arg(long)]
        offline_only: bool,
    },
    /// Executes benchmark tasks against the real Seadive runtime.
    Run {
        #[arg(long, default_value = "core")]
        suite: String,
        #[arg(long, value_enum, default_value_t = PromptModeArg::Stt)]
        prompt_mode: PromptModeArg,
        #[arg(long, default_value = "all")]
        domain: String,
        #[arg(long)]
        tier: Option<u8>,
        #[arg(long)]
        task: Option<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        thinking: Option<String>,
        #[arg(long, default_value_t = 1)]
        repeats: usize,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        pricing: Option<PathBuf>,
        #[arg(long, default_value_t = 1500)]
        cooldown_ms: u64,
        #[arg(long, default_value_t = 9333)]
        cdp_port: u16,
        /// Skips LLM calls and evaluates untouched seeded sandboxes to validate harness & reports.
        #[arg(long)]
        dry_run: bool,
    },
    /// Compares two report.json files side-by-side and outputs delta metrics.
    Compare {
        run_a: PathBuf,
        run_b: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Regenerates report.md and report.html from an existing report.json.
    Report {
        report_json: PathBuf,
        #[arg(long)]
        out_dir: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum PromptModeArg {
    Stt,
    Clean,
    Both,
}

impl From<PromptModeArg> for PromptMode {
    fn from(v: PromptModeArg) -> Self {
        match v {
            PromptModeArg::Stt => Self::Stt,
            PromptModeArg::Clean => Self::Clean,
            PromptModeArg::Both => Self::Both,
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Command::VerifyEnv => cmd_verify_env(),
        Command::List {
            domain,
            tier,
            offline_only,
        } => cmd_list(&domain, tier, offline_only),
        Command::Run {
            suite,
            prompt_mode,
            domain,
            tier,
            task,
            model,
            provider,
            thinking,
            repeats,
            out,
            pricing,
            cooldown_ms,
            cdp_port,
            dry_run,
        } => {
            let domain_filter = parse_domain(&domain)?;
            let tier_filter = parse_tier(tier)?;
            let thinking_override = parse_thinking(thinking.as_deref())?;
            let selected = filter_tasks(&suite, domain_filter, tier_filter, false, task.as_deref());
            if selected.is_empty() {
                anyhow::bail!("no benchmark tasks matched filters");
            }
            println!(
                "seadive-bench: running {} task(s) [suite={suite}, prompt_mode={}, dry_run={dry_run}]",
                selected.len(),
                PromptMode::from(prompt_mode).as_str()
            );
            let (report, out_dir) = execute_benchmark(
                selected,
                &RunOptions {
                    suite,
                    prompt_mode: prompt_mode.into(),
                    domain_filter: (domain != "all").then_some(domain),
                    tier_filter: tier,
                    task_filter: task,
                    model_override: model,
                    provider_override: provider,
                    thinking_override,
                    repeats,
                    out_dir: out,
                    pricing_path: pricing,
                    cooldown_ms,
                    cdp_port,
                    dry_run,
                },
            )
            .await?;
            let sc = &report.scorecard;
            println!(
                "\n=== SUMMARY ===\nStrict Pass@1: {:.1}% ({}/{})\nSBI: {:.2} | Median Wall: {}ms | Median TTFA: {}\nP50/P95 Local Overhead: {}ms / {}ms | Engine Speed Index: {:.1}\nAPI Calls: {} | Cache Hit: {:.1}% | Zero-Pixel: {:.1}% | Total Cost: ${:.4}\nFast-Path Triggered: {}/{}\nReports written to: {}",
                sc.strict_pass_rate_pct,
                sc.passed_tasks,
                sc.total_tasks,
                sc.sbi,
                sc.median_wall_ms,
                sc.median_ttfa_ms
                    .map_or_else(|| "n/a".to_string(), |v| format!("{v}ms")),
                sc.p50_local_overhead_ms,
                sc.p95_local_overhead_ms,
                sc.engine_speed_index,
                sc.total_api_calls,
                sc.cache_hit_pct,
                sc.zero_pixel_turn_pct,
                sc.total_cost_usd,
                sc.fast_path_count,
                sc.total_tasks,
                out_dir.display()
            );
            Ok(())
        }
        Command::Compare { run_a, run_b, out } => {
            let a: BenchmarkRunReport = serde_json::from_str(&std::fs::read_to_string(&run_a)?)
                .with_context(|| format!("failed reading {}", run_a.display()))?;
            let b: BenchmarkRunReport = serde_json::from_str(&std::fs::read_to_string(&run_b)?)
                .with_context(|| format!("failed reading {}", run_b.display()))?;
            let diff = compare_reports(&a, &b);
            println!("{}", diff.markdown);
            if let Some(p) = out {
                std::fs::write(&p, &diff.markdown)?;
                println!("Saved diff report to {}", p.display());
            }
            Ok(())
        }
        Command::Report {
            report_json,
            out_dir,
        } => {
            let dir = out_dir
                .or_else(|| report_json.parent().map(PathBuf::from))
                .unwrap_or_else(|| PathBuf::from("."));
            regenerate_reports(&report_json, &dir)?;
            println!("Regenerated report.md and report.html in {}", dir.display());
            Ok(())
        }
    }
}

fn cmd_verify_env() -> Result<()> {
    println!("=== seadive-bench verify-env ===");
    println!(
        "OS / Arch:       {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    match virtual_screen_bounds() {
        Ok(bounds) => println!(
            "Virtual Screen:  {}x{} (origin {},{})",
            bounds.width, bounds.height, bounds.left, bounds.top
        ),
        Err(e) => println!("Virtual Screen:  unavailable ({e})"),
    }
    let fg_dpi = seadive_windows::active_window()
        .ok()
        .map(|w| window_dpi(w.id));
    println!("Active Win DPI:  {fg_dpi:?}");
    println!(
        "UIA Connect:     {}",
        if UiaClient::connect().is_ok() {
            "OK"
        } else {
            "FAIL"
        }
    );
    println!(
        "WGC Supported:   {}",
        if is_capture_supported() { "OK" } else { "NO" }
    );
    let browser = resolve_browser_executable(Some("chrome"))
        .or_else(|| resolve_browser_executable(Some("edge")))
        .or_else(|| resolve_browser_executable(None));
    println!(
        "Chromium Browser:{}",
        browser.map_or_else(
            || " NOT FOUND".to_string(),
            |b| format!(" {} ({})", b.name, b.executable.display())
        )
    );
    let sandbox_base = TaskSandbox::base_root();
    let sandbox_ok = std::fs::create_dir_all(&sandbox_base).is_ok();
    println!(
        "Sandbox Root:    {} ({})",
        sandbox_base.display(),
        if sandbox_ok { "WRITABLE" } else { "ERROR" }
    );
    let cfg_path = default_config_path();
    let loaded = load_config_from_env(cfg_path.as_deref(), false, &CliOverrides::default())?;
    let keys_path = resolve_keys_path(cfg_path.as_deref());
    let empty_env = std::collections::HashMap::new();
    let keys = resolve_keys_for_provider_at(
        keys_path.as_deref(),
        &empty_env,
        &loaded.config.intelligence.base_url,
        None,
        &loaded.config.intelligence.credential_target,
    );
    let is_local = seadive_core::is_loopback_provider_url(&loaded.config.intelligence.base_url);
    println!("Active Endpoint: {}", loaded.config.intelligence.base_url);
    println!("Active Model:    {}", loaded.config.intelligence.model);
    println!(
        "Provider Key:    {}",
        if !keys.is_empty() {
            format!("OK ({} key(s) in keys.dpapi)", keys.len())
        } else if is_local {
            "AUTH OPTIONAL (loopback)".to_string()
        } else {
            "MISSING (configure via `seadive` or `keys.dpapi`)".to_string()
        }
    );
    Ok(())
}

fn cmd_list(domain: &str, tier: Option<u8>, offline_only: bool) -> Result<()> {
    let d = parse_domain(domain)?;
    let t = parse_tier(tier)?;
    let items = filter_tasks("full", d, t, offline_only, None);
    println!(
        "{:<34} {:<8} {:<4} {:<6} {:<9} HUMAN REF",
        "ID", "DOMAIN", "TIER", "SMOKE", "MODE"
    );
    println!("{}", "-".repeat(84));
    for task in &items {
        println!(
            "{:<34} {:<8} T{:<3} {:<6} {:<9} {}ms",
            task.id,
            task.domain.as_str(),
            task.tier.as_u8(),
            if task.smoke { "yes" } else { "-" },
            if task.live_web { "live_web" } else { "offline" },
            task.human_ref_ms
        );
    }
    println!("\nTotal: {} task(s)", items.len());
    Ok(())
}

fn parse_domain(raw: &str) -> Result<Option<Domain>> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "all" => Ok(None),
        "finance" => Ok(Some(Domain::Finance)),
        "dev" => Ok(Some(Domain::Dev)),
        "web" => Ok(Some(Domain::Web)),
        "windows" => Ok(Some(Domain::Windows)),
        "admin" => Ok(Some(Domain::Admin)),
        "visual" => Ok(Some(Domain::Visual)),
        other => anyhow::bail!(
            "unknown domain '{other}' (expected all|finance|dev|web|windows|admin|visual)"
        ),
    }
}

fn parse_tier(raw: Option<u8>) -> Result<Option<Tier>> {
    match raw {
        None => Ok(None),
        Some(1) => Ok(Some(Tier::Quick)),
        Some(2) => Ok(Some(Tier::Standard)),
        Some(3) => Ok(Some(Tier::CrossAppPro)),
        Some(4) => Ok(Some(Tier::LongHorizon)),
        Some(x) => anyhow::bail!("invalid tier {x} (expected 1..=4)"),
    }
}

fn parse_thinking(raw: Option<&str>) -> Result<Option<ThinkingMode>> {
    let Some(s) = raw else {
        return Ok(None);
    };
    match s.trim().to_ascii_lowercase().as_str() {
        "off" | "none" => Ok(Some(ThinkingMode::Off)),
        "minimal" => Ok(Some(ThinkingMode::Minimal)),
        "low" => Ok(Some(ThinkingMode::Low)),
        "medium" => Ok(Some(ThinkingMode::Medium)),
        "high" => Ok(Some(ThinkingMode::High)),
        "auto" => Ok(Some(ThinkingMode::Auto)),
        other => anyhow::bail!("invalid thinking mode '{other}'"),
    }
}
