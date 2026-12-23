use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context;
use seadive_agent::{DesktopExecutor, FilesystemScope, Orchestrator, extract_approval_records};
use seadive_capture::{capture_primary_monitor, is_capture_supported};
use seadive_core::{
    ActionId, ActionKind, ActionStep, AppConfig, ConfigSource, TaskId, TaskState, VerificationSpec,
};
use seadive_intelligence::{
    ICON_DETECT_MIN_BYTES, ICON_DETECT_MODEL_DOWNLOAD_URL, LocalMoonshineStt,
    MOONSHINE_MEDIUM_DOWNLOAD_URL, is_valid_model_file, missing_moonshine_model_files,
    recommended_cpu_threads, resolve_icon_detect_model_path,
    resolve_moonshine_model_dir_with_override,
};
use seadive_memory::{MemoryStore, TaskTelemetryRecord, default_database_path};
use seadive_runtime::CancelToken;
use seadive_safety::AuditEntry;
use seadive_windows::{
    UiaClient, active_window, current_process_resources, enumerate_windows,
    pin_current_thread_to_primary_p_core,
};
use serde::{Deserialize, Serialize};

/// Configuration provenance summary included in [`DoctorReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorSourceInfo {
    pub config_file: Option<PathBuf>,
    pub config_file_loaded: bool,
    pub env_overrides: Vec<String>,
    pub cli_overrides: Vec<String>,
}

/// Structured diagnostics produced by `seadive doctor` and the GUI Diagnostics view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorReport {
    pub version: String,
    pub os: String,
    pub arch: String,
    pub wgc_supported: bool,
    pub config: AppConfig,
    pub source: DoctorSourceInfo,
}

/// Latency distribution metrics in milliseconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LatencyStats {
    pub samples: usize,
    pub min_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    pub mean_ms: f64,
}

/// Process memory consumption metrics in MiB.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ResourceMetrics {
    pub working_set_mb: f64,
    pub private_mb: f64,
}

/// Native runtime latency and resource benchmark report (`SPEC.md` §14.1–§14.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkReport {
    pub idle_memory: ResourceMetrics,
    pub active_memory: ResourceMetrics,
    pub idle_cpu_percent: f64,
    pub window_enumeration: LatencyStats,
    pub local_action_dispatch: LatencyStats,
    pub uia_shallow_tree: Option<LatencyStats>,
    pub wgc_capture: Option<LatencyStats>,
}

/// Report produced by `seadive ask` and `seadive workflow replay`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AskReport {
    pub instruction: String,
    pub summary: String,
    pub dry_run: bool,
    #[serde(default)]
    pub turns_executed: usize,
    pub final_state: Option<TaskState>,
    pub steps: Vec<ActionStep>,
    pub audit: Vec<AuditEntry>,
    pub error: Option<String>,
}

/// Structured status output for `seadive voice status --json` and GUI Diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceStatusReport {
    pub engine: String,
    pub model_dir: PathBuf,
    pub installed: bool,
    pub missing_files: Vec<String>,
    pub download_url: String,
    pub recommended_cpu_threads: usize,
    #[serde(default)]
    pub recommended_decoder_threads: usize,
    #[serde(default)]
    pub turbo_cpu_recommended: bool,
    #[serde(default)]
    pub recommended_tier: String,
}

/// Structured benchmark/transcription output for `seadive voice transcribe --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceTranscribeReport {
    pub model_dir: PathBuf,
    pub threads_used: usize,
    pub audio_duration_ms: u64,
    pub cold_load_ms: u64,
    pub inference_ms: u64,
    pub working_set_before_bytes: u64,
    pub working_set_after_load_bytes: u64,
    pub working_set_after_infer_bytes: u64,
    pub private_before_bytes: u64,
    pub private_after_load_bytes: u64,
    pub private_after_infer_bytes: u64,
    pub cpu_time_load_us: u64,
    pub cpu_time_infer_us: u64,
    #[serde(default)]
    pub frontend_ms: u64,
    #[serde(default)]
    pub encoder_ms: u64,
    #[serde(default)]
    pub adapter_ms: u64,
    #[serde(default)]
    pub cross_kv_ms: u64,
    #[serde(default)]
    pub decoder_ms: u64,
    #[serde(default)]
    pub tokens_generated: usize,
    pub transcript: String,
}

/// Structured status output for `seadive vision status --json` and GUI Diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisionStatusReport {
    pub windows_ocr_builtin: bool,
    pub icon_detect_path: PathBuf,
    pub icon_detect_installed: bool,
    pub icon_detect_download_url: String,
    pub recommended_cpu_threads: usize,
}

/// Constructs a [`DoctorReport`] from resolved configuration and provenance.
#[must_use]
pub fn build_doctor_report(version: &str, config: AppConfig, source: ConfigSource) -> DoctorReport {
    DoctorReport {
        version: version.to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        wgc_supported: is_capture_supported(),
        config,
        source: DoctorSourceInfo {
            config_file: source.config_file,
            config_file_loaded: source.config_file_loaded,
            env_overrides: source
                .env_overrides
                .into_iter()
                .map(str::to_string)
                .collect(),
            cli_overrides: source
                .cli_overrides
                .into_iter()
                .map(str::to_string)
                .collect(),
        },
    }
}

/// Constructs a [`VoiceStatusReport`] inspecting Moonshine Medium CPU assets.
#[must_use]
pub fn build_voice_status_report(
    config: &AppConfig,
    model_override: Option<&str>,
) -> VoiceStatusReport {
    let model_dir = resolve_moonshine_model_dir_with_override(
        config.paths.data_dir.as_deref(),
        model_override.map(Path::new),
    );
    let missing_files = missing_moonshine_model_files(&model_dir);
    let profile =
        crate::hw_profile::load_hw_profile(crate::hw_profile::default_hw_profile_path().as_deref())
            .unwrap_or_else(crate::hw_profile::HardwareProfile::from_host_basics);
    VoiceStatusReport {
        engine: "moonshine-medium-streaming-en (CPU ONNX)".to_string(),
        model_dir,
        installed: missing_files.is_empty(),
        missing_files,
        download_url: MOONSHINE_MEDIUM_DOWNLOAD_URL.to_string(),
        recommended_cpu_threads: recommended_cpu_threads(),
        recommended_decoder_threads: seadive_intelligence::recommended_decoder_threads(),
        turbo_cpu_recommended: profile.turbo_cpu_recommended,
        recommended_tier: match profile.recommended_tier {
            seadive_intelligence::MoonshineModelTier::Medium => "medium-streaming-en".to_string(),
            seadive_intelligence::MoonshineModelTier::Small => "small-streaming-en".to_string(),
        },
    }
}

/// Constructs a [`VisionStatusReport`] inspecting built-in Windows OCR and optional `icon_detect`.
#[must_use]
pub fn build_vision_status_report(config: &AppConfig) -> VisionStatusReport {
    let icon_detect_path = resolve_icon_detect_model_path(config.paths.data_dir.as_deref());
    VisionStatusReport {
        windows_ocr_builtin: true,
        icon_detect_installed: is_valid_model_file(&icon_detect_path, ICON_DETECT_MIN_BYTES),
        icon_detect_path,
        icon_detect_download_url: ICON_DETECT_MODEL_DOWNLOAD_URL.to_string(),
        recommended_cpu_threads: recommended_cpu_threads(),
    }
}

/// Transcribes a 16 kHz PCM16 WAV file strictly on CPU and captures detailed timing/RAM telemetry.
pub fn transcribe_wav_file(
    config: &AppConfig,
    model_override: Option<&str>,
    wav_path: &Path,
    threads: Option<usize>,
) -> anyhow::Result<VoiceTranscribeReport> {
    let model_dir = resolve_moonshine_model_dir_with_override(
        config.paths.data_dir.as_deref(),
        model_override.map(Path::new),
    );
    let threads = threads.unwrap_or_else(recommended_cpu_threads).max(1);
    let wav = std::fs::read(wav_path)
        .with_context(|| format!("failed reading WAV file `{}`", wav_path.display()))?;

    pin_current_thread_to_primary_p_core(true);
    let before = current_process_resources().ok();
    let load_started = Instant::now();
    let stt = LocalMoonshineStt::load_cpu(&model_dir, threads)
        .context("failed loading Moonshine CPU engine")?;
    let cold_load_ms = load_started.elapsed().as_millis() as u64;
    let after_load = current_process_resources().ok();

    let stats = stt
        .transcribe_wav_with_stats(&wav)
        .context("Moonshine transcription failed")?;
    let after_infer = current_process_resources().ok();

    let ws_before = before.as_ref().map_or(0, |r| r.working_set_bytes);
    let ws_load = after_load.as_ref().map_or(0, |r| r.working_set_bytes);
    let ws_infer = after_infer.as_ref().map_or(0, |r| r.working_set_bytes);
    let priv_before = before.as_ref().map_or(0, |r| r.private_bytes);
    let priv_load = after_load.as_ref().map_or(0, |r| r.private_bytes);
    let priv_infer = after_infer.as_ref().map_or(0, |r| r.private_bytes);
    let cpu_before = before.as_ref().map_or(0, |r| r.cpu_time_us);
    let cpu_load = after_load.as_ref().map_or(cpu_before, |r| r.cpu_time_us);
    let cpu_infer = after_infer.as_ref().map_or(cpu_load, |r| r.cpu_time_us);

    Ok(VoiceTranscribeReport {
        model_dir,
        threads_used: stats.threads_used,
        audio_duration_ms: stats.audio_duration_ms,
        cold_load_ms,
        inference_ms: stats.inference_ms,
        working_set_before_bytes: ws_before,
        working_set_after_load_bytes: ws_load,
        working_set_after_infer_bytes: ws_infer,
        private_before_bytes: priv_before,
        private_after_load_bytes: priv_load,
        private_after_infer_bytes: priv_infer,
        cpu_time_load_us: cpu_load.saturating_sub(cpu_before),
        cpu_time_infer_us: cpu_infer.saturating_sub(cpu_load),
        frontend_ms: stats.frontend_ms,
        encoder_ms: stats.encoder_ms,
        adapter_ms: stats.adapter_ms,
        cross_kv_ms: stats.cross_kv_ms,
        decoder_ms: stats.decoder_ms,
        tokens_generated: stats.tokens_generated,
        transcript: stats.transcript,
    })
}

/// Persists a completed task's audit trail and approvals into SQLite using `store` if cached.
#[allow(clippy::too_many_arguments)]
pub fn persist_task_execution(
    cached_store: Option<&MemoryStore>,
    config: &AppConfig,
    session_kind: &str,
    instruction: &str,
    summary: &str,
    final_state: TaskState,
    audit: &[AuditEntry],
    error: Option<&str>,
) {
    persist_task_execution_with_telemetry(
        cached_store,
        config,
        session_kind,
        instruction,
        summary,
        final_state,
        audit,
        error,
        None,
    );
}

/// Persists a task execution alongside real start time, token usage, and per-stage latency totals.
#[allow(clippy::too_many_arguments)]
pub fn persist_task_execution_with_telemetry(
    cached_store: Option<&MemoryStore>,
    config: &AppConfig,
    session_kind: &str,
    instruction: &str,
    summary: &str,
    final_state: TaskState,
    audit: &[AuditEntry],
    error: Option<&str>,
    telemetry: Option<&TaskTelemetryRecord>,
) {
    let owned_store;
    let store = match cached_store {
        Some(existing) => existing,
        None => {
            let db_path = default_database_path(config);
            match MemoryStore::open(&db_path) {
                Ok(opened) => {
                    owned_store = opened;
                    &owned_store
                }
                Err(err) => {
                    tracing::warn!(path = %db_path.display(), %err, "memory store unavailable; task history will not be persisted");
                    return;
                }
            }
        }
    };
    match store.begin_session(session_kind, "{}") {
        Ok(session) => {
            let approvals = extract_approval_records(audit);
            if let Err(err) = store.record_task_execution_with_telemetry(
                &session.id,
                instruction,
                Some(summary),
                final_state,
                audit,
                &approvals,
                error,
                telemetry,
            ) {
                tracing::warn!(%err, "failed to persist task execution history");
            }
            if let Err(err) = store.end_session(&session.id) {
                tracing::warn!(%err, "failed to finalize session record");
            }
        }
        Err(err) => tracing::warn!(%err, "failed to begin session record"),
    }
}

/// Converts raw provider/system errors into clear, actionable messages without matching bare numbers
/// (such as screen coordinates `429, 503`).
#[must_use]
pub fn format_user_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("http 401")
        || lower.contains("status 401")
        || lower.contains("authentication failed")
    {
        return format!(
            "Authentication failed (HTTP 401): open Providers ([F9] in UI) or check `base_url`/`model` in %APPDATA%\\Seadive\\config.toml and verify your enabled keys via `seadive credentials list`. ({raw})"
        );
    }
    if lower.contains("http 429") || lower.contains("status 429") || lower.contains("rate limit") {
        return "AI provider rate limit reached — please wait a few seconds and try again."
            .to_string();
    }
    if lower.contains("http 503")
        || lower.contains("status 503")
        || lower.contains("high demand")
        || lower.contains("service unavailable")
    {
        return "AI service is temporarily busy (HTTP 503) — please wait a few seconds and try again."
            .to_string();
    }
    if lower.contains("timed out") {
        return format!(
            "Request or desktop step timed out — retry or press F5 if an app is unresponsive. ({raw})"
        );
    }
    if lower.contains("no filesystemscope") {
        return "Folder access is restricted for that path; configure allowed folders under `[paths].fs_roots` in %APPDATA%\\Seadive\\config.toml.".to_string();
    }
    if lower.contains("invalid model response") {
        return format!(
            "The AI returned an action plan that failed validation after retrying — try rephrasing or simplifying your request. ({raw})"
        );
    }
    if (lower.contains("error sending request") || lower.contains("connect"))
        && lower.contains("provider unavailable")
    {
        return format!(
            "Unable to reach AI endpoint — check your internet connection or `base_url` in %APPDATA%\\Seadive\\config.toml. ({raw})"
        );
    }
    raw.to_string()
}

fn to_mib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs native Windows operation latency benchmarks (`enumerate_windows`, UIA, local dispatch,
/// optional WGC capture) plus current idle/active RAM and idle CPU readings.
pub fn run_native_benchmarks(
    iterations: usize,
    include_capture: bool,
) -> anyhow::Result<BenchmarkReport> {
    if iterations == 0 {
        anyhow::bail!("iterations must be at least 1");
    }

    let idle_before =
        current_process_resources().context("failed to read initial process resources")?;
    let dwell_start = Instant::now();
    std::thread::sleep(Duration::from_millis(250));
    let dwell_us = dwell_start.elapsed().as_secs_f64() * 1_000_000.0;
    let idle_after =
        current_process_resources().context("failed to read post-idle process resources")?;
    let idle_cpu_delta_us = idle_after
        .cpu_time_us
        .saturating_sub(idle_before.cpu_time_us) as f64;
    let idle_cpu_percent = if dwell_us > 0.0 {
        (idle_cpu_delta_us / dwell_us) * 100.0
    } else {
        0.0
    };
    let idle_memory = ResourceMetrics {
        working_set_mb: to_mib(idle_after.working_set_bytes),
        private_mb: to_mib(idle_after.private_bytes),
    };

    let mut win_samples = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        let _ = enumerate_windows().context("enumerate_windows benchmark failed")?;
        win_samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }

    let uia = UiaClient::connect().context("UIA connect failed")?;
    let uia_shallow_tree = if let Ok(fg) = active_window() {
        let mut uia_samples = Vec::with_capacity(iterations);
        for _ in 0..iterations {
            let start = Instant::now();
            if uia.shallow_tree(fg.id, 1, 16).is_ok() {
                uia_samples.push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        (!uia_samples.is_empty()).then(|| summarize_latencies(&mut uia_samples))
    } else {
        None
    };

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let bench_dir =
        std::env::temp_dir().join(format!("seadive_bench_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&bench_dir).context("failed to create benchmark temp dir")?;
    let _bench_cleanup = TempDirGuard(bench_dir.clone());

    let scope = FilesystemScope::new(vec![bench_dir.clone()]).context("bench scope failed")?;
    let executor = DesktopExecutor::connect()
        .context("DesktopExecutor connect failed")?
        .with_filesystem_scope(scope);
    let orchestrator = Orchestrator::default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("failed to build benchmark runtime")?;
    let cancel = CancelToken::new();
    let mut dispatch_samples = Vec::with_capacity(iterations);
    for i in 0..iterations {
        let step = ActionStep {
            id: ActionId(i as u64 + 1),
            action: ActionKind::FsList {
                path: bench_dir.clone(),
            },
            timeout_ms: 1000,
            verification: VerificationSpec::None,
        };
        let start = Instant::now();
        let report = rt.block_on(orchestrator.execute_plan(
            TaskId(i as u64 + 1),
            vec![step],
            &executor,
            None,
            &cancel,
        ));
        if report.final_state != TaskState::Completed {
            anyhow::bail!("local dispatch benchmark step failed: {:?}", report.error);
        }
        dispatch_samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }

    let wgc_capture = if include_capture {
        let cap_iters = iterations.clamp(1, 5);
        let mut cap_samples = Vec::with_capacity(cap_iters);
        for _ in 0..cap_iters {
            let start = Instant::now();
            let _ = capture_primary_monitor(Duration::from_secs(3))
                .context("WGC capture benchmark failed")?;
            cap_samples.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        Some(summarize_latencies(&mut cap_samples))
    } else {
        None
    };

    let active = current_process_resources().context("failed to read active process resources")?;
    let active_memory = ResourceMetrics {
        working_set_mb: to_mib(active.working_set_bytes),
        private_mb: to_mib(active.private_bytes),
    };

    Ok(BenchmarkReport {
        idle_memory,
        active_memory,
        idle_cpu_percent,
        window_enumeration: summarize_latencies(&mut win_samples),
        local_action_dispatch: summarize_latencies(&mut dispatch_samples),
        uia_shallow_tree,
        wgc_capture,
    })
}

fn summarize_latencies(samples: &mut [f64]) -> LatencyStats {
    if samples.is_empty() {
        return LatencyStats {
            samples: 0,
            min_ms: 0.0,
            p50_ms: 0.0,
            p95_ms: 0.0,
            p99_ms: 0.0,
            max_ms: 0.0,
            mean_ms: 0.0,
        };
    }
    samples.sort_by(f64::total_cmp);
    let n = samples.len();
    let sum: f64 = samples.iter().sum();
    LatencyStats {
        samples: n,
        min_ms: samples[0],
        p50_ms: percentile(samples, 50.0),
        p95_ms: percentile(samples, 95.0),
        p99_ms: percentile(samples, 99.0),
        max_ms: samples[n - 1],
        mean_ms: sum / (n as f64),
    }
}

fn percentile(sorted: &[f64], pct: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = ((pct / 100.0) * sorted.len() as f64).ceil() as usize;
    let idx = rank.saturating_sub(1).min(sorted.len() - 1);
    sorted[idx]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vision_status_rejects_empty_or_truncated_icon_detect_model()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("seadive-vision-trunc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let icon_dir = dir.join("models").join("icon-detect");
        std::fs::create_dir_all(&icon_dir)?;
        std::fs::write(icon_dir.join("model_int8.onnx"), b"truncated")?;

        let cfg = AppConfig {
            paths: seadive_core::PathsConfig {
                data_dir: Some(dir.clone()),
                ..Default::default()
            },
            ..Default::default()
        };
        let report = build_vision_status_report(&cfg);
        assert!(
            !report.icon_detect_installed,
            "truncated model_int8.onnx must not be reported as installed"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
