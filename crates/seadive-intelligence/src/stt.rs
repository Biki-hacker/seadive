//! On-device CPU-only Moonshine Streaming speech-to-text inference (`medium` & `small` tiers).
//!
//! Includes zero-copy `.ort` memory-mapped loading, 1-based LLC-domain pinning, calibrated
//! time-bounded spinning, dynamic `memory_pattern(false)`, incremental `cross_kv` caching,
//! causal pre-roll-seeded speech AGC, active-window Trie shallow-fusion biasing, margin-triggered
//! local-fork Beam=3 recovery, Moonshine v2 multi-token speculative verification, and
//! checkpoint/rollback speculative finish for overlapping VAD silence hangovers.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Instant;

use ort::environment::{Environment, GlobalThreadPoolOptions};
use ort::ep;
use ort::inputs;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::{Session, SessionInputValue};
use ort::value::{DynValue, Tensor, TensorRef};
use seadive_core::default_config_path;
use seadive_runtime::CancelToken;
use serde::{Deserialize, Serialize};

use crate::error::IntelligenceError;
use crate::stt_bias::{
    DEFAULT_KEYTERM_BIAS, DEFAULT_STEERING_BIAS_TERMS, KEYTERM_MARGIN_GATE, KeytermTrie,
    build_keyterm_trie_with_encoder, collect_bias_phrases,
};
use crate::stt_dsp::{
    SAMPLE_RATE_HZ, SpeechAgc, StreamHpf80Hz, apply_high_pass_80hz, audio_is_silent,
    boost_quiet_speech, detect_ngram_repetition, is_below_speech_floor, slice_rms,
    speech_token_budget,
};

/// Canonical directory name for the Moonshine Medium English streaming model.
pub const MOONSHINE_MEDIUM_MODEL_DIR_NAME: &str = "moonshine-medium-streaming-en";

/// Official CDN directory for quantized Moonshine Medium English streaming `.ort` graphs.
pub const MOONSHINE_MEDIUM_DOWNLOAD_URL: &str =
    "https://download.moonshine.ai/model/medium-streaming-en/quantized_26_11_02";

/// Canonical directory name for the Moonshine Small English streaming model (low-resource tier).
pub const MOONSHINE_SMALL_MODEL_DIR_NAME: &str = "moonshine-small-streaming-en";

/// Official CDN directory for quantized Moonshine Small English streaming `.ort` graphs.
pub const MOONSHINE_SMALL_DOWNLOAD_URL: &str =
    "https://download.moonshine.ai/model/small-streaming-en/quantized_26_11_02";

/// Selectable Moonshine streaming model accuracy/resource tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MoonshineModelTier {
    /// Default accuracy-priority tier (~257 MiB, 6.65% avg WER).
    #[default]
    Medium,
    /// Low-RAM / older-CPU tier (~100–123 MiB, 7.84% avg WER, ~2x faster).
    Small,
}

impl MoonshineModelTier {
    #[must_use]
    pub const fn dir_name(self) -> &'static str {
        match self {
            Self::Medium => MOONSHINE_MEDIUM_MODEL_DIR_NAME,
            Self::Small => MOONSHINE_SMALL_MODEL_DIR_NAME,
        }
    }

    #[must_use]
    pub const fn download_url(self) -> &'static str {
        match self {
            Self::Medium => MOONSHINE_MEDIUM_DOWNLOAD_URL,
            Self::Small => MOONSHINE_SMALL_DOWNLOAD_URL,
        }
    }
}

/// Immutable OS-backed byte buffer (e.g. Win32 `MappedFile`) kept alive behind ORT sessions.
pub type ModelBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// Optional platform loader supplying read-only memory-mapped `.ort` files for zero-copy load.
pub type ModelBytesLoader = Arc<dyn Fn(&Path) -> Option<ModelBytes> + Send + Sync>;

const CHUNK_SIZE: usize = 1280;
const DEFAULT_MAX_SEQ_LEN: usize = 448;
const BEAM_WIDTH: usize = 3;
const BEAM_LENGTH_PENALTY: f32 = 0.6;
const BEAM_TRIGGER_MIN_LP: f32 = -0.55;
const BEAM_TRIGGER_MIN_LP_SLOW_CPU: f32 = -0.85;
const BEAM_TRIGGER_MIN_MARGIN: f32 = 1.2;
const BEAM_RECOVER_MARGIN: f32 = 2.5;
const BEAM_RECOVERY_WINDOW: usize = 10;
const BEAM_RECOVERY_WINDOW_SLOW_CPU: usize = 6;
const SLOW_CPU_MS_PER_TOKEN: f64 = 14.0;
const LOG_SOFTMAX_CUTOFF: f32 = 12.0;
const NON_FRONTEND_COMPONENTS: [&str; 4] = ["encoder", "adapter", "cross_kv", "decoder_kv"];
const SPLIT_FRONTEND_FILES: [&str; 2] = ["frontend.model.ort", "frontend.weights.ort"];
const DOWNLOAD_MODEL_FILES: [&str; 8] = [
    "streaming_config.json",
    "tokenizer.bin",
    "frontend.model.ort",
    "frontend.weights.ort",
    "encoder.ort",
    "adapter.ort",
    "cross_kv.ort",
    "decoder_kv.ort",
];
const BATCH_FRONTEND_CHUNK_SAMPLES: usize = 64_000;
const LONG_UTTERANCE_DRAFT_SAMPLES: usize = 56_000; // 3.5 s @ 16 kHz
const DRAFT_INTERVAL_SAMPLES: usize = 48_000; // 3.0 s between provisional drafts
const SPIN_DURATION_US: &str = "1000";
const SPIN_BACKOFF_MAX: &str = "8";

static ORT_CPU_ENV: Mutex<Option<Environment>> = Mutex::new(None);
static ORT_HW_HINT: OnceLock<OrtHardwareHint> = OnceLock::new();
static MODEL_BYTES_LOADER: OnceLock<ModelBytesLoader> = OnceLock::new();
static MEASURED_DECODER_MS_PER_TOKEN_BITS: AtomicU64 = AtomicU64::new(0);
static MOONSHINE_ENGINE_CACHE: Mutex<Option<(PathBuf, usize, Arc<LocalMoonshineStt>)>> =
    Mutex::new(None);
static STT_DL_SEQ: AtomicU64 = AtomicU64::new(1);

/// Platform hardware topology hint used by ONNX Runtime CPU sessions (1-based Windows affinity IDs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrtHardwareHint {
    pub p_core_threads: usize,
    pub decoder_threads: usize,
    pub intra_op_affinities: Option<String>,
    pub decoder_affinities: Option<String>,
}

/// Registers a read-only zero-copy file mapping callback (e.g. Win32 `MappedFile::open`).
pub fn configure_model_bytes_loader(loader: ModelBytesLoader) {
    let _ = MODEL_BYTES_LOADER.set(loader);
}

/// Registers host LLC-domain thread count and 1-based ORT affinity layout once at startup.
pub fn configure_ort_hardware_hint(p_core_threads: usize, intra_op_affinities: Option<String>) {
    let enc = p_core_threads.clamp(1, 8);
    let dec = enc.min(4);
    let dec_aff = intra_op_affinities
        .as_deref()
        .and_then(|raw| slice_affinities_for_threads(raw, dec));
    configure_ort_hardware_hint_ex(enc, dec, intra_op_affinities, dec_aff);
}

/// Registers split encoder/decoder thread budgets and 1-based ORT affinity strings.
pub fn configure_ort_hardware_hint_ex(
    encoder_threads: usize,
    decoder_threads: usize,
    encoder_affinities: Option<String>,
    decoder_affinities: Option<String>,
) {
    let enc = encoder_threads.clamp(1, 8);
    let dec = decoder_threads.clamp(1, enc);
    let _ = ORT_HW_HINT.set(OrtHardwareHint {
        p_core_threads: enc,
        decoder_threads: dec,
        intra_op_affinities: encoder_affinities,
        decoder_affinities,
    });
}

/// Records the startup-probed decoder latency per token (used to adapt local-fork beam budget).
pub fn set_measured_decoder_ms_per_token(ms_per_token: f64) {
    if ms_per_token.is_finite() && ms_per_token > 0.0 {
        MEASURED_DECODER_MS_PER_TOKEN_BITS.store(ms_per_token.to_bits(), Ordering::Relaxed);
    }
}

/// Returns the startup-probed decoder latency per token, if measured.
#[must_use]
pub fn measured_decoder_ms_per_token() -> Option<f64> {
    let bits = MEASURED_DECODER_MS_PER_TOKEN_BITS.load(Ordering::Relaxed);
    (bits != 0).then(|| f64::from_bits(bits))
}

/// Evicts the cached [`LocalMoonshineStt`] engine to reclaim RAM on idle low-memory devices.
pub fn evict_moonshine_engine_cache() -> bool {
    let Ok(mut guard) = MOONSHINE_ENGINE_CACHE.lock() else {
        return false;
    };
    guard.take().is_some()
}

fn slice_affinities_for_threads(affinities: &str, threads: usize) -> Option<String> {
    if threads <= 1 {
        return None;
    }
    let need = threads - 1;
    let parts: Vec<&str> = affinities
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(need)
        .collect();
    if parts.len() == need {
        Some(parts.join(";"))
    } else {
        None
    }
}

fn incremental_encoder_frames(threads: usize) -> i32 {
    if threads >= 4 { 16 } else { 32 }
}

fn adaptive_beam_params() -> (f32, usize) {
    if measured_decoder_ms_per_token().is_some_and(|ms| ms > SLOW_CPU_MS_PER_TOKEN) {
        (BEAM_TRIGGER_MIN_LP_SLOW_CPU, BEAM_RECOVERY_WINDOW_SLOW_CPU)
    } else {
        (BEAM_TRIGGER_MIN_LP, BEAM_RECOVERY_WINDOW)
    }
}

#[derive(Debug, Default, Clone, Copy)]
struct StageTimersUs {
    frontend_us: u64,
    encoder_us: u64,
    adapter_us: u64,
    cross_kv_us: u64,
    decoder_us: u64,
    tokens_generated: usize,
    beam_triggered: bool,
    speculative_verified_tokens: usize,
}

/// Decoded 16 kHz mono float samples extracted from a RIFF/WAVE PCM16 buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct WavDecodeResult {
    pub samples_f32: Vec<f32>,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub rms: f32,
    pub peak: f32,
    pub duration_ms: u64,
}

/// Performance metrics reported for one local Moonshine CPU transcription call.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LocalTranscriptionStats {
    pub transcript: String,
    pub audio_duration_ms: u64,
    pub inference_ms: u64,
    pub threads_used: usize,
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
    #[serde(default)]
    pub beam_triggered: bool,
    #[serde(default)]
    pub speculative_verified_tokens: usize,
}

/// Returns the default compute-bound CPU thread budget (LLC domain physical P-cores).
#[must_use]
pub fn recommended_cpu_threads() -> usize {
    if let Some(hint) = ORT_HW_HINT.get() {
        return hint.p_core_threads;
    }
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 6))
        .unwrap_or(4)
}

/// Returns the default memory-bandwidth-bound decoder thread budget (`<= 4` threads).
#[must_use]
pub fn recommended_decoder_threads() -> usize {
    if let Some(hint) = ORT_HW_HINT.get() {
        return hint.decoder_threads;
    }
    recommended_cpu_threads().min(4)
}

/// Returns the preferred local storage directory for `moonshine-medium-streaming-en`.
#[must_use]
pub fn default_moonshine_model_dir(data_dir: Option<&Path>) -> PathBuf {
    default_moonshine_model_dir_for_tier(data_dir, MoonshineModelTier::Medium)
}

/// Returns the preferred local storage directory for the requested Moonshine model tier.
#[must_use]
pub fn default_moonshine_model_dir_for_tier(
    data_dir: Option<&Path>,
    tier: MoonshineModelTier,
) -> PathBuf {
    let name = tier.dir_name();
    if let Some(dir) = data_dir {
        return dir.join("models").join(name);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(local)
            .join("Seadive")
            .join("models")
            .join(name);
    }
    if let Some(cfg_path) = default_config_path()
        && let Some(parent) = cfg_path.parent()
    {
        return parent.join("models").join(name);
    }
    PathBuf::from("models").join(name)
}

/// Resolves the active Moonshine model directory (`SEADIVE_MOONSHINE_MODEL_DIR` -> `data_dir` -> default).
#[must_use]
pub fn resolve_moonshine_model_dir(data_dir: Option<&Path>) -> PathBuf {
    let env_dir = std::env::var_os("SEADIVE_MOONSHINE_MODEL_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    resolve_moonshine_model_dir_with_override(data_dir, env_dir.as_deref())
}

/// Resolves the active Moonshine model directory with an explicit environment override path.
#[must_use]
pub fn resolve_moonshine_model_dir_with_override(
    data_dir: Option<&Path>,
    env_override: Option<&Path>,
) -> PathBuf {
    if let Some(override_dir) = env_override.filter(|p| !p.as_os_str().is_empty()) {
        return override_dir.to_path_buf();
    }
    if let Some(dir) = data_dir {
        let candidate = dir.join("models").join(MOONSHINE_MEDIUM_MODEL_DIR_NAME);
        if missing_moonshine_model_files(&candidate).is_empty() {
            return candidate;
        }
    }
    let default_dir = default_moonshine_model_dir(None);
    if missing_moonshine_model_files(&default_dir).is_empty() {
        return default_dir;
    }
    default_moonshine_model_dir(data_dir)
}

fn min_moonshine_file_bytes(filename: &str) -> u64 {
    match filename {
        "streaming_config.json" => 64,
        "tokenizer.bin" | "frontend.model.ort" => 1_024,
        "frontend.weights.ort"
        | "frontend.ort"
        | "frontend.onnx"
        | "adapter.ort"
        | "adapter.onnx"
        | "cross_kv.ort"
        | "cross_kv.onnx" => 100_000,
        "encoder.ort" | "encoder.onnx" | "decoder_kv.ort" | "decoder_kv.onnx" => 1_000_000,
        _ => 1,
    }
}

fn has_split_frontend(model_dir: &Path) -> bool {
    SPLIT_FRONTEND_FILES.iter().all(|name| {
        crate::som::is_valid_model_file(&model_dir.join(name), min_moonshine_file_bytes(name))
    })
}

/// Lists any missing or truncated required model/tokenizer files under a Moonshine Streaming directory.
#[must_use]
pub fn missing_moonshine_model_files(model_dir: &Path) -> Vec<String> {
    let mut missing = Vec::new();
    for file in ["streaming_config.json", "tokenizer.bin"] {
        if !crate::som::is_valid_model_file(&model_dir.join(file), min_moonshine_file_bytes(file)) {
            missing.push(file.to_string());
        }
    }
    let has_legacy_frontend = crate::som::is_valid_model_file(
        &model_dir.join("frontend.ort"),
        min_moonshine_file_bytes("frontend.ort"),
    ) || crate::som::is_valid_model_file(
        &model_dir.join("frontend.onnx"),
        min_moonshine_file_bytes("frontend.onnx"),
    );
    if !has_split_frontend(model_dir) && !has_legacy_frontend {
        for name in SPLIT_FRONTEND_FILES {
            if !crate::som::is_valid_model_file(
                &model_dir.join(name),
                min_moonshine_file_bytes(name),
            ) {
                missing.push(name.to_string());
            }
        }
    }
    for component in NON_FRONTEND_COMPONENTS {
        let ort_name = format!("{component}.ort");
        let onnx_name = format!("{component}.onnx");
        let ort_ok = crate::som::is_valid_model_file(
            &model_dir.join(&ort_name),
            min_moonshine_file_bytes(&ort_name),
        );
        let onnx_ok = crate::som::is_valid_model_file(
            &model_dir.join(&onnx_name),
            min_moonshine_file_bytes(&onnx_name),
        );
        if !ort_ok && !onnx_ok {
            missing.push(ort_name);
        }
    }
    missing
}

/// Decodes a RIFF/WAVE PCM16 buffer (`16000 Hz`, mono or multi-channel downmixed) to normalized `f32`.
pub fn decode_pcm16_wav_to_f32(wav_bytes: &[u8]) -> Result<WavDecodeResult, IntelligenceError> {
    if wav_bytes.len() < 12 || &wav_bytes[0..4] != b"RIFF" || &wav_bytes[8..12] != b"WAVE" {
        return Err(IntelligenceError::ContextError {
            reason: "audio payload is not a valid RIFF/WAVE container".to_string(),
        });
    }

    let mut offset = 12usize;
    let mut audio_format: Option<u16> = None;
    let mut channels: Option<u16> = None;
    let mut sample_rate: Option<u32> = None;
    let mut bits_per_sample: Option<u16> = None;
    let mut data_slice: Option<&[u8]> = None;

    while offset + 8 <= wav_bytes.len() {
        let chunk_id = &wav_bytes[offset..offset + 4];
        let chunk_len = u32::from_le_bytes([
            wav_bytes[offset + 4],
            wav_bytes[offset + 5],
            wav_bytes[offset + 6],
            wav_bytes[offset + 7],
        ]) as usize;
        offset += 8;
        let payload_end = offset
            .checked_add(chunk_len)
            .filter(|&end| end <= wav_bytes.len())
            .ok_or_else(|| IntelligenceError::ContextError {
                reason: "WAV chunk exceeds buffer length".to_string(),
            })?;
        let payload = &wav_bytes[offset..payload_end];

        if chunk_id == b"fmt " {
            if payload.len() < 16 {
                return Err(IntelligenceError::ContextError {
                    reason: "WAV fmt chunk shorter than 16 bytes".to_string(),
                });
            }
            audio_format = Some(u16::from_le_bytes([payload[0], payload[1]]));
            channels = Some(u16::from_le_bytes([payload[2], payload[3]]));
            sample_rate = Some(u32::from_le_bytes([
                payload[4], payload[5], payload[6], payload[7],
            ]));
            bits_per_sample = Some(u16::from_le_bytes([payload[14], payload[15]]));
        } else if chunk_id == b"data" {
            data_slice = Some(payload);
        }

        let padded_len = chunk_len + (chunk_len & 1);
        offset = offset.saturating_add(padded_len);
    }

    let fmt = audio_format.ok_or_else(|| IntelligenceError::ContextError {
        reason: "WAV missing fmt chunk".to_string(),
    })?;
    let ch = channels.unwrap_or(0);
    let rate = sample_rate.unwrap_or(0);
    let bits = bits_per_sample.unwrap_or(0);
    let raw_pcm = data_slice.ok_or_else(|| IntelligenceError::ContextError {
        reason: "WAV missing data chunk".to_string(),
    })?;

    if fmt != 1 || bits != 16 {
        return Err(IntelligenceError::ContextError {
            reason: format!(
                "expected uncompressed PCM16 WAV (format=1, bits=16), got format={fmt}, bits={bits}"
            ),
        });
    }
    if ch == 0 {
        return Err(IntelligenceError::ContextError {
            reason: "WAV channel count must be >= 1".to_string(),
        });
    }
    if rate != SAMPLE_RATE_HZ {
        return Err(IntelligenceError::ContextError {
            reason: format!("expected {SAMPLE_RATE_HZ} Hz PCM16 WAV for Moonshine, got {rate} Hz"),
        });
    }

    let frame_bytes = usize::from(ch) * 2;
    let frame_count = raw_pcm.len() / frame_bytes;
    let mut samples_f32 = Vec::with_capacity(frame_count);
    let mut sum_sq = 0.0f64;
    let mut peak = 0.0f32;
    let ch_f32 = f32::from(ch);

    for frame in raw_pcm.chunks_exact(frame_bytes) {
        let mut acc = 0.0f32;
        for sample_bytes in frame.chunks_exact(2) {
            let sample = i16::from_le_bytes([sample_bytes[0], sample_bytes[1]]);
            acc += f32::from(sample) / 32_768.0;
        }
        let mono = (acc / ch_f32).clamp(-1.0, 1.0);
        peak = peak.max(mono.abs());
        sum_sq += f64::from(mono) * f64::from(mono);
        samples_f32.push(mono);
    }

    let rms = if samples_f32.is_empty() {
        0.0
    } else {
        (sum_sq / samples_f32.len() as f64).sqrt() as f32
    };
    let duration_ms = ((samples_f32.len() as u64) * 1000) / u64::from(rate);

    Ok(WavDecodeResult {
        samples_f32,
        sample_rate_hz: rate,
        channels: ch,
        rms,
        peak,
        duration_ms,
    })
}

/// Downloads `moonshine-medium-streaming-en` (`quantized_26_11_02`) into `dest_dir`.
pub async fn download_moonshine_medium_model(
    dest_dir: &Path,
    cancel: &CancelToken,
) -> Result<PathBuf, IntelligenceError> {
    download_moonshine_model_for_tier(dest_dir, MoonshineModelTier::Medium, cancel).await
}

/// Downloads the selected Moonshine streaming model tier atomically into `dest_dir`.
pub async fn download_moonshine_model_for_tier(
    dest_dir: &Path,
    tier: MoonshineModelTier,
    cancel: &CancelToken,
) -> Result<PathBuf, IntelligenceError> {
    if cancel.is_cancelled() {
        return Err(IntelligenceError::Cancelled);
    }
    if missing_moonshine_model_files(dest_dir).is_empty() && has_split_frontend(dest_dir) {
        return Ok(dest_dir.to_path_buf());
    }

    let parent = dest_dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|err| IntelligenceError::ProviderUnavailable {
        detail: format!(
            "failed to create model parent directory `{}`: {err}",
            parent.display()
        ),
    })?;

    let stamp = format!(
        "{}-{}",
        std::process::id(),
        STT_DL_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let stage_dir = parent.join(format!("moonshine-{}-stage-{stamp}", tier.dir_name()));
    if stage_dir.exists() {
        let _ = fs::remove_dir_all(&stage_dir);
    }
    fs::create_dir_all(&stage_dir).map_err(|err| IntelligenceError::ProviderUnavailable {
        detail: format!(
            "failed to create staging directory `{}`: {err}",
            stage_dir.display()
        ),
    })?;
    struct StageCleanup {
        stage: PathBuf,
    }
    impl Drop for StageCleanup {
        fn drop(&mut self) {
            if self.stage.exists() {
                let _ = fs::remove_dir_all(&self.stage);
            }
        }
    }
    let _cleanup = StageCleanup {
        stage: stage_dir.clone(),
    };

    let base_url = tier.download_url();
    for filename in DOWNLOAD_MODEL_FILES {
        if cancel.is_cancelled() {
            return Err(IntelligenceError::Cancelled);
        }
        let url = format!("{base_url}/{filename}");
        let part_path = stage_dir.join(format!("{filename}.part"));
        let target_path = stage_dir.join(filename);
        let _ = crate::som::download_file_verified(
            &url,
            &part_path,
            min_moonshine_file_bytes(filename),
            filename,
            cancel,
        )
        .await?;
        crate::som::rename_with_retry(&part_path, &target_path).map_err(|err| {
            IntelligenceError::ProviderUnavailable {
                detail: format!(
                    "failed finalizing staged asset `{}`: {err}",
                    target_path.display()
                ),
            }
        })?;
    }

    let missing = missing_moonshine_model_files(&stage_dir);
    if !missing.is_empty() {
        return Err(IntelligenceError::ProviderUnavailable {
            detail: format!(
                "downloaded Moonshine model missing or incomplete files: {}",
                missing.join(", ")
            ),
        });
    }
    StreamingConfig::load(&stage_dir)?;
    BinTokenizer::load(&stage_dir)?;

    let backup_dir = dest_dir.exists().then(|| {
        let bak = parent.join(format!("moonshine-{}-bak-{stamp}", tier.dir_name()));
        let _ = fs::remove_dir_all(&bak);
        bak
    });
    if let Some(ref bak) = backup_dir {
        crate::som::rename_with_retry(dest_dir, bak).map_err(|err| {
            IntelligenceError::ProviderUnavailable {
                detail: format!(
                    "failed backing up existing Moonshine model `{}`: {err}",
                    dest_dir.display()
                ),
            }
        })?;
    }
    if let Err(err) = crate::som::rename_with_retry(&stage_dir, dest_dir) {
        if let Some(ref bak) = backup_dir {
            let _ = crate::som::rename_with_retry(bak, dest_dir);
        }
        return Err(IntelligenceError::ProviderUnavailable {
            detail: format!(
                "failed moving staged Moonshine model to `{}`: {err}",
                dest_dir.display()
            ),
        });
    }
    if let Some(bak) = backup_dir {
        let _ = fs::remove_dir_all(&bak);
    }
    Ok(dest_dir.to_path_buf())
}

#[derive(Debug, Clone)]
struct StreamingConfig {
    encoder_dim: usize,
    decoder_dim: usize,
    depth: usize,
    nheads: usize,
    head_dim: usize,
    vocab_size: usize,
    bos_id: i64,
    eos_id: i64,
    total_lookahead: usize,
    d_model_frontend: usize,
    c1: usize,
    max_seq_len: usize,
}

impl StreamingConfig {
    fn load(model_dir: &Path) -> Result<Self, IntelligenceError> {
        let config_path = model_dir.join("streaming_config.json");
        let contents = fs::read_to_string(&config_path).map_err(|err| {
            IntelligenceError::ProviderUnavailable {
                detail: format!(
                    "failed reading Moonshine config `{}`: {err}",
                    config_path.display()
                ),
            }
        })?;
        let json: serde_json::Value = serde_json::from_str(&contents).map_err(|err| {
            IntelligenceError::ProviderUnavailable {
                detail: format!("invalid `streaming_config.json`: {err}"),
            }
        })?;

        let get_usize = |key: &str| -> usize {
            json.get(key)
                .and_then(serde_json::Value::as_i64)
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(0)
        };
        let get_i64 = |key: &str| -> i64 {
            json.get(key)
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0)
        };

        let max_seq_len = {
            let raw = get_usize("max_seq_len");
            if raw > 0 { raw } else { DEFAULT_MAX_SEQ_LEN }
        };

        let cfg = Self {
            encoder_dim: get_usize("encoder_dim"),
            decoder_dim: get_usize("decoder_dim"),
            depth: get_usize("depth"),
            nheads: get_usize("nheads"),
            head_dim: get_usize("head_dim"),
            vocab_size: get_usize("vocab_size"),
            bos_id: get_i64("bos_id"),
            eos_id: get_i64("eos_id"),
            total_lookahead: get_usize("total_lookahead"),
            d_model_frontend: get_usize("d_model_frontend"),
            c1: get_usize("c1"),
            max_seq_len,
        };

        if cfg.depth == 0
            || cfg.encoder_dim == 0
            || cfg.decoder_dim == 0
            || cfg.vocab_size == 0
            || cfg.nheads == 0
            || cfg.head_dim == 0
            || cfg.d_model_frontend == 0
            || cfg.c1 == 0
        {
            return Err(IntelligenceError::ProviderUnavailable {
                detail:
                    "invalid Moonshine `streaming_config.json`: required dimensions must be > 0"
                        .to_string(),
            });
        }
        Ok(cfg)
    }
}

struct BinTokenizer {
    tokens_to_bytes: Vec<Vec<u8>>,
    by_first_byte: HashMap<u8, Vec<(Vec<u8>, i64)>>,
}

impl BinTokenizer {
    fn load(model_dir: &Path) -> Result<Self, IntelligenceError> {
        let tokenizer_path = model_dir.join("tokenizer.bin");
        let mut file =
            File::open(&tokenizer_path).map_err(|err| IntelligenceError::ProviderUnavailable {
                detail: format!("failed opening `{}`: {err}", tokenizer_path.display()),
            })?;
        let mut data = Vec::new();
        file.read_to_end(&mut data)
            .map_err(|err| IntelligenceError::ProviderUnavailable {
                detail: format!("failed reading `tokenizer.bin`: {err}"),
            })?;

        let mut tokens_to_bytes = Vec::new();
        let mut by_first_byte: HashMap<u8, Vec<(Vec<u8>, i64)>> = HashMap::new();
        let mut offset = 0usize;
        while offset < data.len() {
            let first_byte = data[offset];
            offset += 1;
            if first_byte == 0 {
                tokens_to_bytes.push(Vec::new());
                continue;
            }
            let byte_count = if first_byte < 128 {
                usize::from(first_byte)
            } else {
                if offset >= data.len() {
                    return Err(IntelligenceError::ProviderUnavailable {
                        detail: "truncated multi-byte length in `tokenizer.bin`".to_string(),
                    });
                }
                let second_byte = data[offset];
                offset += 1;
                (usize::from(second_byte) * 128) + usize::from(first_byte) - 128
            };
            if offset + byte_count > data.len() {
                return Err(IntelligenceError::ProviderUnavailable {
                    detail: "truncated token bytes in `tokenizer.bin`".to_string(),
                });
            }
            let piece = data[offset..offset + byte_count].to_vec();
            let tok_id = tokens_to_bytes.len() as i64;
            let is_special = piece.len() > 2 && piece[0] == b'<' && piece[piece.len() - 1] == b'>';
            if !piece.is_empty() && !is_special {
                by_first_byte
                    .entry(piece[0])
                    .or_default()
                    .push((piece.clone(), tok_id));
            }
            tokens_to_bytes.push(piece);
            offset += byte_count;
        }

        if tokens_to_bytes.is_empty() {
            return Err(IntelligenceError::ProviderUnavailable {
                detail: "no tokens decoded from `tokenizer.bin`".to_string(),
            });
        }
        for bucket in by_first_byte.values_mut() {
            bucket.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
        }
        Ok(Self {
            tokens_to_bytes,
            by_first_byte,
        })
    }

    fn encode_phrase(&self, text: &str) -> Vec<i64> {
        let normalized = text.replace(' ', "\u{2581}");
        let bytes = normalized.as_bytes();
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos < bytes.len() {
            let mut matched = None;
            if let Some(bucket) = self.by_first_byte.get(&bytes[pos]) {
                for (piece, tok_id) in bucket {
                    if bytes[pos..].starts_with(piece) {
                        matched = Some((piece.len(), *tok_id));
                        break;
                    }
                }
            }
            if let Some((len, tok_id)) = matched {
                out.push(tok_id);
                pos += len;
            } else {
                // Skip unmatched byte cleanly without stalling.
                pos += 1;
            }
        }
        out
    }

    fn decode(&self, tokens: &[i64]) -> String {
        let mut bytes_out = Vec::new();
        for &tok in tokens {
            let Ok(idx) = usize::try_from(tok) else {
                continue;
            };
            let Some(piece) = self.tokens_to_bytes.get(idx) else {
                continue;
            };
            if piece.is_empty()
                || (piece.len() > 2 && piece[0] == b'<' && piece[piece.len() - 1] == b'>')
            {
                continue;
            }
            bytes_out.extend_from_slice(piece);
        }
        String::from_utf8_lossy(&bytes_out)
            .replace('\u{2581}', " ")
            .trim()
            .to_string()
    }
}

struct StreamingState {
    sample_buffer: Vec<f32>,
    sample_len: i64,
    conv1_buffer: Vec<f32>,
    conv2_buffer: Vec<f32>,
    frame_count: i64,
    accumulated_features: Vec<f32>,
    accumulated_feature_count: i32,
    encoder_frames_emitted: i32,
    adapter_pos_offset: i64,
    memory: Vec<f32>,
    memory_len: i32,
    // Incremental cross-KV chunks produced alongside each adapter emission.
    cross_k_chunks: Vec<(usize, Vec<f32>)>,
    cross_v_chunks: Vec<(usize, Vec<f32>)>,
    cross_frames_total: i32,
    // Reusable scratch buffers for assembling multi-chunk cross K/V.
    cross_k_assembled: Vec<f32>,
    cross_v_assembled: Vec<f32>,
    // Cached provisional draft tokens for Moonshine v2 speculative verification on long speech.
    draft_tokens: Vec<i64>,
    draft_memory_len: i32,
    last_draft_samples: usize,
}

impl StreamingState {
    fn new(cfg: &StreamingConfig) -> Self {
        Self {
            sample_buffer: vec![0.0; 79],
            sample_len: 0,
            conv1_buffer: vec![0.0; cfg.d_model_frontend * 4],
            conv2_buffer: vec![0.0; cfg.c1 * 4],
            frame_count: 0,
            accumulated_features: Vec::new(),
            accumulated_feature_count: 0,
            encoder_frames_emitted: 0,
            adapter_pos_offset: 0,
            memory: Vec::new(),
            memory_len: 0,
            cross_k_chunks: Vec::new(),
            cross_v_chunks: Vec::new(),
            cross_frames_total: 0,
            cross_k_assembled: Vec::new(),
            cross_v_assembled: Vec::new(),
            draft_tokens: Vec::new(),
            draft_memory_len: 0,
            last_draft_samples: 0,
        }
    }

    fn reset(&mut self, cfg: &StreamingConfig) {
        self.sample_buffer.fill(0.0);
        self.sample_len = 0;
        let conv1_len = cfg.d_model_frontend * 4;
        if self.conv1_buffer.len() != conv1_len {
            self.conv1_buffer.resize(conv1_len, 0.0);
        }
        self.conv1_buffer.fill(0.0);
        let conv2_len = cfg.c1 * 4;
        if self.conv2_buffer.len() != conv2_len {
            self.conv2_buffer.resize(conv2_len, 0.0);
        }
        self.conv2_buffer.fill(0.0);
        self.frame_count = 0;
        self.accumulated_features.clear();
        self.accumulated_feature_count = 0;
        self.encoder_frames_emitted = 0;
        self.adapter_pos_offset = 0;
        self.memory.clear();
        self.memory_len = 0;
        self.cross_k_chunks.clear();
        self.cross_v_chunks.clear();
        self.cross_frames_total = 0;
        self.draft_tokens.clear();
        self.draft_memory_len = 0;
        self.last_draft_samples = 0;
    }
}

/// Lightweight snapshot enabling clean rollback if a speculative finish is cancelled by resumed speech.
struct SpeculativeCheckpoint {
    pending: Vec<f32>,
    total_samples: usize,
    speech_only_samples: usize,
    sum_sq: f64,
    max_abs: f32,
    agc: SpeechAgc,
    sample_buffer: Vec<f32>,
    sample_len: i64,
    conv1_buffer: Vec<f32>,
    conv2_buffer: Vec<f32>,
    frame_count: i64,
    accumulated_features_len: usize,
    accumulated_feature_count: i32,
    encoder_frames_emitted: i32,
    adapter_pos_offset: i64,
    memory_len_elems: usize,
    memory_len: i32,
    cross_chunks_len: usize,
    cross_frames_total: i32,
    draft_tokens: Vec<i64>,
    draft_memory_len: i32,
    last_draft_samples: usize,
    timers: StageTimersUs,
}

pub(crate) fn ort_cpu_environment() -> Result<Environment, IntelligenceError> {
    ort_cpu_environment_with_threads(recommended_cpu_threads())
}

fn ort_cpu_environment_with_threads(threads: usize) -> Result<Environment, IntelligenceError> {
    let mut guard = ORT_CPU_ENV
        .lock()
        .map_err(|_| IntelligenceError::ProviderUnavailable {
            detail: "ONNX Runtime environment mutex poisoned".to_string(),
        })?;
    if let Some(env) = guard.as_ref() {
        return Ok(env.clone());
    }
    let pool_threads = threads.clamp(1, 8);
    let enable_spin = pool_threads >= 2;
    tracing::debug!(
        pool_threads,
        enable_spin,
        "initializing ORT CPU global environment (DAZ/FTZ enabled, 1-based affinity)"
    );
    let build_env = |with_affinity: bool| -> Result<Environment, IntelligenceError> {
        let mut tp = GlobalThreadPoolOptions::default()
            .with_intra_threads(pool_threads)
            .and_then(|o| o.with_inter_threads(1))
            .and_then(|o| o.with_spin_control(enable_spin))
            .and_then(GlobalThreadPoolOptions::with_flush_to_zero)
            .map_err(|err| IntelligenceError::ProviderUnavailable {
                detail: format!("failed configuring ONNX Runtime global thread pool: {err}"),
            })?;

        if with_affinity
            && let Some(hint) = ORT_HW_HINT.get()
            && let Some(raw_aff) = hint.intra_op_affinities.as_deref()
            && let Some(sliced) = slice_affinities_for_threads(raw_aff, pool_threads)
        {
            tp = tp.with_intra_affinity(sliced).map_err(|err| {
                IntelligenceError::ProviderUnavailable {
                    detail: format!("failed setting ORT global 1-based LLC affinity: {err}"),
                }
            })?;
        }

        ort::init()
            .with_name("seadive-cpu-ort")
            .with_telemetry(false)
            .with_global_thread_pool(tp)
            .with_execution_providers([ep::CPU::default().with_arena_allocator(true).build()])
            .build()
            .map_err(|err| IntelligenceError::ProviderUnavailable {
                detail: format!("failed initializing ONNX Runtime CPU environment: {err}"),
            })
    };

    let env = match build_env(true) {
        Ok(env) => env,
        Err(first_err) => {
            tracing::warn!(
                error = %first_err,
                "ORT 1-based affinity init failed; retrying without explicit core affinity"
            );
            build_env(false)?
        }
    };
    *guard = Some(env.clone());
    tracing::debug!("ORT CPU environment ready");
    Ok(env)
}

fn configure_common_session_builder(
    env: &Environment,
    is_ort_format: bool,
    threads: usize,
    memory_pattern: bool,
    independent_affinities: Option<&str>,
) -> Result<ort::session::builder::SessionBuilder, IntelligenceError> {
    let opt_level = if is_ort_format {
        // `.ort` FlatBuffers shipped by Moonshine are already pre-optimized; Level1 slashes boot time
        // and actually ran faster per-token than Level3 in Core Ultra 7 255H benchmarks.
        GraphOptimizationLevel::Level1
    } else {
        GraphOptimizationLevel::Level3
    };
    let mut builder = Session::builder(env)
        .map_err(ort_err("create session builder"))?
        .with_optimization_level(opt_level)
        .map_err(ort_err("configure optimization level"))?
        .with_parallel_execution(false)
        .map_err(ort_err("configure sequential execution"))?
        .with_memory_pattern(memory_pattern)
        .map_err(ort_err("configure memory pattern"))?
        .with_prepacking(true)
        .map_err(ort_err("configure weight prepacking"))?
        .with_inter_op_spinning(false)
        .map_err(ort_err("configure inter-op spinning"))?
        .with_config_entry("session.set_denormal_as_zero", "1")
        .map_err(ort_err("enable denormal as zero"))?
        .with_config_entry("session.prepack.enable_parallel", "1")
        .map_err(ort_err("configure parallel prepack"))?;

    if !is_ort_format {
        builder = builder
            .with_cast_chain_elimination()
            .map_err(ort_err("configure cast chain elimination"))?
            .with_qdq_cleanup()
            .map_err(ort_err("configure qdq cleanup"))?;
    }

    if threads == 1 {
        builder = builder
            .with_independent_thread_pool()
            .map_err(ort_err("configure independent thread pool"))?
            .with_intra_threads(1)
            .map_err(ort_err("configure single intra thread"))?
            .with_intra_op_spinning(false)
            .map_err(ort_err("disable single-thread spinning"))?;
    } else if let Some(aff_opt) = independent_affinities.filter(|s| !s.is_empty()) {
        // Dedicated smaller LLC-local pool (e.g. 4-thread memory-bandwidth-bound decoder_kv).
        builder = builder
            .with_independent_thread_pool()
            .map_err(ort_err("configure independent decoder pool"))?
            .with_intra_threads(threads)
            .map_err(ort_err("configure decoder intra threads"))?
            .with_intra_op_spinning(true)
            .map_err(ort_err("enable decoder calibrated spinning"))?
            .with_config_entry("session.intra_op.allow_spinning", "1")
            .map_err(ort_err("decoder allow_spinning"))?
            .with_config_entry("session.intra_op.spin_duration_us", SPIN_DURATION_US)
            .map_err(ort_err("decoder spin_duration_us"))?
            .with_config_entry("session.intra_op.spin_backoff_max", SPIN_BACKOFF_MAX)
            .map_err(ort_err("decoder spin_backoff_max"))?
            .with_config_entry("session.intra_op_thread_affinities", aff_opt)
            .map_err(ort_err("decoder intra_op_thread_affinities"))?;
    } else {
        // Shared global thread pool across all architectures (x86_64 AND aarch64) with
        // ORT's native time-bounded exponential-backoff spinning.
        builder = builder
            .with_intra_op_spinning(true)
            .map_err(ort_err("configure intra-op spinning"))?
            .with_config_entry("session.intra_op.allow_spinning", "1")
            .map_err(ort_err("allow_spinning"))?
            .with_config_entry("session.intra_op.spin_duration_us", SPIN_DURATION_US)
            .map_err(ort_err("spin_duration_us"))?
            .with_config_entry("session.intra_op.spin_backoff_max", SPIN_BACKOFF_MAX)
            .map_err(ort_err("spin_backoff_max"))?;
    }

    builder
        .with_execution_providers([ep::CPU::default().with_arena_allocator(true).build()])
        .map_err(ort_err("configure CPU execution provider"))
}

pub(crate) fn load_cpu_session_file(
    env: &Environment,
    graph_path: &Path,
    threads: usize,
) -> Result<Session, IntelligenceError> {
    load_cpu_session_file_mode(env, graph_path, threads, false)
}

pub(crate) fn load_cpu_session_file_mode(
    env: &Environment,
    graph_path: &Path,
    threads: usize,
    memory_pattern: bool,
) -> Result<Session, IntelligenceError> {
    let is_ort = graph_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ort"));
    configure_common_session_builder(env, is_ort, threads.max(1), memory_pattern, None)?
        .commit_from_file(graph_path)
        .map_err(|err| IntelligenceError::ProviderUnavailable {
            detail: format!("failed loading `{}` on CPU: {err}", graph_path.display()),
        })
}

fn load_cpu_session_zero_copy(
    env: &Environment,
    graph_path: &Path,
    threads: usize,
    memory_pattern: bool,
    independent_affinities: Option<&str>,
) -> Result<(Session, Option<ModelBytes>), IntelligenceError> {
    let is_ort = graph_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ort"));

    // Use OS memory-mapped `.ort` bytes directly when a safe platform loader is registered.
    // Eliminates reading & duplicating ~257 MiB of FlatBuffer weights during startup.
    if is_ort
        && let Some(loader) = MODEL_BYTES_LOADER.get()
        && let Some(mapped) = loader(graph_path)
    {
        let bytes = mapped.as_ref().as_ref();
        let build_mapped = |aff: Option<&str>| -> Result<Session, IntelligenceError> {
            configure_common_session_builder(env, true, threads.max(1), memory_pattern, aff)?
                .with_config_entry("session.use_ort_model_bytes_directly", "1")
                .map_err(ort_err("use_ort_model_bytes_directly"))?
                .with_config_entry("session.use_ort_model_bytes_for_initializers", "1")
                .map_err(ort_err("use_ort_model_bytes_for_initializers"))?
                .commit_from_memory(bytes)
                .map_err(|err| IntelligenceError::ProviderUnavailable {
                    detail: format!(
                        "failed zero-copy loading `{}` on CPU: {err}",
                        graph_path.display()
                    ),
                })
        };
        let sess_res = match build_mapped(independent_affinities) {
            Ok(s) => Ok(s),
            Err(err) if independent_affinities.is_some() => {
                tracing::warn!(
                    error = %err,
                    "independent decoder pool affinity failed; retrying on global pool"
                );
                build_mapped(None)
            }
            Err(err) => Err(err),
        };
        if let Ok(session) = sess_res {
            return Ok((session, Some(mapped)));
        }
    }

    let build_file = |aff: Option<&str>| -> Result<Session, IntelligenceError> {
        configure_common_session_builder(env, is_ort, threads.max(1), memory_pattern, aff)?
            .commit_from_file(graph_path)
            .map_err(|err| IntelligenceError::ProviderUnavailable {
                detail: format!("failed loading `{}` on CPU: {err}", graph_path.display()),
            })
    };
    let session = match build_file(independent_affinities) {
        Ok(s) => s,
        Err(err) if independent_affinities.is_some() => {
            tracing::warn!(
                error = %err,
                "independent decoder pool affinity failed; retrying on global pool"
            );
            build_file(None)?
        }
        Err(err) => return Err(err),
    };
    Ok((session, None))
}

fn load_cpu_session(
    env: &Environment,
    model_dir: &Path,
    component: &str,
    threads: usize,
    memory_pattern: bool,
    independent_affinities: Option<&str>,
) -> Result<(Session, Option<ModelBytes>), IntelligenceError> {
    let ort_path = model_dir.join(format!("{component}.ort"));
    let onnx_path = model_dir.join(format!("{component}.onnx"));
    let graph_path = if ort_path.is_file() {
        ort_path
    } else if onnx_path.is_file() {
        onnx_path
    } else {
        return Err(IntelligenceError::ProviderUnavailable {
            detail: format!("missing Moonshine graph `{component}.ort` / `{component}.onnx`"),
        });
    };

    load_cpu_session_zero_copy(
        env,
        &graph_path,
        threads,
        memory_pattern,
        independent_affinities,
    )
}

pub(crate) fn ort_err<T>(stage: &'static str) -> impl FnOnce(ort::Error<T>) -> IntelligenceError {
    move |err| IntelligenceError::ProviderUnavailable {
        detail: format!("ONNX Runtime failure at {stage}: {err}"),
    }
}

struct FrontendSplitWeight {
    name: String,
    shape: Vec<usize>,
    data: Vec<f32>,
}

fn load_frontend_with_weights(
    env: &Environment,
    model_dir: &Path,
    threads: usize,
) -> Result<(Session, Vec<FrontendSplitWeight>, Option<ModelBytes>), IntelligenceError> {
    if has_split_frontend(model_dir) {
        let model_path = model_dir.join(SPLIT_FRONTEND_FILES[0]);
        let weights_path = model_dir.join(SPLIT_FRONTEND_FILES[1]);
        // Fixed-shape 1280-sample streaming frontend keeps `memory_pattern(true)`.
        let (frontend, backing) =
            load_cpu_session_zero_copy(env, &model_path, threads, true, None)?;
        let (mut weights_session, _w_backing) =
            load_cpu_session_zero_copy(env, &weights_path, 1, false, None)?;
        let output_names: Vec<String> = weights_session
            .outputs()
            .iter()
            .map(|o| o.name().to_string())
            .collect();
        if output_names.is_empty() {
            return Err(IntelligenceError::ProviderUnavailable {
                detail: "Moonshine `frontend.weights.ort` produced no outputs".to_string(),
            });
        }
        let outputs = weights_session
            .run(Vec::<(Cow<'_, str>, SessionInputValue<'_>)>::new())
            .map_err(ort_err("frontend.weights.run"))?;
        let mut weights = Vec::with_capacity(output_names.len());
        for name in output_names {
            let arr = extract_f32(&outputs, &name)?;
            let slice = arr
                .as_slice()
                .ok_or_else(|| IntelligenceError::InvalidModelResponse {
                    reason: format!("frontend split weight `{name}` is not contiguous"),
                })?;
            weights.push(FrontendSplitWeight {
                name,
                shape: arr.shape().to_vec(),
                data: slice.to_vec(),
            });
        }
        Ok((frontend, weights, backing))
    } else {
        let (frontend, backing) =
            load_cpu_session(env, model_dir, "frontend", threads, true, None)?;
        Ok((frontend, Vec::new(), backing))
    }
}

/// Holds loaded Moonshine ORT sessions.
///
/// Field drop order invariant: `_model_backings` MUST remain the LAST field so Rust drops every
/// `Session` referencing mapped `.ort` bytes strictly before unmapping `_model_backings`.
struct StreamingEngine {
    frontend: Session,
    frontend_weights: Vec<FrontendSplitWeight>,
    encoder: Session,
    adapter: Session,
    cross_kv: Session,
    decoder_kv: Session,
    tokenizer: Arc<BinTokenizer>,
    config: StreamingConfig,
    min_inc_encoder_frames: i32,
    keyterm_trie: Arc<RwLock<KeytermTrie>>,
    bias_buf: Vec<i64>,
    _model_backings: Vec<ModelBytes>,
}

fn map_err_dyn_missing(name: &str) -> IntelligenceError {
    IntelligenceError::InvalidModelResponse {
        reason: format!("missing ONNX output tensor `{name}`"),
    }
}

impl StreamingEngine {
    fn load(model_dir: &Path, threads: usize) -> Result<Self, IntelligenceError> {
        let missing = missing_moonshine_model_files(model_dir);
        if !missing.is_empty() {
            return Err(IntelligenceError::ProviderUnavailable {
                detail: format!(
                    "Moonshine model incomplete at `{}`; missing: {}",
                    model_dir.display(),
                    missing.join(", ")
                ),
            });
        }
        let config = StreamingConfig::load(model_dir)?;
        let tokenizer = Arc::new(BinTokenizer::load(model_dir)?);
        let encoder_threads = threads.clamp(1, 8);
        let hint_dec = ORT_HW_HINT.get().map(|h| h.decoder_threads);
        let decoder_threads = hint_dec
            .unwrap_or_else(|| encoder_threads.min(4))
            .min(encoder_threads);
        let decoder_affinities = if decoder_threads < encoder_threads && decoder_threads >= 2 {
            ORT_HW_HINT.get().and_then(|h| {
                h.decoder_affinities.clone().or_else(|| {
                    h.intra_op_affinities
                        .as_deref()
                        .and_then(|raw| slice_affinities_for_threads(raw, decoder_threads))
                })
            })
        } else {
            None
        };

        let env = ort_cpu_environment_with_threads(encoder_threads)?;
        tracing::debug!(
            encoder_threads,
            decoder_threads,
            ?decoder_affinities,
            dir = %model_dir.display(),
            "loading Moonshine ORT sessions concurrently (zero-copy mmap + Level1 + DAZ=1)"
        );

        let (
            (frontend, frontend_weights, fe_map),
            (encoder, enc_map),
            (adapter, adp_map),
            (cross_kv, ckv_map),
            (decoder_kv, dec_map),
        ) = std::thread::scope(|scope| {
            let h_front =
                scope.spawn(|| load_frontend_with_weights(&env, model_dir, encoder_threads));
            // Dynamic-shape graphs (`encoder`, `adapter`, `cross_kv`, `decoder_kv`) disable
            // `memory_pattern` to eliminate per-step re-planning and BFC arena fragmentation.
            let h_enc = scope.spawn(|| {
                load_cpu_session(&env, model_dir, "encoder", encoder_threads, false, None)
            });
            let h_adp = scope.spawn(|| {
                load_cpu_session(&env, model_dir, "adapter", encoder_threads, false, None)
            });
            let h_ckv = scope.spawn(|| {
                load_cpu_session(&env, model_dir, "cross_kv", encoder_threads, false, None)
            });
            let dec_res = load_cpu_session(
                &env,
                model_dir,
                "decoder_kv",
                decoder_threads,
                false,
                decoder_affinities.as_deref(),
            )?;

            let join_err = |name: &str| IntelligenceError::ProviderUnavailable {
                detail: format!("Moonshine `{name}` loader thread panicked"),
            };
            let frontend = h_front.join().map_err(|_| join_err("frontend"))??;
            let encoder = h_enc.join().map_err(|_| join_err("encoder"))??;
            let adapter = h_adp.join().map_err(|_| join_err("adapter"))??;
            let cross_kv = h_ckv.join().map_err(|_| join_err("cross_kv"))??;
            Ok::<_, IntelligenceError>((frontend, encoder, adapter, cross_kv, dec_res))
        })?;

        let mut backings = Vec::with_capacity(5);
        for m in [fe_map, enc_map, adp_map, ckv_map, dec_map]
            .into_iter()
            .flatten()
        {
            backings.push(m);
        }

        let default_phrases: Vec<String> = DEFAULT_STEERING_BIAS_TERMS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let default_trie =
            build_keyterm_trie_with_encoder(&default_phrases, DEFAULT_KEYTERM_BIAS, |p| {
                tokenizer.encode_phrase(p)
            });

        Ok(Self {
            frontend,
            frontend_weights,
            encoder,
            adapter,
            cross_kv,
            decoder_kv,
            tokenizer,
            config,
            min_inc_encoder_frames: incremental_encoder_frames(encoder_threads),
            keyterm_trie: Arc::new(RwLock::new(default_trie)),
            bias_buf: Vec::with_capacity(32),
            _model_backings: backings,
        })
    }

    fn process_audio_chunk(
        &mut self,
        state: &mut StreamingState,
        audio_chunk: &[f32],
        timers: &mut StageTimersUs,
    ) -> Result<(), IntelligenceError> {
        if audio_chunk.is_empty() {
            return Ok(());
        }

        let sl = state.sample_len.max(0) as usize;
        let frame_len = state.sample_buffer.len() + 1;
        if sl + audio_chunk.len() < frame_len {
            state.sample_buffer[sl..sl + audio_chunk.len()].copy_from_slice(audio_chunk);
            state.sample_len = (sl + audio_chunk.len()) as i64;
            return Ok(());
        }

        let t0 = Instant::now();
        let sample_len_arr = [state.sample_len];
        let frame_count_arr = [state.frame_count];

        let mut run_inputs: Vec<(Cow<'_, str>, SessionInputValue<'_>)> =
            Vec::with_capacity(6 + self.frontend_weights.len());
        run_inputs.push((
            Cow::Borrowed("audio_chunk"),
            TensorRef::from_array_view(([1usize, audio_chunk.len()], audio_chunk))
                .map_err(ort_err("audio_chunk"))?
                .into(),
        ));
        run_inputs.push((
            Cow::Borrowed("sample_buffer"),
            TensorRef::from_array_view(([1usize, 79], state.sample_buffer.as_slice()))
                .map_err(ort_err("sample_buffer"))?
                .into(),
        ));
        run_inputs.push((
            Cow::Borrowed("sample_len"),
            TensorRef::from_array_view(([1usize], &sample_len_arr[..]))
                .map_err(ort_err("sample_len"))?
                .into(),
        ));
        run_inputs.push((
            Cow::Borrowed("conv1_buffer"),
            TensorRef::from_array_view((
                [1usize, self.config.d_model_frontend, 4],
                state.conv1_buffer.as_slice(),
            ))
            .map_err(ort_err("conv1_buffer"))?
            .into(),
        ));
        run_inputs.push((
            Cow::Borrowed("conv2_buffer"),
            TensorRef::from_array_view((
                [1usize, self.config.c1, 4],
                state.conv2_buffer.as_slice(),
            ))
            .map_err(ort_err("conv2_buffer"))?
            .into(),
        ));
        run_inputs.push((
            Cow::Borrowed("frame_count"),
            TensorRef::from_array_view(([1usize], &frame_count_arr[..]))
                .map_err(ort_err("frame_count"))?
                .into(),
        ));
        for w in &self.frontend_weights {
            run_inputs.push((
                Cow::Borrowed(w.name.as_str()),
                TensorRef::from_array_view((w.shape.as_slice(), w.data.as_slice()))
                    .map_err(ort_err("frontend_split_weight"))?
                    .into(),
            ));
        }

        let outputs = self
            .frontend
            .run(run_inputs)
            .map_err(ort_err("frontend.run"))?;

        let features = extract_f32(&outputs, "features")?;
        let feat_shape = features.shape();
        if feat_shape.len() >= 3 && feat_shape[1] > 0 {
            if feat_shape[2] != self.config.encoder_dim {
                return Err(IntelligenceError::InvalidModelResponse {
                    reason: format!(
                        "frontend feature dim {} does not match encoder_dim {}",
                        feat_shape[2], self.config.encoder_dim
                    ),
                });
            }
            let num_features = feat_shape[1] as i32;
            let feat_size = feat_shape[1] * feat_shape[2];
            let feat_data = slice_at_least(features.as_slice(), feat_size, "features")?;
            state.accumulated_features.extend_from_slice(feat_data);
            state.accumulated_feature_count += num_features;
        }

        let sample_buffer_out = extract_f32(&outputs, "sample_buffer_out")?;
        let sb_src = slice_at_least(sample_buffer_out.as_slice(), 79, "sample_buffer_out")?;
        state.sample_buffer.copy_from_slice(sb_src);

        let sample_len_out = extract_i64(&outputs, "sample_len_out")?;
        state.sample_len = slice_at_least(sample_len_out.as_slice(), 1, "sample_len_out")?[0];

        let conv1_out = extract_f32(&outputs, "conv1_buffer_out")?;
        let conv1_raw =
            conv1_out
                .as_slice()
                .ok_or_else(|| IntelligenceError::InvalidModelResponse {
                    reason: "tensor `conv1_buffer_out` is not contiguous in memory".to_string(),
                })?;
        update_conv_buffer(
            conv1_raw,
            conv1_out.shape(),
            self.config.d_model_frontend,
            4,
            &mut state.conv1_buffer,
            "conv1_buffer_out",
        )?;

        let conv2_out = extract_f32(&outputs, "conv2_buffer_out")?;
        let conv2_raw =
            conv2_out
                .as_slice()
                .ok_or_else(|| IntelligenceError::InvalidModelResponse {
                    reason: "tensor `conv2_buffer_out` is not contiguous in memory".to_string(),
                })?;
        update_conv_buffer(
            conv2_raw,
            conv2_out.shape(),
            self.config.c1,
            4,
            &mut state.conv2_buffer,
            "conv2_buffer_out",
        )?;

        let frame_count_out = extract_i64(&outputs, "frame_count_out")?;
        state.frame_count = slice_at_least(frame_count_out.as_slice(), 1, "frame_count_out")?[0];
        timers.frontend_us += t0.elapsed().as_micros() as u64;
        Ok(())
    }

    fn encode_window(
        &mut self,
        state: &mut StreamingState,
        is_final: bool,
        force_flush: bool,
        incremental_cross_kv: bool,
        timers: &mut StageTimersUs,
    ) -> Result<(), IntelligenceError> {
        let total_features = state.accumulated_feature_count;
        if total_features == 0 {
            return Ok(());
        }
        let target_end = if is_final {
            total_features
        } else {
            (total_features - self.config.total_lookahead as i32).max(0)
        };
        let new_frames = target_end - state.encoder_frames_emitted;
        if new_frames <= 0
            || (!is_final && !force_flush && new_frames < self.min_inc_encoder_frames)
        {
            return Ok(());
        }

        let left_context_frames = (16 * self.config.depth) as i32;
        let window_start = (state.encoder_frames_emitted - left_context_frames).max(0);
        let window_size = total_features - window_start;

        let start_idx = (window_start as usize) * self.config.encoder_dim;
        let end_idx = start_idx + (window_size as usize) * self.config.encoder_dim;
        let window_features = state
            .accumulated_features
            .get(start_idx..end_idx)
            .ok_or_else(|| IntelligenceError::InvalidModelResponse {
                reason: "accumulated encoder features out of bounds".to_string(),
            })?;

        let t_enc = Instant::now();
        let enc_inputs = inputs![
            "features" => TensorRef::from_array_view(([1usize, window_size as usize, self.config.encoder_dim], window_features)).map_err(ort_err("features"))?,
        ];
        let enc_outputs = self
            .encoder
            .run(enc_inputs)
            .map_err(ort_err("encoder.run"))?;

        let encoded = extract_f32(&enc_outputs, "encoded")?;
        let total_encoded = encoded.shape().get(1).copied().unwrap_or(0);
        let encoded_data =
            encoded
                .as_slice()
                .ok_or_else(|| IntelligenceError::InvalidModelResponse {
                    reason: "encoder output not contiguous".to_string(),
                })?;

        let slice_start = (state.encoder_frames_emitted - window_start) as usize;
        if slice_start + (new_frames as usize) > total_encoded {
            return Err(IntelligenceError::InvalidModelResponse {
                reason: format!(
                    "encoder window misaligned: start={slice_start}, new={new_frames}, total={total_encoded}"
                ),
            });
        }

        let slice_elem_start = slice_start * self.config.encoder_dim;
        let slice_elem_end = slice_elem_start + (new_frames as usize) * self.config.encoder_dim;
        timers.encoder_us += t_enc.elapsed().as_micros() as u64;

        let t_adp = Instant::now();
        let pos_offset_val = [state.adapter_pos_offset];

        let adapter_inputs = inputs![
            "encoded" => TensorRef::from_array_view(([1usize, new_frames as usize, self.config.encoder_dim], &encoded_data[slice_elem_start..slice_elem_end])).map_err(ort_err("encoded"))?,
            "pos_offset" => TensorRef::from_array_view(([1usize], &pos_offset_val[..])).map_err(ort_err("pos_offset"))?,
        ];
        let adapter_outputs = self
            .adapter
            .run(adapter_inputs)
            .map_err(ort_err("adapter.run"))?;

        let memory_out = extract_f32(&adapter_outputs, "memory")?;
        let mem_size = new_frames as usize * self.config.decoder_dim;
        let mem_data = slice_at_least(memory_out.as_slice(), mem_size, "memory")?;
        let mem_start = state.memory.len();
        state.memory.extend_from_slice(mem_data);
        state.memory_len += new_frames;
        state.encoder_frames_emitted = target_end;
        state.adapter_pos_offset += i64::from(new_frames);
        timers.adapter_us += t_adp.elapsed().as_micros() as u64;
        drop(adapter_outputs);
        drop(enc_outputs);

        // Incremental cross_kv projection: cross-attention K/V weights are frame-independent
        // (~0.04% INT8 per-call quant delta), so we project new chunks during speech and run only
        // the small final lookahead tail on `finish()`.
        if incremental_cross_kv {
            let chunk = &state.memory[mem_start..mem_start + mem_size];
            append_cross_kv_chunk(
                &mut self.cross_kv,
                &self.config,
                &mut state.cross_k_chunks,
                &mut state.cross_v_chunks,
                &mut state.cross_frames_total,
                new_frames as usize,
                chunk,
                timers,
            )?;
        }
        Ok(())
    }

    fn assemble_cross_kv(
        &mut self,
        state: &mut StreamingState,
        timers: &mut StageTimersUs,
    ) -> Result<(DynValue, DynValue), IntelligenceError> {
        if state.memory_len <= 0 {
            return Err(IntelligenceError::InvalidModelResponse {
                reason: "empty encoder memory cannot build cross K/V".to_string(),
            });
        }
        // If incremental cache lagged behind (e.g. batch mode), project the missing tail once.
        if state.cross_frames_total < state.memory_len {
            let start_frame = state.cross_frames_total as usize;
            let rem_frames = (state.memory_len - state.cross_frames_total) as usize;
            let elem_start = start_frame * self.config.decoder_dim;
            let elem_end = elem_start + rem_frames * self.config.decoder_dim;
            let tail = state
                .memory
                .get(elem_start..elem_end)
                .ok_or_else(|| IntelligenceError::InvalidModelResponse {
                    reason: "cross_kv tail memory out of bounds".to_string(),
                })?
                .to_vec();
            append_cross_kv_chunk(
                &mut self.cross_kv,
                &self.config,
                &mut state.cross_k_chunks,
                &mut state.cross_v_chunks,
                &mut state.cross_frames_total,
                rem_frames,
                &tail,
                timers,
            )?;
        }

        let total_frames = state.cross_frames_total as usize;
        let shape = [
            self.config.depth,
            1,
            self.config.nheads,
            total_frames,
            self.config.head_dim,
        ];
        // Single-chunk fast path (short utterances & batch calls).
        if state.cross_k_chunks.len() == 1 {
            let k_dyn = Tensor::<f32>::from_array((shape, state.cross_k_chunks[0].1.clone()))
                .map_err(ort_err("k_cross own"))?
                .into_dyn();
            let v_dyn = Tensor::<f32>::from_array((shape, state.cross_v_chunks[0].1.clone()))
                .map_err(ort_err("v_cross own"))?
                .into_dyn();
            return Ok((k_dyn, v_dyn));
        }

        let rows = self.config.depth * self.config.nheads;
        let hd = self.config.head_dim;
        let total_elems = rows * total_frames * hd;
        state.cross_k_assembled.clear();
        state.cross_k_assembled.resize(total_elems, 0.0);
        state.cross_v_assembled.clear();
        state.cross_v_assembled.resize(total_elems, 0.0);

        let mut frame_off = 0usize;
        for ((kf, k_chunk), (_, v_chunk)) in state.cross_k_chunks.iter().zip(&state.cross_v_chunks)
        {
            let chunk_row_elems = kf * hd;
            let dst_row_elems = total_frames * hd;
            let col_off = frame_off * hd;
            for r in 0..rows {
                let s0 = r * chunk_row_elems;
                let d0 = r * dst_row_elems + col_off;
                state.cross_k_assembled[d0..d0 + chunk_row_elems]
                    .copy_from_slice(&k_chunk[s0..s0 + chunk_row_elems]);
                state.cross_v_assembled[d0..d0 + chunk_row_elems]
                    .copy_from_slice(&v_chunk[s0..s0 + chunk_row_elems]);
            }
            frame_off += kf;
        }

        let k_dyn = Tensor::<f32>::from_array((shape, state.cross_k_assembled.clone()))
            .map_err(ort_err("k_cross assembled"))?
            .into_dyn();
        let v_dyn = Tensor::<f32>::from_array((shape, state.cross_v_assembled.clone()))
            .map_err(ort_err("v_cross assembled"))?
            .into_dyn();
        Ok((k_dyn, v_dyn))
    }

    fn empty_self_kv(&self) -> Result<DynValue, IntelligenceError> {
        Ok(Tensor::<f32>::from_array((
            [
                self.config.depth,
                1,
                self.config.nheads,
                0,
                self.config.head_dim,
            ],
            Vec::new(),
        ))
        .map_err(ort_err("init empty k_self/v_self"))?
        .into_dyn())
    }

    fn slice_self_kv(
        &self,
        value: &DynValue,
        keep_len: usize,
    ) -> Result<DynValue, IntelligenceError> {
        let arr = value.try_extract_array::<f32>().map_err(|err| {
            IntelligenceError::InvalidModelResponse {
                reason: format!("failed extracting self KV tensor for slice: {err}"),
            }
        })?;
        let shape = arr.shape();
        if shape.len() != 5 {
            return Err(IntelligenceError::InvalidModelResponse {
                reason: format!("unexpected self KV shape {shape:?}"),
            });
        }
        let seq_len = shape[3];
        let keep = keep_len.min(seq_len);
        let src = arr
            .as_slice()
            .ok_or_else(|| IntelligenceError::InvalidModelResponse {
                reason: "self KV tensor not contiguous".to_string(),
            })?;
        if keep == seq_len {
            return Ok(Tensor::<f32>::from_array((shape.to_vec(), src.to_vec()))
                .map_err(ort_err("clone self KV"))?
                .into_dyn());
        }
        let rows = shape[0] * shape[1] * shape[2];
        let hd = shape[4];
        let mut dst = vec![0.0f32; rows * keep * hd];
        for r in 0..rows {
            let s0 = r * seq_len * hd;
            let d0 = r * keep * hd;
            dst[d0..d0 + keep * hd].copy_from_slice(&src[s0..s0 + keep * hd]);
        }
        Ok(
            Tensor::<f32>::from_array(([shape[0], shape[1], shape[2], keep, hd], dst))
                .map_err(ort_err("slice self KV"))?
                .into_dyn(),
        )
    }

    fn prefill_prefix(
        &mut self,
        prefix_tokens: &[i64],
        k_cross_val: &DynValue,
        v_cross_val: &DynValue,
    ) -> Result<(Vec<f32>, DynValue, DynValue), IntelligenceError> {
        let seq_len = prefix_tokens.len();
        let empty_k = self.empty_self_kv()?;
        let empty_v = self.empty_self_kv()?;
        let run_inputs = inputs![
            "token" => TensorRef::from_array_view(([1usize, seq_len], prefix_tokens)).map_err(ort_err("prefill token"))?,
            "k_self" => &empty_k,
            "v_self" => &empty_v,
            "out_k_cross" => k_cross_val,
            "out_v_cross" => v_cross_val,
        ];
        let mut outputs = self
            .decoder_kv
            .run(run_inputs)
            .map_err(ort_err("decoder_kv.run (prefill)"))?;
        let logits_arr = extract_f32(&outputs, "logits")?;
        let logits = logits_arr
            .as_slice()
            .ok_or_else(|| IntelligenceError::InvalidModelResponse {
                reason: "prefill logits not contiguous".to_string(),
            })?
            .to_vec();
        let k_self = outputs
            .remove("out_k_self")
            .ok_or_else(|| map_err_dyn_missing("out_k_self"))?;
        let v_self = outputs
            .remove("out_v_self")
            .ok_or_else(|| map_err_dyn_missing("out_v_self"))?;
        Ok((logits, k_self, v_self))
    }

    /// Margin-triggered local-fork Beam=3 recovery starting at the first uncertain token `fork_idx`
    /// using a single `[1, fork_idx + 1]` GEMM prefill instead of restarting from BOS.
    #[allow(clippy::too_many_arguments)]
    fn decode_local_fork_beam(
        &mut self,
        greedy_tokens: &[i64],
        fork_idx: usize,
        k_cross_val: &DynValue,
        v_cross_val: &DynValue,
        max_tokens: usize,
        recovery_window: usize,
        spec_cancel: Option<&AtomicBool>,
    ) -> Result<Option<(Vec<i64>, f32)>, IntelligenceError> {
        struct Hyp {
            toks: Vec<i64>,
            score: f32,
            done: bool,
            k_self: DynValue,
            v_self: DynValue,
            last_tok: i64,
        }
        struct Cand {
            parent: usize,
            next_tok: i64,
            score: f32,
            done: bool,
        }

        let prefix_len = fork_idx.min(greedy_tokens.len());
        let mut prefill_seq = Vec::with_capacity(prefix_len + 1);
        prefill_seq.push(self.config.bos_id);
        prefill_seq.extend_from_slice(&greedy_tokens[..prefix_len]);

        let (prefill_logits, init_k, init_v) =
            self.prefill_prefix(&prefill_seq, k_cross_val, v_cross_val)?;
        let vocab = self.config.vocab_size;
        let last_row_off = prefix_len * vocab;
        let last_row = prefill_logits
            .get(last_row_off..last_row_off + vocab)
            .ok_or_else(|| IntelligenceError::InvalidModelResponse {
                reason: "prefill logits shorter than expected".to_string(),
            })?;

        let first_branch = top_k_biased(
            &self.keyterm_trie,
            &mut self.bias_buf,
            last_row,
            &greedy_tokens[..prefix_len],
            BEAM_WIDTH,
        );
        if first_branch.is_empty() {
            return Ok(None);
        }

        let mut init_kv = Some((init_k, init_v));
        let mut hyps = Vec::with_capacity(first_branch.len());
        for (idx, (tok_idx, lp, _)) in first_branch.iter().enumerate() {
            let nt = *tok_idx as i64;
            let done = nt == self.config.eos_id || !lp.is_finite();
            let mut toks = greedy_tokens[..prefix_len].to_vec();
            if !done {
                toks.push(nt);
            }
            let (hk, hv) = if done {
                (self.empty_self_kv()?, self.empty_self_kv()?)
            } else if idx + 1 == first_branch.len() {
                if let Some(pair) = init_kv.take() {
                    pair
                } else {
                    (self.empty_self_kv()?, self.empty_self_kv()?)
                }
            } else if let Some((rk, rv)) = init_kv.as_ref() {
                (clone_dyn_f32(rk)?, clone_dyn_f32(rv)?)
            } else {
                (self.empty_self_kv()?, self.empty_self_kv()?)
            };
            hyps.push(Hyp {
                toks,
                score: *lp,
                done,
                k_self: hk,
                v_self: hv,
                last_tok: nt,
            });
        }
        drop(init_kv);

        let steps = recovery_window.min(max_tokens.saturating_sub(prefix_len + 1));
        let mut confident_streak = 0usize;
        for step in 0..steps {
            if spec_cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Ok(None);
            }
            if hyps.iter().all(|h| h.done) {
                break;
            }
            let mut cands = Vec::with_capacity(hyps.len() * BEAM_WIDTH);
            let mut next_kv: Vec<Option<(DynValue, DynValue)>> = Vec::with_capacity(hyps.len());
            let mut best_step_margin = 0.0f32;

            for (hi, h) in hyps.iter().enumerate() {
                if h.done {
                    next_kv.push(None);
                    cands.push(Cand {
                        parent: hi,
                        next_tok: self.config.eos_id,
                        score: h.score,
                        done: true,
                    });
                    continue;
                }
                let token_val = [h.last_tok];
                let run_inputs = inputs![
                    "token" => TensorRef::from_array_view(([1usize, 1], &token_val[..])).map_err(ort_err("beam token"))?,
                    "k_self" => &h.k_self,
                    "v_self" => &h.v_self,
                    "out_k_cross" => k_cross_val,
                    "out_v_cross" => v_cross_val,
                ];
                let mut outputs = self
                    .decoder_kv
                    .run(run_inputs)
                    .map_err(ort_err("decoder_kv.run (local beam)"))?;

                let expanded = {
                    let logits = extract_f32(&outputs, "logits")?;
                    let logits_slice = slice_at_least(logits.as_slice(), vocab, "logits")?;
                    top_k_biased(
                        &self.keyterm_trie,
                        &mut self.bias_buf,
                        logits_slice,
                        &h.toks,
                        BEAM_WIDTH,
                    )
                };
                if hi == 0
                    && let Some(&(_, _, m)) = expanded.first()
                {
                    best_step_margin = m;
                }
                for (idx, lp, _) in expanded {
                    let nt = idx as i64;
                    let mut hit_repeat = false;
                    if nt != self.config.eos_id {
                        let mut probe = h.toks.clone();
                        probe.push(nt);
                        hit_repeat = detect_ngram_repetition(&probe).is_some();
                    }
                    let done = nt == self.config.eos_id || hit_repeat || !lp.is_finite();
                    cands.push(Cand {
                        parent: hi,
                        next_tok: nt,
                        score: h.score + lp,
                        done,
                    });
                }
                let nk = outputs
                    .remove("out_k_self")
                    .ok_or_else(|| map_err_dyn_missing("out_k_self"))?;
                let nv = outputs
                    .remove("out_v_self")
                    .ok_or_else(|| map_err_dyn_missing("out_v_self"))?;
                next_kv.push(Some((nk, nv)));
            }

            cands.sort_by(|a, b| {
                let la = hyps[a.parent].toks.len() + usize::from(!a.done);
                let lb = hyps[b.parent].toks.len() + usize::from(!b.done);
                beam_norm_score(b.score, lb).total_cmp(&beam_norm_score(a.score, la))
            });
            cands.truncate(BEAM_WIDTH);

            let mut use_counts = vec![0usize; hyps.len()];
            for c in &cands {
                if !c.done {
                    use_counts[c.parent] += 1;
                }
            }

            let mut next_hyps = Vec::with_capacity(cands.len());
            for c in cands {
                let parent = &hyps[c.parent];
                let mut toks = parent.toks.clone();
                if !c.done {
                    toks.push(c.next_tok);
                }
                let (k_self, v_self) = if c.done {
                    (self.empty_self_kv()?, self.empty_self_kv()?)
                } else {
                    use_counts[c.parent] -= 1;
                    if use_counts[c.parent] == 0 {
                        next_kv[c.parent].take().ok_or_else(|| {
                            IntelligenceError::InvalidModelResponse {
                                reason: "beam KV cache entry missing".to_string(),
                            }
                        })?
                    } else {
                        let (rk, rv) = next_kv[c.parent].as_ref().ok_or_else(|| {
                            IntelligenceError::InvalidModelResponse {
                                reason: "beam KV cache entry missing for clone".to_string(),
                            }
                        })?;
                        (clone_dyn_f32(rk)?, clone_dyn_f32(rv)?)
                    }
                };
                next_hyps.push(Hyp {
                    toks,
                    score: c.score,
                    done: c.done,
                    k_self,
                    v_self,
                    last_tok: c.next_tok,
                });
            }
            hyps = next_hyps;

            // Collapse back to greedy early once top hypothesis recovers high confidence.
            if step >= 1 && best_step_margin > BEAM_RECOVER_MARGIN {
                confident_streak += 1;
                if confident_streak >= 2 {
                    break;
                }
            } else {
                confident_streak = 0;
            }
        }

        hyps.sort_by(|a, b| {
            beam_norm_score(b.score, b.toks.len())
                .total_cmp(&beam_norm_score(a.score, a.toks.len()))
        });
        let Some(mut winner) = hyps.into_iter().next() else {
            return Ok(None);
        };
        // Continue the winning hypothesis greedily to EOS if it hasn't terminated.
        while !winner.done && winner.toks.len() < max_tokens {
            if spec_cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Ok(None);
            }
            let token_val = [winner.last_tok];
            let run_inputs = inputs![
                "token" => TensorRef::from_array_view(([1usize, 1], &token_val[..])).map_err(ort_err("beam tail token"))?,
                "k_self" => &winner.k_self,
                "v_self" => &winner.v_self,
                "out_k_cross" => k_cross_val,
                "out_v_cross" => v_cross_val,
            ];
            let mut outputs = self
                .decoder_kv
                .run(run_inputs)
                .map_err(ort_err("decoder_kv.run (beam tail)"))?;
            let step_best = {
                let logits = extract_f32(&outputs, "logits")?;
                let logits_slice = slice_at_least(logits.as_slice(), vocab, "logits")?;
                select_best_step_biased(
                    &self.keyterm_trie,
                    &mut self.bias_buf,
                    logits_slice,
                    &winner.toks,
                )
            };
            let Some((best_idx, _, top_lp, _)) = step_best else {
                break;
            };
            let next = best_idx as i64;
            if next == self.config.eos_id {
                break;
            }
            winner.toks.push(next);
            winner.score += top_lp;
            winner.last_tok = next;
            if let Some(keep) = detect_ngram_repetition(&winner.toks) {
                winner.toks.truncate(keep);
                break;
            }
            winner.k_self = outputs
                .remove("out_k_self")
                .ok_or_else(|| map_err_dyn_missing("out_k_self"))?;
            winner.v_self = outputs
                .remove("out_v_self")
                .ok_or_else(|| map_err_dyn_missing("out_v_self"))?;
        }
        Ok(Some((winner.toks, winner.score)))
    }

    fn decode_utterance(
        &mut self,
        state: &mut StreamingState,
        max_tokens: usize,
        timers: &mut StageTimersUs,
        allow_beam: bool,
        spec_cancel: Option<&AtomicBool>,
    ) -> Result<Option<String>, IntelligenceError> {
        if state.memory_len <= 0 {
            return Ok(Some(String::new()));
        }
        let (k_cross_val, v_cross_val) = self.assemble_cross_kv(state, timers)?;
        let t0 = Instant::now();
        let vocab = self.config.vocab_size;

        let mut tokens = Vec::with_capacity(max_tokens.min(64));
        let mut current = self.config.bos_id;
        let mut k_self_val = self.empty_self_kv()?;
        let mut v_self_val = self.empty_self_kv()?;
        let mut suffix_lp_from_fork = 0.0f32;
        let mut first_fork: Option<usize> = None;
        let (min_token_lp, recovery_window) = adaptive_beam_params();

        // Moonshine v2 multi-token speculative verification on long utterances (> 3.5 s).
        if !state.draft_tokens.is_empty()
            && state.draft_tokens.len() >= 4
            && state.memory_len > state.draft_memory_len
        {
            if spec_cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Ok(None);
            }
            let draft_k = state.draft_tokens.len().min(max_tokens.saturating_sub(1));
            let mut verify_seq = Vec::with_capacity(draft_k + 1);
            verify_seq.push(self.config.bos_id);
            verify_seq.extend_from_slice(&state.draft_tokens[..draft_k]);
            let (logits_all, out_k, out_v) =
                self.prefill_prefix(&verify_seq, &k_cross_val, &v_cross_val)?;

            let mut matched = 0usize;
            let mut next_after_match = None;
            let mut hit_eos = false;
            for i in 0..=draft_k {
                let row = &logits_all[i * vocab..(i + 1) * vocab];
                let Some((best_idx, _, top_lp, margin)) =
                    select_best_step_biased(&self.keyterm_trie, &mut self.bias_buf, row, &tokens)
                else {
                    hit_eos = true;
                    break;
                };
                let pred = best_idx as i64;
                if pred == self.config.eos_id {
                    hit_eos = true;
                    break;
                }
                if first_fork.is_none() && should_fork_local_beam(top_lp, margin, min_token_lp) {
                    first_fork = Some(tokens.len());
                }
                if i < draft_k && pred == state.draft_tokens[i] {
                    tokens.push(pred);
                    if first_fork.is_some() {
                        suffix_lp_from_fork += top_lp;
                    }
                    matched += 1;
                } else {
                    tokens.push(pred);
                    if first_fork.is_some() {
                        suffix_lp_from_fork += top_lp;
                    }
                    next_after_match = Some(pred);
                    break;
                }
            }
            timers.speculative_verified_tokens = matched;
            if hit_eos {
                timers.tokens_generated = tokens.len();
                timers.decoder_us += t0.elapsed().as_micros() as u64;
                return Ok(Some(self.tokenizer.decode(&tokens)));
            }
            if let Some(next_tok) = next_after_match {
                let keep_kv = matched + 1;
                k_self_val = self.slice_self_kv(&out_k, keep_kv)?;
                v_self_val = self.slice_self_kv(&out_v, keep_kv)?;
                current = next_tok;
            }
        }

        while tokens.len() < max_tokens {
            if spec_cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Ok(None);
            }
            let token_val = [current];
            let run_inputs = inputs![
                "token" => TensorRef::from_array_view(([1usize, 1], &token_val[..])).map_err(ort_err("token"))?,
                "k_self" => &k_self_val,
                "v_self" => &v_self_val,
                "out_k_cross" => &k_cross_val,
                "out_v_cross" => &v_cross_val,
            ];
            let mut outputs = self
                .decoder_kv
                .run(run_inputs)
                .map_err(ort_err("decoder_kv.run"))?;

            let step_best = {
                let logits = extract_f32(&outputs, "logits")?;
                let logits_slice = slice_at_least(logits.as_slice(), vocab, "logits")?;
                select_best_step_biased(
                    &self.keyterm_trie,
                    &mut self.bias_buf,
                    logits_slice,
                    &tokens,
                )
            };
            let Some((best_idx, best_val, top_lp, margin)) = step_best else {
                break;
            };
            let next = best_idx as i64;
            if next == self.config.eos_id || best_val == f32::NEG_INFINITY {
                break;
            }
            if first_fork.is_none() && should_fork_local_beam(top_lp, margin, min_token_lp) {
                first_fork = Some(tokens.len());
            }
            if first_fork.is_some() {
                suffix_lp_from_fork += top_lp;
            }
            tokens.push(next);
            current = next;

            if let Some(keep) = detect_ngram_repetition(&tokens) {
                tokens.truncate(keep);
                break;
            }

            k_self_val = outputs
                .remove("out_k_self")
                .ok_or_else(|| map_err_dyn_missing("out_k_self"))?;
            v_self_val = outputs
                .remove("out_v_self")
                .ok_or_else(|| map_err_dyn_missing("out_v_self"))?;
        }

        drop(k_self_val);
        drop(v_self_val);

        if allow_beam
            && let Some(fork_idx) = first_fork
            && tokens.len() <= max_tokens
        {
            timers.beam_triggered = true;
            let greedy_suffix_len = tokens.len().saturating_sub(fork_idx);
            if let Some((beam_tokens, beam_suffix_score)) = self.decode_local_fork_beam(
                &tokens,
                fork_idx,
                &k_cross_val,
                &v_cross_val,
                max_tokens,
                recovery_window,
                spec_cancel,
            )? && !beam_tokens.is_empty()
            {
                let beam_suffix_len = beam_tokens.len().saturating_sub(fork_idx);
                if beam_norm_score(beam_suffix_score, beam_suffix_len)
                    > beam_norm_score(suffix_lp_from_fork, greedy_suffix_len)
                {
                    tokens = beam_tokens;
                }
            }
        }

        timers.tokens_generated = tokens.len();
        timers.decoder_us += t0.elapsed().as_micros() as u64;
        Ok(Some(self.tokenizer.decode(&tokens)))
    }

    fn run_provisional_draft(
        &mut self,
        state: &mut StreamingState,
        max_tokens: usize,
        timers: &mut StageTimersUs,
    ) -> Result<(), IntelligenceError> {
        if state.memory_len < 40 || state.memory_len == state.draft_memory_len {
            return Ok(());
        }
        let (k_cross_val, v_cross_val) = self.assemble_cross_kv(state, timers)?;
        let vocab = self.config.vocab_size;
        let mut draft = Vec::with_capacity(max_tokens.min(48));
        let mut current = self.config.bos_id;
        let mut k_self_val = self.empty_self_kv()?;
        let mut v_self_val = self.empty_self_kv()?;

        while draft.len() < max_tokens {
            let token_val = [current];
            let run_inputs = inputs![
                "token" => TensorRef::from_array_view(([1usize, 1], &token_val[..])).map_err(ort_err("draft token"))?,
                "k_self" => &k_self_val,
                "v_self" => &v_self_val,
                "out_k_cross" => &k_cross_val,
                "out_v_cross" => &v_cross_val,
            ];
            let mut outputs = self
                .decoder_kv
                .run(run_inputs)
                .map_err(ort_err("decoder_kv.run (draft)"))?;
            let step_best = {
                let logits = extract_f32(&outputs, "logits")?;
                let logits_slice = slice_at_least(logits.as_slice(), vocab, "logits")?;
                select_best_step_biased(
                    &self.keyterm_trie,
                    &mut self.bias_buf,
                    logits_slice,
                    &draft,
                )
            };
            let Some((best_idx, _, _, _)) = step_best else {
                break;
            };
            let next = best_idx as i64;
            if next == self.config.eos_id {
                break;
            }
            draft.push(next);
            current = next;
            if let Some(keep) = detect_ngram_repetition(&draft) {
                draft.truncate(keep);
                break;
            }
            k_self_val = outputs
                .remove("out_k_self")
                .ok_or_else(|| map_err_dyn_missing("out_k_self"))?;
            v_self_val = outputs
                .remove("out_v_self")
                .ok_or_else(|| map_err_dyn_missing("out_v_self"))?;
        }
        state.draft_tokens = draft;
        state.draft_memory_len = state.memory_len;
        Ok(())
    }

    fn transcribe_samples_prepared(
        &mut self,
        prepared: &mut [f32],
    ) -> Result<(String, StageTimersUs), IntelligenceError> {
        let mut timers = StageTimersUs::default();
        let mut state = StreamingState::new(&self.config);
        boost_quiet_speech(prepared);
        for chunk in prepared.chunks(BATCH_FRONTEND_CHUNK_SAMPLES) {
            self.process_audio_chunk(&mut state, chunk, &mut timers)?;
        }
        self.encode_window(&mut state, true, true, true, &mut timers)?;
        let max_tokens = speech_token_budget(prepared.len(), self.config.max_seq_len);
        let text = self
            .decode_utterance(&mut state, max_tokens, &mut timers, true, None)?
            .unwrap_or_default();
        Ok((text, timers))
    }
}

#[allow(clippy::too_many_arguments)]
fn append_cross_kv_chunk(
    cross_kv: &mut Session,
    config: &StreamingConfig,
    cross_k_chunks: &mut Vec<(usize, Vec<f32>)>,
    cross_v_chunks: &mut Vec<(usize, Vec<f32>)>,
    cross_frames_total: &mut i32,
    frames: usize,
    mem_slice: &[f32],
    timers: &mut StageTimersUs,
) -> Result<(), IntelligenceError> {
    if frames == 0 {
        return Ok(());
    }
    let t0 = Instant::now();
    let run_inputs = inputs![
        "memory" => TensorRef::from_array_view(([1usize, frames, config.decoder_dim], mem_slice)).map_err(ort_err("cross_kv chunk memory"))?,
    ];
    let outputs = cross_kv
        .run(run_inputs)
        .map_err(ort_err("cross_kv.run (incremental)"))?;
    let k_arr = extract_f32(&outputs, "k_cross")?;
    let v_arr = extract_f32(&outputs, "v_cross")?;
    let expected = config.depth * config.nheads * frames * config.head_dim;
    let k_data = slice_at_least(k_arr.as_slice(), expected, "k_cross")?;
    let v_data = slice_at_least(v_arr.as_slice(), expected, "v_cross")?;
    cross_k_chunks.push((frames, k_data.to_vec()));
    cross_v_chunks.push((frames, v_data.to_vec()));
    *cross_frames_total += frames as i32;
    timers.cross_kv_us += t0.elapsed().as_micros() as u64;
    Ok(())
}

fn select_best_step_biased(
    keyterm_trie: &Arc<RwLock<KeytermTrie>>,
    bias_buf: &mut Vec<i64>,
    logits: &[f32],
    emitted: &[i64],
) -> Option<(usize, f32, f32, f32)> {
    let (raw_best_idx, raw_best_val, raw_second_val) = argmax_and_second_f32(logits)?;
    if !raw_best_val.is_finite() {
        return None;
    }
    let mut bias = 0.0f32;
    bias_buf.clear();
    if let Ok(trie) = keyterm_trie.read()
        && !trie.is_empty()
    {
        bias = trie.bias();
        trie.collect_boost_candidates(emitted, bias_buf);
    }
    let gate = raw_best_val - KEYTERM_MARGIN_GATE;
    let mut best_idx = raw_best_idx;
    let mut best_val = raw_best_val;
    let mut second_val = raw_second_val;
    if bias > 0.0 {
        for &tok_i64 in bias_buf.iter() {
            if let Ok(idx) = usize::try_from(tok_i64)
                && let Some(&raw_v) = logits.get(idx)
                && raw_v >= gate
            {
                let boosted = raw_v + bias;
                if idx == best_idx {
                    best_val = boosted;
                } else if boosted > best_val || (boosted == best_val && idx < best_idx) {
                    second_val = best_val;
                    best_val = boosted;
                    best_idx = idx;
                } else if boosted > second_val {
                    second_val = boosted;
                }
            }
        }
    }
    let margin = if second_val.is_finite() {
        best_val - second_val
    } else {
        f32::INFINITY
    };
    let top_lp = top_log_prob_pruned(logits, raw_best_val);
    Some((best_idx, best_val, top_lp, margin))
}

fn top_k_biased(
    keyterm_trie: &Arc<RwLock<KeytermTrie>>,
    bias_buf: &mut Vec<i64>,
    logits: &[f32],
    emitted: &[i64],
    k: usize,
) -> Vec<(usize, f32, f32)> {
    let Some((_, raw_best_val)) = argmax_f32_unrolled(logits) else {
        return Vec::new();
    };
    if !raw_best_val.is_finite() {
        return Vec::new();
    }
    let mut bias = 0.0f32;
    bias_buf.clear();
    if let Ok(trie) = keyterm_trie.read()
        && !trie.is_empty()
    {
        bias = trie.bias();
        trie.collect_boost_candidates(emitted, bias_buf);
    }
    let gate = raw_best_val - KEYTERM_MARGIN_GATE;
    let mut top: Vec<(usize, f32)> = Vec::with_capacity(k + 1);
    for (i, &raw_v) in logits.iter().enumerate() {
        if top.len() < k || raw_v > top[top.len() - 1].1 {
            let pos = top
                .iter()
                .position(|&(_, s)| raw_v > s)
                .unwrap_or(top.len());
            top.insert(pos, (i, raw_v));
            if top.len() > k {
                top.pop();
            }
        }
    }
    if bias > 0.0 && !bias_buf.is_empty() {
        for &tok_i64 in bias_buf.iter() {
            if let Ok(idx) = usize::try_from(tok_i64)
                && let Some(&raw_v) = logits.get(idx)
                && raw_v >= gate
            {
                let boosted = raw_v + bias;
                if let Some(pos) = top.iter().position(|&(i, _)| i == idx) {
                    top[pos].1 = boosted;
                } else if top.len() < k || boosted > top[top.len() - 1].1 {
                    top.push((idx, boosted));
                }
            }
        }
        top.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        top.truncate(k);
    }
    let cutoff = raw_best_val - LOG_SOFTMAX_CUTOFF;
    let mut sum = 0.0f64;
    for &v in logits {
        if v >= cutoff {
            sum += f64::from(v - raw_best_val).exp();
        }
    }
    let lse = f64::from(raw_best_val) + sum.ln();
    let top_margin = if top.len() >= 2 {
        top[0].1 - top[1].1
    } else {
        f32::INFINITY
    };
    top.into_iter()
        .map(|(i, v)| (i, (f64::from(v) - lse) as f32, top_margin))
        .collect()
}

fn argmax_and_second_f32(slice: &[f32]) -> Option<(usize, f32, f32)> {
    if slice.is_empty() {
        return None;
    }
    let mut best_val = f32::NEG_INFINITY;
    let mut second_val = f32::NEG_INFINITY;
    let mut best_idx = 0usize;
    for (idx, &v) in slice.iter().enumerate() {
        if v > best_val {
            second_val = best_val;
            best_val = v;
            best_idx = idx;
        } else if v > second_val {
            second_val = v;
        }
    }
    Some((best_idx, best_val, second_val))
}

fn beam_norm_score(score: f32, len: usize) -> f32 {
    let lp = ((5.0 + len as f32) / 6.0).powf(BEAM_LENGTH_PENALTY);
    score / lp
}

fn should_fork_local_beam(top_lp: f32, margin: f32, min_token_lp: f32) -> bool {
    top_lp < min_token_lp || margin < BEAM_TRIGGER_MIN_MARGIN
}

/// Computes `best_val - logsumexp(logits)` skipping negligible tail entries (`< best_val - 12`).
fn top_log_prob_pruned(logits: &[f32], best_val: f32) -> f32 {
    if !best_val.is_finite() {
        return 0.0;
    }
    let cutoff = best_val - LOG_SOFTMAX_CUTOFF;
    let mut sum = 0.0f64;
    for &v in logits {
        if v >= cutoff {
            sum += f64::from(v - best_val).exp();
        }
    }
    if sum > 0.0 { -(sum.ln() as f32) } else { 0.0 }
}

fn clone_dyn_f32(value: &DynValue) -> Result<DynValue, IntelligenceError> {
    let arr = value.try_extract_array::<f32>().map_err(|err| {
        IntelligenceError::InvalidModelResponse {
            reason: format!("failed extracting beam KV tensor for clone: {err}"),
        }
    })?;
    let shape = arr.shape().to_vec();
    let data = arr
        .as_slice()
        .ok_or_else(|| IntelligenceError::InvalidModelResponse {
            reason: "beam KV tensor not contiguous".to_string(),
        })?
        .to_vec();
    Ok(Tensor::<f32>::from_array((shape, data))
        .map_err(ort_err("clone beam KV tensor"))?
        .into_dyn())
}

/// 8-lane unrolled SIMD-friendly argmax preserving exact lowest-index tie breaking.
fn argmax_f32_unrolled(slice: &[f32]) -> Option<(usize, f32)> {
    if slice.is_empty() {
        return None;
    }
    let mut best_vals = [f32::NEG_INFINITY; 8];
    let mut best_idxs = [0usize; 8];

    let chunks = slice.chunks_exact(8);
    let rem = chunks.remainder();
    let rem_start = slice.len() - rem.len();

    for (c_idx, chunk) in chunks.enumerate() {
        let base = c_idx * 8;
        for lane in 0..8 {
            let v = chunk[lane];
            if v > best_vals[lane] {
                best_vals[lane] = v;
                best_idxs[lane] = base + lane;
            }
        }
    }

    let mut best_val = f32::NEG_INFINITY;
    let mut best_idx = 0usize;
    for lane in 0..8 {
        let v = best_vals[lane];
        let idx = best_idxs[lane];
        if v > best_val || (v == best_val && idx < best_idx) {
            best_val = v;
            best_idx = idx;
        }
    }
    for (off, &v) in rem.iter().enumerate() {
        let idx = rem_start + off;
        if v > best_val || (v == best_val && idx < best_idx) {
            best_val = v;
            best_idx = idx;
        }
    }

    if best_val == f32::NEG_INFINITY {
        Some((0, best_val))
    } else {
        Some((best_idx, best_val))
    }
}

fn extract_f32<'a, 's>(
    outputs: &'a ort::session::SessionOutputs<'s>,
    name: &str,
) -> Result<ndarray::ArrayViewD<'a, f32>, IntelligenceError> {
    outputs
        .get(name)
        .ok_or_else(|| IntelligenceError::InvalidModelResponse {
            reason: format!("missing ONNX output tensor `{name}`"),
        })?
        .try_extract_array::<f32>()
        .map_err(|err| IntelligenceError::InvalidModelResponse {
            reason: format!("failed extracting f32 tensor `{name}`: {err}"),
        })
}

fn extract_i64<'a, 's>(
    outputs: &'a ort::session::SessionOutputs<'s>,
    name: &str,
) -> Result<ndarray::ArrayViewD<'a, i64>, IntelligenceError> {
    outputs
        .get(name)
        .ok_or_else(|| IntelligenceError::InvalidModelResponse {
            reason: format!("missing ONNX output tensor `{name}`"),
        })?
        .try_extract_array::<i64>()
        .map_err(|err| IntelligenceError::InvalidModelResponse {
            reason: format!("failed extracting i64 tensor `{name}`: {err}"),
        })
}

fn slice_at_least<'a, T>(
    slice: Option<&'a [T]>,
    expected: usize,
    name: &str,
) -> Result<&'a [T], IntelligenceError> {
    let raw = slice.ok_or_else(|| IntelligenceError::InvalidModelResponse {
        reason: format!("tensor `{name}` is not contiguous in memory"),
    })?;
    if raw.len() < expected {
        return Err(IntelligenceError::InvalidModelResponse {
            reason: format!(
                "tensor `{name}` shorter than expected: got {}, need {expected}",
                raw.len()
            ),
        });
    }
    Ok(&raw[..expected])
}

/// Updates a channel-major `[1, channels, width]` causal conv history buffer on short tail chunks.
fn update_conv_buffer(
    src: &[f32],
    shape: &[usize],
    channels: usize,
    width: usize,
    dst: &mut Vec<f32>,
    name: &str,
) -> Result<(), IntelligenceError> {
    let expected_full = channels * width;
    let cols = match shape {
        [1, c, k] if *c == channels => *k,
        _ => {
            return Err(IntelligenceError::InvalidModelResponse {
                reason: format!(
                    "tensor `{name}` unexpected shape {shape:?}, expected [1, {channels}, 0..={width}]"
                ),
            });
        }
    };
    if cols == 0 {
        return Ok(());
    }
    let needed = channels * cols;
    if src.len() < needed {
        return Err(IntelligenceError::InvalidModelResponse {
            reason: format!(
                "tensor `{name}` shorter than expected: got {}, need {needed}",
                src.len()
            ),
        });
    }
    dst.resize(expected_full, 0.0);
    if cols >= width {
        let tail_off = cols - width;
        if tail_off == 0 {
            dst.copy_from_slice(&src[..expected_full]);
        } else {
            for c in 0..channels {
                let s = &src[c * cols + tail_off..(c + 1) * cols];
                dst[c * width..(c + 1) * width].copy_from_slice(s);
            }
        }
    } else {
        let shift = width - cols;
        for c in 0..channels {
            let row = &mut dst[c * width..(c + 1) * width];
            row.copy_within(cols..width, 0);
            row[shift..width].copy_from_slice(&src[c * cols..(c + 1) * cols]);
        }
    }
    Ok(())
}

/// Reusable on-device CPU-only Moonshine Streaming speech-to-text engine.
pub struct LocalMoonshineStt {
    model_dir: PathBuf,
    threads: usize,
    tokenizer: Arc<BinTokenizer>,
    keyterm_trie: Arc<RwLock<KeytermTrie>>,
    engine: Mutex<StreamingEngine>,
}

impl LocalMoonshineStt {
    /// Loads a Moonshine streaming model strictly on CPU with engine cache reuse.
    pub fn load_cpu(model_dir: &Path, threads: usize) -> Result<Arc<Self>, IntelligenceError> {
        let threads = threads.max(1);
        let cache_key = fs::canonicalize(model_dir).unwrap_or_else(|_| model_dir.to_path_buf());
        let mut cache =
            MOONSHINE_ENGINE_CACHE
                .lock()
                .map_err(|_| IntelligenceError::ProviderUnavailable {
                    detail: "Moonshine engine cache mutex poisoned".to_string(),
                })?;
        if let Some((cached_dir, cached_threads, cached)) = cache.as_ref()
            && *cached_threads == threads
            && cached_dir == &cache_key
        {
            return Ok(Arc::clone(cached));
        }
        let engine = StreamingEngine::load(model_dir, threads)?;
        let tokenizer = Arc::clone(&engine.tokenizer);
        let keyterm_trie = Arc::clone(&engine.keyterm_trie);
        let stt = Arc::new(Self {
            model_dir: model_dir.to_path_buf(),
            threads,
            tokenizer,
            keyterm_trie,
            engine: Mutex::new(engine),
        });
        *cache = Some((cache_key, threads, Arc::clone(&stt)));
        Ok(stt)
    }

    /// Updates active-window Trie shallow-fusion biasing terms (foreground app, window titles,
    /// active UI labels) without ever contending on the inference engine mutex.
    pub fn update_keyterm_bias(&self, raw_titles_and_controls: &[String]) {
        let phrases = collect_bias_phrases(raw_titles_and_controls);
        let trie = build_keyterm_trie_with_encoder(&phrases, DEFAULT_KEYTERM_BIAS, |p| {
            self.tokenizer.encode_phrase(p)
        });
        if let Ok(mut guard) = self.keyterm_trie.write() {
            *guard = trie;
        }
    }

    /// Runs a lightweight ~100 ms synthetic encode + 10-token decode warmup probe and returns
    /// measured `decoder_ms_per_token` (also warms CPU caches & OS pages).
    pub fn run_decoder_micro_probe(&self) -> Result<f64, IntelligenceError> {
        let mut engine =
            self.engine
                .lock()
                .map_err(|_| IntelligenceError::ProviderUnavailable {
                    detail: "Moonshine engine mutex poisoned".to_string(),
                })?;
        let mut timers = StageTimersUs::default();
        let mut state = StreamingState::new(&engine.config);
        let silent = vec![0.0f32; SAMPLE_RATE_HZ as usize];
        engine.process_audio_chunk(&mut state, &silent, &mut timers)?;
        engine.encode_window(&mut state, true, true, true, &mut timers)?;
        let (k_cross, v_cross) = engine.assemble_cross_kv(&mut state, &mut timers)?;
        let mut k_self = engine.empty_self_kv()?;
        let mut v_self = engine.empty_self_kv()?;
        let tok = [engine.config.bos_id];
        let t0 = Instant::now();
        for _ in 0..10 {
            let run_inputs = inputs![
                "token" => TensorRef::from_array_view(([1usize, 1], &tok[..])).map_err(ort_err("probe token"))?,
                "k_self" => &k_self,
                "v_self" => &v_self,
                "out_k_cross" => &k_cross,
                "out_v_cross" => &v_cross,
            ];
            let mut outputs = engine
                .decoder_kv
                .run(run_inputs)
                .map_err(ort_err("decoder_kv probe"))?;
            k_self = outputs
                .remove("out_k_self")
                .ok_or_else(|| map_err_dyn_missing("out_k_self"))?;
            v_self = outputs
                .remove("out_v_self")
                .ok_or_else(|| map_err_dyn_missing("out_v_self"))?;
        }
        let ms_per_tok = (t0.elapsed().as_secs_f64() * 1000.0) / 10.0;
        set_measured_decoder_ms_per_token(ms_per_tok);
        Ok(ms_per_tok)
    }

    #[must_use]
    pub fn model_dir(&self) -> &Path {
        &self.model_dir
    }

    #[must_use]
    pub const fn threads(&self) -> usize {
        self.threads
    }

    pub fn transcribe_wav(&self, wav_bytes: &[u8]) -> Result<String, IntelligenceError> {
        Ok(self.transcribe_wav_with_stats(wav_bytes)?.transcript)
    }

    pub fn transcribe_f32_with_stats(
        &self,
        samples_f32: &[f32],
    ) -> Result<LocalTranscriptionStats, IntelligenceError> {
        self.transcribe_f32_inner(samples_f32, true)
    }

    fn transcribe_f32_inner(
        &self,
        samples_f32: &[f32],
        apply_hpf: bool,
    ) -> Result<LocalTranscriptionStats, IntelligenceError> {
        let duration_ms = ((samples_f32.len() as u64) * 1000) / u64::from(SAMPLE_RATE_HZ);
        // Bug 4 FIX: run 80 Hz HPF BEFORE silence gating so 50/60 Hz AC hum or DC offset never
        // fools the RMS/peak floor and provokes hallucinations on silence.
        let mut prepared = if apply_hpf {
            apply_high_pass_80hz(samples_f32)
        } else {
            samples_f32.to_vec()
        };
        if audio_is_silent(&prepared) {
            return Ok(LocalTranscriptionStats {
                transcript: String::new(),
                audio_duration_ms: duration_ms,
                inference_ms: 0,
                threads_used: self.threads,
                frontend_ms: 0,
                encoder_ms: 0,
                adapter_ms: 0,
                cross_kv_ms: 0,
                decoder_ms: 0,
                tokens_generated: 0,
                beam_triggered: false,
                speculative_verified_tokens: 0,
            });
        }

        let started = Instant::now();
        let mut engine =
            self.engine
                .lock()
                .map_err(|_| IntelligenceError::ProviderUnavailable {
                    detail: "Moonshine engine mutex poisoned".to_string(),
                })?;
        let (transcript, timers) = engine.transcribe_samples_prepared(&mut prepared)?;
        Ok(LocalTranscriptionStats {
            transcript,
            audio_duration_ms: duration_ms,
            inference_ms: started.elapsed().as_millis() as u64,
            threads_used: self.threads,
            frontend_ms: timers.frontend_us / 1000,
            encoder_ms: timers.encoder_us / 1000,
            adapter_ms: timers.adapter_us / 1000,
            cross_kv_ms: timers.cross_kv_us / 1000,
            decoder_ms: timers.decoder_us / 1000,
            tokens_generated: timers.tokens_generated,
            beam_triggered: timers.beam_triggered,
            speculative_verified_tokens: timers.speculative_verified_tokens,
        })
    }

    pub fn transcribe_wav_with_stats(
        &self,
        wav_bytes: &[u8],
    ) -> Result<LocalTranscriptionStats, IntelligenceError> {
        let decoded = decode_pcm16_wav_to_f32(wav_bytes)?;
        self.transcribe_f32_inner(&decoded.samples_f32, true)
    }

    pub fn transcribe_wav_prefiltered_with_stats(
        &self,
        wav_bytes: &[u8],
    ) -> Result<LocalTranscriptionStats, IntelligenceError> {
        let decoded = decode_pcm16_wav_to_f32(wav_bytes)?;
        self.transcribe_f32_inner(&decoded.samples_f32, false)
    }

    pub fn start_stream(self: &Arc<Self>) -> Result<MoonshineStreamSession, IntelligenceError> {
        self.start_stream_inner(true)
    }

    pub fn start_stream_prefiltered(
        self: &Arc<Self>,
    ) -> Result<MoonshineStreamSession, IntelligenceError> {
        self.start_stream_inner(false)
    }

    fn start_stream_inner(
        self: &Arc<Self>,
        apply_hpf: bool,
    ) -> Result<MoonshineStreamSession, IntelligenceError> {
        let cfg = {
            let engine =
                self.engine
                    .lock()
                    .map_err(|_| IntelligenceError::ProviderUnavailable {
                        detail: "Moonshine engine mutex poisoned".to_string(),
                    })?;
            engine.config.clone()
        };
        Ok(MoonshineStreamSession {
            stt: Arc::clone(self),
            state: StreamingState::new(&cfg),
            hpf: apply_hpf.then(StreamHpf80Hz::new),
            agc: SpeechAgc::disabled(),
            pending: Vec::with_capacity(CHUNK_SIZE * 2),
            total_samples: 0,
            speech_only_samples: 0,
            sum_sq: 0.0,
            max_abs: 0.0,
            timers: StageTimersUs::default(),
            checkpoint: None,
        })
    }
}

/// Incremental streaming Moonshine recognition handle with causal AGC, incremental `cross_kv`,
/// speculative finish checkpoint/rollback, and long-utterance multi-token verification.
pub struct MoonshineStreamSession {
    stt: Arc<LocalMoonshineStt>,
    state: StreamingState,
    hpf: Option<StreamHpf80Hz>,
    agc: SpeechAgc,
    pending: Vec<f32>,
    total_samples: usize,
    speech_only_samples: usize,
    sum_sq: f64,
    max_abs: f32,
    timers: StageTimersUs,
    checkpoint: Option<SpeculativeCheckpoint>,
}

impl MoonshineStreamSession {
    /// Seeds the causal speech AGC from pre-roll noise floor, onset speech frames, and any
    /// cross-utterance smoothed speaker RMS EMA before sample 0 enters `frontend.model.ort`.
    pub fn seed_agc(
        &mut self,
        noise_floor_rms: f32,
        onset_rms: f32,
        onset_peak: f32,
        prior_speaker_rms: Option<f32>,
    ) {
        self.agc = SpeechAgc::from_seed(noise_floor_rms, onset_rms, onset_peak, prior_speaker_rms);
    }

    /// Updates speech-only duration accounting and AGC target strictly on confirmed speech frames.
    pub fn observe_speech_frame(&mut self, samples: &[f32], vad_prob: f32) {
        if vad_prob >= 0.45 {
            self.speech_only_samples = self.speech_only_samples.saturating_add(samples.len());
        }
        if vad_prob >= 0.60 {
            self.agc.update_target_from_speech(slice_rms(samples));
        }
    }

    /// Appends 16 kHz mono float samples and runs progressive frontend/encoder/adapter/cross_kv.
    pub fn push_samples(&mut self, samples: &[f32]) -> Result<(), IntelligenceError> {
        if samples.is_empty() {
            return Ok(());
        }
        if self.checkpoint.is_some() {
            self.rollback_speculative();
        }
        self.pending.reserve(samples.len());
        for &raw in samples {
            let filtered = if let Some(hpf) = self.hpf.as_mut() {
                hpf.process(raw)
            } else if raw.is_finite() {
                raw.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            let s = self.agc.process_sample(filtered);
            let abs = s.abs();
            if abs > self.max_abs {
                self.max_abs = abs;
            }
            let sf = f64::from(s);
            self.sum_sq += sf * sf;
            self.pending.push(s);
        }
        self.total_samples += samples.len();

        if self.pending.len() < CHUNK_SIZE {
            return Ok(());
        }

        let mut engine =
            self.stt
                .engine
                .lock()
                .map_err(|_| IntelligenceError::ProviderUnavailable {
                    detail: "Moonshine engine mutex poisoned".to_string(),
                })?;
        let mut offset = 0usize;
        let mut chunk_err = None;
        while offset + CHUNK_SIZE <= self.pending.len() {
            match engine.process_audio_chunk(
                &mut self.state,
                &self.pending[offset..offset + CHUNK_SIZE],
                &mut self.timers,
            ) {
                Ok(()) => offset += CHUNK_SIZE,
                Err(err) => {
                    chunk_err = Some(err);
                    break;
                }
            }
        }
        if offset > 0 {
            self.pending.drain(..offset);
        }
        if let Some(err) = chunk_err {
            return Err(err);
        }
        engine.encode_window(&mut self.state, false, false, true, &mut self.timers)?;

        // Periodic provisional draft on long utterances (> 3.5 s) enables single-GEMM verification.
        if self.total_samples >= LONG_UTTERANCE_DRAFT_SAMPLES
            && self
                .total_samples
                .saturating_sub(self.state.last_draft_samples)
                >= DRAFT_INTERVAL_SAMPLES
        {
            let draft_budget =
                speech_token_budget(self.effective_speech_samples(), engine.config.max_seq_len);
            let _ = engine.run_provisional_draft(&mut self.state, draft_budget, &mut self.timers);
            self.state.last_draft_samples = self.total_samples;
        }
        Ok(())
    }

    /// Flushes any accumulated frames behind the lookahead immediately (called on silence frame 1).
    pub fn flush_encoder(&mut self) -> Result<(), IntelligenceError> {
        if self.checkpoint.is_some() {
            return Ok(());
        }
        let mut engine =
            self.stt
                .engine
                .lock()
                .map_err(|_| IntelligenceError::ProviderUnavailable {
                    detail: "Moonshine engine mutex poisoned".to_string(),
                })?;
        engine.encode_window(&mut self.state, false, true, true, &mut self.timers)?;
        if self.total_samples >= LONG_UTTERANCE_DRAFT_SAMPLES
            && self.state.memory_len > self.state.draft_memory_len
            && self.state.memory_len >= 40
        {
            let draft_budget =
                speech_token_budget(self.effective_speech_samples(), engine.config.max_seq_len);
            let _ = engine.run_provisional_draft(&mut self.state, draft_budget, &mut self.timers);
            self.state.last_draft_samples = self.total_samples;
        }
        Ok(())
    }

    fn effective_speech_samples(&self) -> usize {
        if self.speech_only_samples > 0 {
            self.speech_only_samples
        } else {
            self.total_samples
        }
    }

    fn save_checkpoint(&mut self) {
        self.checkpoint = Some(SpeculativeCheckpoint {
            pending: self.pending.clone(),
            total_samples: self.total_samples,
            speech_only_samples: self.speech_only_samples,
            sum_sq: self.sum_sq,
            max_abs: self.max_abs,
            agc: self.agc,
            sample_buffer: self.state.sample_buffer.clone(),
            sample_len: self.state.sample_len,
            conv1_buffer: self.state.conv1_buffer.clone(),
            conv2_buffer: self.state.conv2_buffer.clone(),
            frame_count: self.state.frame_count,
            accumulated_features_len: self.state.accumulated_features.len(),
            accumulated_feature_count: self.state.accumulated_feature_count,
            encoder_frames_emitted: self.state.encoder_frames_emitted,
            adapter_pos_offset: self.state.adapter_pos_offset,
            memory_len_elems: self.state.memory.len(),
            memory_len: self.state.memory_len,
            cross_chunks_len: self.state.cross_k_chunks.len(),
            cross_frames_total: self.state.cross_frames_total,
            draft_tokens: self.state.draft_tokens.clone(),
            draft_memory_len: self.state.draft_memory_len,
            last_draft_samples: self.state.last_draft_samples,
            timers: self.timers,
        });
    }

    /// Reverts the stream cleanly to its pre-speculative checkpoint if speech resumed.
    pub fn rollback_speculative(&mut self) {
        let Some(cp) = self.checkpoint.take() else {
            return;
        };
        self.pending = cp.pending;
        self.total_samples = cp.total_samples;
        self.speech_only_samples = cp.speech_only_samples;
        self.sum_sq = cp.sum_sq;
        self.max_abs = cp.max_abs;
        self.agc = cp.agc;
        self.state.sample_buffer = cp.sample_buffer;
        self.state.sample_len = cp.sample_len;
        self.state.conv1_buffer = cp.conv1_buffer;
        self.state.conv2_buffer = cp.conv2_buffer;
        self.state.frame_count = cp.frame_count;
        self.state
            .accumulated_features
            .truncate(cp.accumulated_features_len);
        self.state.accumulated_feature_count = cp.accumulated_feature_count;
        self.state.encoder_frames_emitted = cp.encoder_frames_emitted;
        self.state.adapter_pos_offset = cp.adapter_pos_offset;
        self.state.memory.truncate(cp.memory_len_elems);
        self.state.memory_len = cp.memory_len;
        self.state.cross_k_chunks.truncate(cp.cross_chunks_len);
        self.state.cross_v_chunks.truncate(cp.cross_chunks_len);
        self.state.cross_frames_total = cp.cross_frames_total;
        self.state.draft_tokens = cp.draft_tokens;
        self.state.draft_memory_len = cp.draft_memory_len;
        self.state.last_draft_samples = cp.last_draft_samples;
        self.timers = cp.timers;
    }

    /// Runs speculative tail finalization & decode while polling `cancel` between every token.
    /// Returns `Ok(None)` and rolls back cleanly if `cancel` flips `true`.
    pub fn finish_speculative(
        &mut self,
        cancel: &AtomicBool,
    ) -> Result<Option<LocalTranscriptionStats>, IntelligenceError> {
        let duration_ms = ((self.total_samples as u64) * 1000) / u64::from(SAMPLE_RATE_HZ);
        let rms = if self.total_samples > 0 {
            (self.sum_sq / (self.total_samples as f64)).sqrt() as f32
        } else {
            0.0
        };
        if is_below_speech_floor(self.total_samples, self.max_abs, rms) {
            self.save_checkpoint();
            return Ok(Some(LocalTranscriptionStats {
                transcript: String::new(),
                audio_duration_ms: duration_ms,
                inference_ms: 0,
                threads_used: self.stt.threads,
                frontend_ms: self.timers.frontend_us / 1000,
                encoder_ms: self.timers.encoder_us / 1000,
                adapter_ms: self.timers.adapter_us / 1000,
                cross_kv_ms: self.timers.cross_kv_us / 1000,
                decoder_ms: 0,
                tokens_generated: 0,
                beam_triggered: false,
                speculative_verified_tokens: 0,
            }));
        }

        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        self.save_checkpoint();

        let finish_started = Instant::now();
        let res = (|| -> Result<Option<String>, IntelligenceError> {
            let mut engine =
                self.stt
                    .engine
                    .lock()
                    .map_err(|_| IntelligenceError::ProviderUnavailable {
                        detail: "Moonshine engine mutex poisoned".to_string(),
                    })?;
            if !self.pending.is_empty() {
                engine.process_audio_chunk(&mut self.state, &self.pending, &mut self.timers)?;
                self.pending.clear();
            }
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            engine.encode_window(&mut self.state, true, true, true, &mut self.timers)?;
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let max_tokens =
                speech_token_budget(self.effective_speech_samples(), engine.config.max_seq_len);
            engine.decode_utterance(
                &mut self.state,
                max_tokens,
                &mut self.timers,
                true,
                Some(cancel),
            )
        })();

        match res {
            Ok(Some(transcript)) => {
                let finish_tail_ms = finish_started.elapsed().as_millis() as u64;
                Ok(Some(LocalTranscriptionStats {
                    transcript,
                    audio_duration_ms: duration_ms,
                    inference_ms: finish_tail_ms,
                    threads_used: self.stt.threads,
                    frontend_ms: self.timers.frontend_us / 1000,
                    encoder_ms: self.timers.encoder_us / 1000,
                    adapter_ms: self.timers.adapter_us / 1000,
                    cross_kv_ms: self.timers.cross_kv_us / 1000,
                    decoder_ms: self.timers.decoder_us / 1000,
                    tokens_generated: self.timers.tokens_generated,
                    beam_triggered: self.timers.beam_triggered,
                    speculative_verified_tokens: self.timers.speculative_verified_tokens,
                }))
            }
            Ok(None) => {
                self.rollback_speculative();
                Ok(None)
            }
            Err(err) => {
                self.rollback_speculative();
                Err(err)
            }
        }
    }

    /// Clears any speculative checkpoint after VAD confirms utterance completion.
    pub fn commit_speculative(&mut self) {
        self.checkpoint = None;
    }

    pub fn reset(&mut self) -> Result<(), IntelligenceError> {
        let cfg = {
            let engine =
                self.stt
                    .engine
                    .lock()
                    .map_err(|_| IntelligenceError::ProviderUnavailable {
                        detail: "Moonshine engine mutex poisoned".to_string(),
                    })?;
            engine.config.clone()
        };
        self.state.reset(&cfg);
        if let Some(hpf) = self.hpf.as_mut() {
            hpf.reset();
        }
        self.agc = SpeechAgc::disabled();
        self.pending.clear();
        self.total_samples = 0;
        self.speech_only_samples = 0;
        self.sum_sq = 0.0;
        self.max_abs = 0.0;
        self.timers = StageTimersUs::default();
        self.checkpoint = None;
        Ok(())
    }

    /// Flushes remaining tail audio, builds/assembles cross-KV, decodes final tokens, and reports
    /// post-speech wall latency in `inference_ms`.
    pub fn finish(mut self) -> Result<LocalTranscriptionStats, IntelligenceError> {
        let duration_ms = ((self.total_samples as u64) * 1000) / u64::from(SAMPLE_RATE_HZ);
        let rms = if self.total_samples > 0 {
            (self.sum_sq / (self.total_samples as f64)).sqrt() as f32
        } else {
            0.0
        };
        if is_below_speech_floor(self.total_samples, self.max_abs, rms) {
            return Ok(LocalTranscriptionStats {
                transcript: String::new(),
                audio_duration_ms: duration_ms,
                inference_ms: 0,
                threads_used: self.stt.threads,
                frontend_ms: self.timers.frontend_us / 1000,
                encoder_ms: self.timers.encoder_us / 1000,
                adapter_ms: self.timers.adapter_us / 1000,
                cross_kv_ms: self.timers.cross_kv_us / 1000,
                decoder_ms: 0,
                tokens_generated: 0,
                beam_triggered: false,
                speculative_verified_tokens: 0,
            });
        }

        let finish_started = Instant::now();
        let mut engine =
            self.stt
                .engine
                .lock()
                .map_err(|_| IntelligenceError::ProviderUnavailable {
                    detail: "Moonshine engine mutex poisoned".to_string(),
                })?;
        if !self.pending.is_empty() {
            engine.process_audio_chunk(&mut self.state, &self.pending, &mut self.timers)?;
            self.pending.clear();
        }
        engine.encode_window(&mut self.state, true, true, true, &mut self.timers)?;
        let max_tokens =
            speech_token_budget(self.effective_speech_samples(), engine.config.max_seq_len);
        let transcript = engine
            .decode_utterance(&mut self.state, max_tokens, &mut self.timers, true, None)?
            .unwrap_or_default();
        let finish_tail_ms = finish_started.elapsed().as_millis() as u64;

        Ok(LocalTranscriptionStats {
            transcript,
            audio_duration_ms: duration_ms,
            inference_ms: finish_tail_ms,
            threads_used: self.stt.threads,
            frontend_ms: self.timers.frontend_us / 1000,
            encoder_ms: self.timers.encoder_us / 1000,
            adapter_ms: self.timers.adapter_us / 1000,
            cross_kv_ms: self.timers.cross_kv_us / 1000,
            decoder_ms: self.timers.decoder_us / 1000,
            tokens_generated: self.timers.tokens_generated,
            beam_triggered: self.timers.beam_triggered,
            speculative_verified_tokens: self.timers.speculative_verified_tokens,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_gate_runs_after_hpf_and_rejects_dc_or_60hz_hum() {
        let quiet_noise = vec![0.0005f32; 16_000];
        assert!(audio_is_silent(&quiet_noise));
        assert!(audio_is_silent(&vec![0.0f32; 320]));
        let speech = vec![0.08f32; 16_000];
        assert!(!audio_is_silent(&speech));

        // 0.05 DC offset exceeds SILENCE_RMS_THRESHOLD (0.001) BEFORE HPF, but is pure silence AFTER HPF!
        let dc_only = vec![0.05f32; 16_000];
        assert!(!audio_is_silent(&dc_only));
        let filtered = apply_high_pass_80hz(&dc_only);
        assert!(audio_is_silent(&filtered[1_600..]));
    }

    #[test]
    fn argmax_unrolled_matches_scalar_with_lowest_index_tie_break() {
        let vals = [
            1.0f32, 3.5, 2.0, 3.5, -1.0, 0.0, 2.2, 1.1, 3.5, 0.5, 9.0, 9.0, 4.0,
        ];
        for len in 1..=vals.len() {
            let sub = &vals[..len];
            let mut best_i = 0usize;
            let mut best_v = f32::NEG_INFINITY;
            for (i, &v) in sub.iter().enumerate() {
                if v > best_v {
                    best_v = v;
                    best_i = i;
                }
            }
            assert_eq!(argmax_f32_unrolled(sub), Some((best_i, best_v)));
        }
        assert_eq!(argmax_f32_unrolled(&[]), None);
    }

    #[test]
    fn local_fork_beam_trigger_catches_single_uncertain_keyword() {
        // Long confident utterance with one garbled keyword (lp = -1.2) MUST trigger local fork.
        assert!(should_fork_local_beam(-1.2, 3.0, BEAM_TRIGGER_MIN_LP));
        // Ambiguous margin (< 1.2) MUST trigger local fork even if top_lp > -0.55.
        assert!(should_fork_local_beam(-0.4, 0.8, BEAM_TRIGGER_MIN_LP));
        // Clean confident token stays pure greedy.
        assert!(!should_fork_local_beam(-0.05, 4.0, BEAM_TRIGGER_MIN_LP));
        // Slow-CPU threshold skips borderline tokens while rescuing badly garbled words.
        assert!(!should_fork_local_beam(
            -0.7,
            2.0,
            BEAM_TRIGGER_MIN_LP_SLOW_CPU
        ));
        assert!(should_fork_local_beam(
            -0.9,
            2.0,
            BEAM_TRIGGER_MIN_LP_SLOW_CPU
        ));
    }

    #[test]
    fn update_conv_buffer_shifts_short_channel_major_outputs_right() {
        let mut dst = vec![1.0, 2.0, 3.0, 4.0, 10.0, 20.0, 30.0, 40.0];
        let short = [5.0, 6.0, 7.0, 50.0, 60.0, 70.0];
        assert!(update_conv_buffer(&short, &[1, 2, 3], 2, 4, &mut dst, "conv2_buffer_out").is_ok());
        assert_eq!(dst, vec![4.0, 5.0, 6.0, 7.0, 40.0, 50.0, 60.0, 70.0]);
        assert!(
            update_conv_buffer(&short, &[1, 3, 2], 2, 4, &mut dst, "conv2_buffer_out").is_err()
        );
        let full = [11.0, 12.0, 13.0, 14.0, 21.0, 22.0, 23.0, 24.0];
        assert!(update_conv_buffer(&full, &[1, 2, 4], 2, 4, &mut dst, "conv2_buffer_out").is_ok());
        assert_eq!(dst, full);
    }

    #[test]
    fn missing_files_accepts_split_frontend_pair_or_legacy_frontend() {
        let dir = std::env::temp_dir().join(format!(
            "seadive-stt-split-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::create_dir_all(&dir);
        let write_sized = |name: &str| {
            let len = min_moonshine_file_bytes(name) as usize;
            let _ = fs::write(dir.join(name), vec![b'x'; len]);
        };
        for name in [
            "streaming_config.json",
            "tokenizer.bin",
            "encoder.ort",
            "adapter.ort",
            "cross_kv.ort",
            "decoder_kv.ort",
        ] {
            write_sized(name);
        }
        assert_eq!(
            missing_moonshine_model_files(&dir),
            vec!["frontend.model.ort", "frontend.weights.ort"]
        );
        write_sized("frontend.model.ort");
        assert_eq!(
            missing_moonshine_model_files(&dir),
            vec!["frontend.weights.ort"]
        );
        write_sized("frontend.weights.ort");
        assert!(missing_moonshine_model_files(&dir).is_empty());
        assert!(has_split_frontend(&dir));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn quiet_speech_boost_only_scales_quiet_clips() {
        let mut normal = vec![0.05f32; 1600];
        boost_quiet_speech(&mut normal);
        assert_eq!(normal[0], 0.05);

        let mut silence = vec![0.0005f32; 1600];
        boost_quiet_speech(&mut silence);
        assert_eq!(silence[0], 0.0005);

        let mut quiet = vec![0.01f32; 1600];
        boost_quiet_speech(&mut quiet);
        assert!((quiet[0] - 0.08).abs() < 1e-5);
    }

    #[test]
    fn log_prob_pruned_matches_reference() {
        let logits = [0.0f32, 0.0, -25.0, 0.0];
        let expected = -((3.0f64).ln() as f32);
        let got = top_log_prob_pruned(&logits, 0.0);
        assert!((got - expected).abs() < 1e-5);
    }

    #[test]
    #[ignore = "benchmarks local Moonshine streaming, speculative finish, and Trie biasing"]
    fn benchmark_streaming_and_speculative_finish() -> Result<(), Box<dyn std::error::Error>> {
        let model_dir = resolve_moonshine_model_dir(None);
        if !missing_moonshine_model_files(&model_dir).is_empty() {
            return Ok(());
        }
        let Ok(wav_path) = std::env::var("SEADIVE_TEST_WAV") else {
            return Ok(());
        };
        let wav = fs::read(Path::new(&wav_path))?;
        let decoded = decode_pcm16_wav_to_f32(&wav)?;
        let t_load = Instant::now();
        let stt = LocalMoonshineStt::load_cpu(&model_dir, recommended_cpu_threads())?;
        eprintln!("LOAD_MS: {}", t_load.elapsed().as_millis());
        let probe_ms = stt.run_decoder_micro_probe()?;
        eprintln!("PROBE_DECODER_MS_PER_TOK: {probe_ms:.2}");

        let batch = stt.transcribe_f32_with_stats(&decoded.samples_f32)?;
        eprintln!("BATCH_WARM: {batch:?}");

        let mut stream = stt.start_stream()?;
        for chunk in decoded.samples_f32.chunks(CHUNK_SIZE) {
            stream.push_samples(chunk)?;
        }
        let stream_stats = stream.finish()?;
        eprintln!("STREAM_POST_SPEECH: {stream_stats:?}");
        Ok(())
    }
}
