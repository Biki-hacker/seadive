//! On-device CPU-only Moonshine Streaming speech-to-text inference (`moonshine-medium-streaming-en`).
//!
//! Inference orchestration mirrors Moonshine Streaming v2 (`streaming_config.json`, 5 ONNX graphs,
//! binary SentencePiece byte table `tokenizer.bin`), adapted from MIT-licensed `cjpais/transcribe-rs`.

use std::borrow::Cow;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use ort::environment::{Environment, GlobalThreadPoolOptions};
use ort::ep;
use ort::inputs;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::{Session, SessionInputValue};
use ort::value::{DynValue, Tensor, TensorRef};
use seadive_core::default_config_path;
use seadive_runtime::CancelToken;
use serde::Serialize;

use crate::error::IntelligenceError;

/// Canonical directory name for the Moonshine Medium English streaming model.
pub const MOONSHINE_MEDIUM_MODEL_DIR_NAME: &str = "moonshine-medium-streaming-en";

/// Official CDN directory for the quantized Moonshine Medium English streaming ONNX/ORT graphs.
pub const MOONSHINE_MEDIUM_DOWNLOAD_URL: &str =
    "https://download.moonshine.ai/model/medium-streaming-en/quantized_26_11_02";

const SAMPLE_RATE_HZ: u32 = 16_000;
const CHUNK_SIZE: usize = 1280;
const DEFAULT_MAX_SEQ_LEN: usize = 448;
const MIN_SPEECH_SAMPLES: usize = 1_600; // 100 ms at 16 kHz
const SILENCE_PEAK_THRESHOLD: f32 = 1e-4;
const SILENCE_RMS_THRESHOLD: f32 = 0.001; // ~ -60 dBFS; rejects room noise before hallucination-prone decode
const QUIET_SPEECH_PEAK_THRESHOLD: f32 = 0.004; // Accepts distant/quiet mic speech whose overall RMS dips below -60 dBFS
const QUIET_BOOST_MIN_RMS: f32 = 0.002;
const QUIET_BOOST_MAX_RMS: f32 = 0.020; // Below normal LibriSpeech min (0.0212), catches -20 dB quiet mics
const QUIET_BOOST_MAX_PEAK: f32 = 0.25;
const QUIET_BOOST_TARGET_RMS: f32 = 0.08;
const QUIET_BOOST_MAX_GAIN: f32 = 10.0;
const BEAM_WIDTH: usize = 3;
const BEAM_LENGTH_PENALTY: f32 = 0.6;
const BEAM_TRIGGER_MEAN_LP: f32 = -0.15;
const BEAM_MAX_TOKENS: usize = 64;
const LOG_SOFTMAX_CUTOFF: f32 = 12.0; // exp(-12) ~= 6e-6; skips >99.9% of vocab exp() calls
const MAX_IDENTICAL_TOKEN_RUN: usize = 6;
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
const MIN_INCREMENTAL_ENCODER_FRAMES: i32 = 32;
const BATCH_FRONTEND_CHUNK_SAMPLES: usize = 64_000; // 4s per ORT call cuts 95 frontend calls -> 2 calls with exact output

static ORT_CPU_ENV: Mutex<Option<Environment>> = Mutex::new(None);
static ORT_HW_HINT: OnceLock<OrtHardwareHint> = OnceLock::new();
static MOONSHINE_ENGINE_CACHE: Mutex<Option<(PathBuf, usize, Arc<LocalMoonshineStt>)>> =
    Mutex::new(None);

/// Platform hardware topology hint used by ONNX Runtime CPU sessions to stay pinned on P-cores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrtHardwareHint {
    pub p_core_threads: usize,
    pub intra_op_affinities: Option<String>,
}

/// Registers host hybrid P-core thread count and ORT affinity layout once at startup.
pub fn configure_ort_hardware_hint(p_core_threads: usize, intra_op_affinities: Option<String>) {
    let _ = ORT_HW_HINT.set(OrtHardwareHint {
        p_core_threads: p_core_threads.clamp(1, 8),
        intra_op_affinities,
    });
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

#[derive(Debug, Default, Clone, Copy)]
struct StageTimersUs {
    frontend_us: u64,
    encoder_us: u64,
    adapter_us: u64,
    cross_kv_us: u64,
    decoder_us: u64,
    tokens_generated: usize,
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
}

/// Returns the default CPU thread budget, preferring physical Performance cores on hybrid CPUs.
#[must_use]
pub fn recommended_cpu_threads() -> usize {
    if let Some(hint) = ORT_HW_HINT.get() {
        return hint.p_core_threads;
    }
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 6))
        .unwrap_or(4)
}

/// Returns the preferred local storage directory for `moonshine-medium-streaming-en`.
#[must_use]
pub fn default_moonshine_model_dir(data_dir: Option<&Path>) -> PathBuf {
    if let Some(dir) = data_dir {
        return dir.join("models").join(MOONSHINE_MEDIUM_MODEL_DIR_NAME);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(local)
            .join("Seadive")
            .join("models")
            .join(MOONSHINE_MEDIUM_MODEL_DIR_NAME);
    }
    if let Some(cfg_path) = default_config_path()
        && let Some(parent) = cfg_path.parent()
    {
        return parent.join("models").join(MOONSHINE_MEDIUM_MODEL_DIR_NAME);
    }
    PathBuf::from("models").join(MOONSHINE_MEDIUM_MODEL_DIR_NAME)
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
/// Accepts either the folded split frontend pair (`frontend.model.ort` + `frontend.weights.ort`)
/// or a legacy monolithic `frontend.ort` / `frontend.onnx`.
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

        // RIFF chunks are word-aligned (padded to even byte boundary).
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
/// Also upgrades an existing legacy monolithic `frontend.ort` install when called explicitly.
pub async fn download_moonshine_medium_model(
    dest_dir: &Path,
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
        STT_DL_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let stage_dir = parent.join(format!("moonshine-medium-stage-{stamp}"));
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

    for filename in DOWNLOAD_MODEL_FILES {
        if cancel.is_cancelled() {
            return Err(IntelligenceError::Cancelled);
        }
        let url = format!("{MOONSHINE_MEDIUM_DOWNLOAD_URL}/{filename}");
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
    // Validate config and tokenizer parse cleanly before replacing any existing install.
    StreamingConfig::load(&stage_dir)?;
    BinTokenizer::load(&stage_dir)?;

    // Atomic backup-swap so an existing model is never deleted before the new directory is in place.
    let backup_dir = dest_dir.exists().then(|| {
        let bak = parent.join(format!("moonshine-medium-bak-{stamp}"));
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

static STT_DL_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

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
            tokens_to_bytes.push(data[offset..offset + byte_count].to_vec());
            offset += byte_count;
        }

        if tokens_to_bytes.is_empty() {
            return Err(IntelligenceError::ProviderUnavailable {
                detail: "no tokens decoded from `tokenizer.bin`".to_string(),
            });
        }
        Ok(Self { tokens_to_bytes })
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
    cross_kv: Option<(DynValue, DynValue)>,
    cross_kv_valid: bool,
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
            cross_kv: None,
            cross_kv_valid: false,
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
        self.cross_kv = None;
        self.cross_kv_valid = false;
    }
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
    let enable_spin = cfg!(target_arch = "x86_64") && pool_threads >= 3;
    tracing::debug!(
        pool_threads,
        enable_spin,
        "initializing ORT CPU global environment"
    );
    let build_env = |with_affinity: bool| -> Result<Environment, IntelligenceError> {
        let mut tp = GlobalThreadPoolOptions::default()
            .with_intra_threads(pool_threads)
            .and_then(|o| o.with_inter_threads(1))
            .and_then(|o| o.with_spin_control(enable_spin))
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
                    detail: format!("failed setting ORT global P-core affinity: {err}"),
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

    // Fall back without explicit CPU affinity on AMD/ARM64/restricted-affinity systems.
    let env = match build_env(true) {
        Ok(env) => env,
        Err(first_err) => {
            tracing::warn!(
                error = %first_err,
                "ORT affinity init failed; retrying without explicit core affinity"
            );
            build_env(false)?
        }
    };
    *guard = Some(env.clone());
    tracing::debug!("ORT CPU environment ready");
    Ok(env)
}

pub(crate) fn load_cpu_session_file(
    env: &Environment,
    graph_path: &Path,
    threads: usize,
) -> Result<Session, IntelligenceError> {
    let threads = threads.max(1);
    let mut builder = Session::builder(env)
        .map_err(ort_err("create session builder"))?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(ort_err("configure optimization level"))?
        .with_parallel_execution(false)
        .map_err(ort_err("configure sequential execution"))?
        .with_memory_pattern(true)
        .map_err(ort_err("configure memory pattern"))?
        .with_cast_chain_elimination()
        .map_err(ort_err("configure cast chain elimination"))?
        .with_qdq_cleanup()
        .map_err(ort_err("configure qdq cleanup"))?
        .with_prepacking(true)
        .map_err(ort_err("configure weight prepacking"))?
        .with_inter_op_spinning(false)
        .map_err(ort_err("configure inter-op spinning"))?
        .with_config_entry("session.set_denormal_as_zero", "0")
        .map_err(ort_err("disable denormal as zero"))?
        .with_config_entry("session.prepack.enable_parallel", "1")
        .map_err(ort_err("configure parallel prepack"))?;

    if threads == 1 {
        // Lightweight single-thread models (e.g. Silero VAD) run zero-overhead inline without
        // fighting or spinning the multi-core ASR pool.
        builder = builder
            .with_independent_thread_pool()
            .map_err(ort_err("configure independent thread pool"))?
            .with_intra_threads(1)
            .map_err(ort_err("configure single intra thread"))?
            .with_intra_op_spinning(false)
            .map_err(ort_err("disable single-thread spinning"))?;
    } else {
        // Share the single global thread pool across all ASR sub-graphs (avoid spinning on ARM/low-core CPUs).
        builder = builder
            .with_intra_op_spinning(cfg!(target_arch = "x86_64") && threads >= 3)
            .map_err(ort_err("configure intra-op spinning"))?;
    }

    builder
        .with_execution_providers([ep::CPU::default().with_arena_allocator(true).build()])
        .map_err(ort_err("configure CPU execution provider"))?
        .commit_from_file(graph_path)
        .map_err(|err| IntelligenceError::ProviderUnavailable {
            detail: format!("failed loading `{}` on CPU: {err}", graph_path.display()),
        })
}

fn load_cpu_session(
    env: &Environment,
    model_dir: &Path,
    component: &str,
    threads: usize,
) -> Result<Session, IntelligenceError> {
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

    load_cpu_session_file(env, &graph_path, threads)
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
) -> Result<(Session, Vec<FrontendSplitWeight>), IntelligenceError> {
    if has_split_frontend(model_dir) {
        let model_path = model_dir.join(SPLIT_FRONTEND_FILES[0]);
        let weights_path = model_dir.join(SPLIT_FRONTEND_FILES[1]);
        let frontend = load_cpu_session_file(env, &model_path, threads)?;
        let mut weights_session = load_cpu_session_file(env, &weights_path, 1)?;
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
        Ok((frontend, weights))
    } else {
        Ok((
            load_cpu_session(env, model_dir, "frontend", threads)?,
            Vec::new(),
        ))
    }
}

struct StreamingEngine {
    frontend: Session,
    frontend_weights: Vec<FrontendSplitWeight>,
    encoder: Session,
    adapter: Session,
    cross_kv: Session,
    decoder_kv: Session,
    tokenizer: BinTokenizer,
    config: StreamingConfig,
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
        let tokenizer = BinTokenizer::load(model_dir)?;
        let threads = threads.max(1);
        let env = ort_cpu_environment_with_threads(threads)?;
        tracing::debug!(threads, dir = %model_dir.display(), "loading Moonshine ORT sessions concurrently");

        // Load all 5 `.ort`/`.onnx` components in parallel on the single shared ORT environment.
        let ((frontend, frontend_weights), encoder, adapter, cross_kv, decoder_kv) =
            std::thread::scope(|scope| {
                let h_front = scope.spawn(|| load_frontend_with_weights(&env, model_dir, threads));
                let h_enc = scope.spawn(|| load_cpu_session(&env, model_dir, "encoder", threads));
                let h_adp = scope.spawn(|| load_cpu_session(&env, model_dir, "adapter", threads));
                let h_ckv = scope.spawn(|| load_cpu_session(&env, model_dir, "cross_kv", threads));
                let decoder_kv = load_cpu_session(&env, model_dir, "decoder_kv", threads)?;

                let join_err = |name: &str| IntelligenceError::ProviderUnavailable {
                    detail: format!("Moonshine `{name}` loader thread panicked"),
                };
                let frontend = h_front.join().map_err(|_| join_err("frontend"))??;
                let encoder = h_enc.join().map_err(|_| join_err("encoder"))??;
                let adapter = h_adp.join().map_err(|_| join_err("adapter"))??;
                let cross_kv = h_ckv.join().map_err(|_| join_err("cross_kv"))??;
                Ok::<_, IntelligenceError>((frontend, encoder, adapter, cross_kv, decoder_kv))
            })?;

        Ok(Self {
            frontend,
            frontend_weights,
            encoder,
            adapter,
            cross_kv,
            decoder_kv,
            tokenizer,
            config,
        })
    }

    /// Feeds `audio_chunk` to the Moonshine streaming frontend.
    ///
    /// The ONNX frontend's `sample_buffer` protocol requires callers to feed `CHUNK_SIZE`
    /// (1280-sample) blocks, with at most one short final tail at `finish()`. Sub-80-sample
    /// chunks are retained in `sample_buffer` so a final short tail never reaches the graph's
    /// `/Conv` with an empty frame; callers must not continue feeding audio after such a tail.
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
        if new_frames <= 0 || (!is_final && new_frames < MIN_INCREMENTAL_ENCODER_FRAMES) {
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

        // Contiguous zero-copy slice of emitted frames in `[1, total_encoded, encoder_dim]`.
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
        state.memory.extend_from_slice(mem_data);
        state.memory_len += new_frames;
        state.cross_kv_valid = false;
        state.encoder_frames_emitted = target_end;
        state.adapter_pos_offset += i64::from(new_frames);
        timers.adapter_us += t_adp.elapsed().as_micros() as u64;
        Ok(())
    }

    fn compute_cross_kv(
        &mut self,
        state: &mut StreamingState,
        timers: &mut StageTimersUs,
    ) -> Result<(), IntelligenceError> {
        if state.memory_len <= 0 {
            return Err(IntelligenceError::InvalidModelResponse {
                reason: "empty encoder memory cannot build cross K/V".to_string(),
            });
        }

        let t0 = Instant::now();
        let run_inputs = inputs![
            "memory" => TensorRef::from_array_view(([1usize, state.memory_len as usize, self.config.decoder_dim], state.memory.as_slice())).map_err(ort_err("memory"))?,
        ];
        let mut outputs = self
            .cross_kv
            .run(run_inputs)
            .map_err(ort_err("cross_kv.run"))?;

        // Retain ORT-owned cross-K/V `DynValue`s directly so decode steps reuse them zero-copy.
        let k_cross = outputs
            .remove("k_cross")
            .ok_or_else(|| map_err_dyn_missing("k_cross"))?;
        let v_cross = outputs
            .remove("v_cross")
            .ok_or_else(|| map_err_dyn_missing("v_cross"))?;
        state.cross_kv = Some((k_cross, v_cross));
        state.cross_kv_valid = true;
        timers.cross_kv_us += t0.elapsed().as_micros() as u64;
        tracing::debug!(us = timers.cross_kv_us, "cross_kv ready (zero-copy)");
        Ok(())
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

    fn decode_beam_pass(
        &mut self,
        k_cross_val: &DynValue,
        v_cross_val: &DynValue,
        max_tokens: usize,
    ) -> Result<Vec<i64>, IntelligenceError> {
        struct Hyp {
            toks: Vec<i64>,
            score: f32,
            done: bool,
            k_self: DynValue,
            v_self: DynValue,
            last_tok: i64,
            prev: Option<i64>,
            identical_run: usize,
        }
        struct Cand {
            parent: usize,
            next_tok: i64,
            score: f32,
            done: bool,
            identical_run: usize,
        }

        let mut hyps = vec![Hyp {
            toks: Vec::with_capacity(max_tokens.min(64)),
            score: 0.0,
            done: false,
            k_self: self.empty_self_kv()?,
            v_self: self.empty_self_kv()?,
            last_tok: self.config.bos_id,
            prev: None,
            identical_run: 0,
        }];

        for _ in 0..max_tokens {
            if hyps.iter().all(|h| h.done) {
                break;
            }
            let mut cands = Vec::with_capacity(hyps.len() * BEAM_WIDTH);
            let mut next_kv: Vec<Option<(DynValue, DynValue)>> = Vec::with_capacity(hyps.len());

            for (hi, h) in hyps.iter().enumerate() {
                if h.done {
                    next_kv.push(None);
                    cands.push(Cand {
                        parent: hi,
                        next_tok: self.config.eos_id,
                        score: h.score,
                        done: true,
                        identical_run: h.identical_run,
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
                    .map_err(ort_err("decoder_kv.run (beam)"))?;

                let expanded = {
                    let logits = extract_f32(&outputs, "logits")?;
                    let logits_slice =
                        slice_at_least(logits.as_slice(), self.config.vocab_size, "logits")?;
                    top_k_log_probs(logits_slice, BEAM_WIDTH)
                };
                for (idx, lp) in expanded {
                    let nt = idx as i64;
                    let (run, hit_repeat) = if h.prev == Some(nt) {
                        let next_run = h.identical_run + 1;
                        (next_run, next_run >= MAX_IDENTICAL_TOKEN_RUN)
                    } else {
                        (1, false)
                    };
                    let done = nt == self.config.eos_id || hit_repeat || !lp.is_finite();
                    cands.push(Cand {
                        parent: hi,
                        next_tok: nt,
                        score: h.score + lp,
                        done,
                        identical_run: run,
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
                    prev: Some(c.next_tok),
                    identical_run: c.identical_run,
                });
            }
            hyps = next_hyps;
        }

        hyps.sort_by(|a, b| {
            beam_norm_score(b.score, b.toks.len())
                .total_cmp(&beam_norm_score(a.score, a.toks.len()))
        });
        Ok(hyps.into_iter().next().map(|h| h.toks).unwrap_or_default())
    }

    fn decode_utterance(
        &mut self,
        state: &mut StreamingState,
        max_tokens: usize,
        timers: &mut StageTimersUs,
    ) -> Result<String, IntelligenceError> {
        if state.memory_len <= 0 {
            return Ok(String::new());
        }
        if !state.cross_kv_valid || state.cross_kv.is_none() {
            self.compute_cross_kv(state, timers)?;
        }

        let (k_cross_val, v_cross_val) =
            state
                .cross_kv
                .as_ref()
                .ok_or_else(|| IntelligenceError::InvalidModelResponse {
                    reason: "cross_kv tensors missing before decode".to_string(),
                })?;

        let t0 = Instant::now();
        let mut k_self_val = self.empty_self_kv()?;
        let mut v_self_val = self.empty_self_kv()?;

        let mut tokens = Vec::with_capacity(max_tokens.min(64));
        let mut current = self.config.bos_id;
        let mut previous: Option<i64> = None;
        let mut identical_run = 0usize;
        let mut sum_lp = 0.0f32;

        for _ in 0..max_tokens {
            let token_val = [current];
            let run_inputs = inputs![
                "token" => TensorRef::from_array_view(([1usize, 1], &token_val[..])).map_err(ort_err("token"))?,
                "k_self" => &k_self_val,
                "v_self" => &v_self_val,
                "out_k_cross" => k_cross_val,
                "out_v_cross" => v_cross_val,
            ];
            let mut outputs = self
                .decoder_kv
                .run(run_inputs)
                .map_err(ort_err("decoder_kv.run"))?;

            let step_best = {
                let logits = extract_f32(&outputs, "logits")?;
                let logits_slice =
                    slice_at_least(logits.as_slice(), self.config.vocab_size, "logits")?;
                argmax_f32_unrolled(logits_slice)
                    .map(|(idx, val)| (idx, val, top_log_prob_pruned(logits_slice, val)))
            };
            let Some((best_idx, best_val, top_lp)) = step_best else {
                break;
            };
            let next = best_idx as i64;
            if next == self.config.eos_id || best_val == f32::NEG_INFINITY {
                break;
            }
            if previous == Some(next) {
                identical_run += 1;
            } else {
                previous = Some(next);
                identical_run = 1;
            }
            if identical_run >= MAX_IDENTICAL_TOKEN_RUN {
                break;
            }
            tokens.push(next);
            sum_lp += top_lp;
            current = next;

            // Zero-copy swap of ORT-owned `out_k_self`/`out_v_self` into next decode step.
            k_self_val = outputs
                .remove("out_k_self")
                .ok_or_else(|| map_err_dyn_missing("out_k_self"))?;
            v_self_val = outputs
                .remove("out_v_self")
                .ok_or_else(|| map_err_dyn_missing("out_v_self"))?;
        }

        // Confidence-gated beam=3 rescue reuses precomputed cross-K/V zero-copy when greedy is uncertain.
        if should_run_beam_pass(tokens.len(), sum_lp) {
            drop(k_self_val);
            drop(v_self_val);
            let beam_tokens = self.decode_beam_pass(k_cross_val, v_cross_val, max_tokens)?;
            if !beam_tokens.is_empty() {
                tokens = beam_tokens;
            }
        }

        timers.tokens_generated = tokens.len();
        timers.decoder_us += t0.elapsed().as_micros() as u64;
        Ok(self.tokenizer.decode(&tokens))
    }

    fn transcribe_samples(
        &mut self,
        samples: &[f32],
        apply_hpf: bool,
    ) -> Result<(String, StageTimersUs), IntelligenceError> {
        let mut timers = StageTimersUs::default();
        let mut state = StreamingState::new(&self.config);
        let mut prepared = if apply_hpf {
            apply_high_pass_80hz(samples)
        } else {
            samples.to_vec()
        };
        boost_quiet_speech(&mut prepared);
        tracing::debug!(samples = prepared.len(), "running Moonshine frontend");
        for chunk in prepared.chunks(BATCH_FRONTEND_CHUNK_SAMPLES) {
            self.process_audio_chunk(&mut state, chunk, &mut timers)?;
        }
        tracing::debug!(
            features = state.accumulated_feature_count,
            "running Moonshine final encode"
        );
        self.encode_window(&mut state, true, &mut timers)?;
        tracing::debug!(
            memory_len = state.memory_len,
            "running Moonshine decode_utterance"
        );
        let duration_sec = prepared.len() as f32 / SAMPLE_RATE_HZ as f32;
        let max_tokens = ((duration_sec * 6.5).ceil() as usize)
            .max(1)
            .min(self.config.max_seq_len);
        let text = self.decode_utterance(&mut state, max_tokens, &mut timers)?;
        tracing::debug!(
            tokens = timers.tokens_generated,
            "Moonshine decode finished"
        );
        Ok((text, timers))
    }
}

fn beam_norm_score(score: f32, len: usize) -> f32 {
    let lp = ((5.0 + len as f32) / 6.0).powf(BEAM_LENGTH_PENALTY);
    score / lp
}

fn should_run_beam_pass(token_count: usize, sum_lp: f32) -> bool {
    token_count > 0
        && token_count <= BEAM_MAX_TOKENS
        && (sum_lp / token_count as f32) < BEAM_TRIGGER_MEAN_LP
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

fn top_k_log_probs(logits: &[f32], k: usize) -> Vec<(usize, f32)> {
    let Some((_, best_val)) = argmax_f32_unrolled(logits) else {
        return Vec::new();
    };
    if !best_val.is_finite() {
        return Vec::new();
    }
    let mut top: Vec<(usize, f32)> = Vec::with_capacity(k + 1);
    for (i, &v) in logits.iter().enumerate() {
        if top.len() < k || v > top[top.len() - 1].1 {
            let pos = top.iter().position(|&(_, s)| v > s).unwrap_or(top.len());
            top.insert(pos, (i, v));
            if top.len() > k {
                top.pop();
            }
        }
    }
    let cutoff = best_val - LOG_SOFTMAX_CUTOFF;
    let mut sum = 0.0f64;
    for &v in logits {
        if v >= cutoff {
            sum += f64::from(v - best_val).exp();
        }
    }
    let lse = f64::from(best_val) + sum.ln();
    top.into_iter()
        .map(|(i, v)| (i, (f64::from(v) - lse) as f32))
        .collect()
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

/// Applies gentle clamped gain only to genuinely quiet speech (`rms < 0.020`, `peak < 0.25`)
/// so distant microphones recover accuracy while normal-level speech stays bit-identical.
fn boost_quiet_speech(samples: &mut [f32]) {
    if samples.is_empty() {
        return;
    }
    let mut peak = 0.0f32;
    let mut sum_sq = 0.0f64;
    for &s in samples.iter() {
        if !s.is_finite() {
            continue;
        }
        let a = s.abs();
        if a > peak {
            peak = a;
        }
        sum_sq += f64::from(s) * f64::from(s);
    }
    let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
    if !((QUIET_BOOST_MIN_RMS..QUIET_BOOST_MAX_RMS).contains(&rms)
        && peak > 0.0
        && peak < QUIET_BOOST_MAX_PEAK)
    {
        return;
    }
    let gain = (QUIET_BOOST_TARGET_RMS / rms)
        .min(QUIET_BOOST_MAX_GAIN)
        .min(0.9 / peak);
    if gain <= 1.0 {
        return;
    }
    for s in samples.iter_mut() {
        *s = (*s * gain).clamp(-1.0, 1.0);
    }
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

struct StreamHpf80Hz {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl StreamHpf80Hz {
    fn new() -> Self {
        let w0 = 2.0 * std::f64::consts::PI * 80.0 / f64::from(SAMPLE_RATE_HZ);
        let alpha = w0.sin() / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let c = w0.cos();
        let a0 = 1.0 + alpha;
        let b0 = ((1.0 + c) * 0.5) / a0;
        let b1 = -(1.0 + c) / a0;
        Self {
            b0,
            b1,
            b2: b0,
            a1: (-2.0 * c) / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    #[inline]
    fn process(&mut self, sample: f32) -> f32 {
        if !sample.is_finite() {
            return 0.0;
        }
        let x = f64::from(sample);
        let y = self.b0 * x + self.z1;
        let next_z1 = self.b1 * x - self.a1 * y + self.z2;
        let next_z2 = self.b2 * x - self.a2 * y;
        if y.is_finite() && next_z1.is_finite() && next_z2.is_finite() {
            self.z1 = next_z1;
            self.z2 = next_z2;
            (y as f32).clamp(-1.0, 1.0)
        } else {
            self.reset();
            0.0
        }
    }
}

/// Removes DC offset and sub-80 Hz rumble (fan/desk hum) from 16 kHz offline audio via a
/// Direct Form II Transposed 2nd-order Butterworth high-pass filter.
fn apply_high_pass_80hz(samples: &[f32]) -> Vec<f32> {
    let mut hpf = StreamHpf80Hz::new();
    let mut out = Vec::with_capacity(samples.len());
    for &sample in samples {
        out.push(hpf.process(sample));
    }
    out
}

fn is_below_speech_floor(sample_count: usize, peak: f32, rms: f32) -> bool {
    !peak.is_finite()
        || !rms.is_finite()
        || sample_count < MIN_SPEECH_SAMPLES
        || peak < SILENCE_PEAK_THRESHOLD
        || (rms < SILENCE_RMS_THRESHOLD && peak < QUIET_SPEECH_PEAK_THRESHOLD)
}

fn audio_is_silent(samples: &[f32]) -> bool {
    if samples.len() < MIN_SPEECH_SAMPLES {
        return true;
    }
    let mut peak = 0.0f32;
    let mut sum_sq = 0.0f64;
    for &sample in samples {
        if !sample.is_finite() {
            continue;
        }
        let magnitude = sample.abs();
        if magnitude > peak {
            peak = magnitude;
        }
        sum_sq += f64::from(sample) * f64::from(sample);
    }
    let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
    is_below_speech_floor(samples.len(), peak, rms)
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

/// Updates a channel-major `[1, channels, width]` causal conv history buffer when Moonshine's
/// frontend returns fewer than `width` columns on a short tail chunk (e.g. `[1, 1536, 3]`).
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
    engine: Mutex<StreamingEngine>,
}

impl LocalMoonshineStt {
    /// Loads `moonshine-medium-streaming-en` strictly on the CPU execution provider.
    ///
    /// Concurrent or repeated loads for the same model directory and thread count share one
    /// warmed engine so startup preload, `[F2]`, and `[F7]` cannot duplicate ~340 MB of ORT state.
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
        let stt = Arc::new(Self {
            model_dir: model_dir.to_path_buf(),
            threads,
            engine: Mutex::new(engine),
        });
        *cache = Some((cache_key, threads, Arc::clone(&stt)));
        Ok(stt)
    }

    /// Returns the filesystem path from which the model was loaded.
    #[must_use]
    pub fn model_dir(&self) -> &Path {
        &self.model_dir
    }

    /// Returns the intra-op CPU thread budget configured for ORT inference.
    #[must_use]
    pub const fn threads(&self) -> usize {
        self.threads
    }

    /// Transcribes a RIFF/WAVE PCM16 buffer (`16000 Hz`) strictly on CPU and returns clean text.
    pub fn transcribe_wav(&self, wav_bytes: &[u8]) -> Result<String, IntelligenceError> {
        Ok(self.transcribe_wav_with_stats(wav_bytes)?.transcript)
    }

    /// Transcribes raw `16000 Hz` mono float audio samples strictly on CPU.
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
        if audio_is_silent(samples_f32) {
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
            });
        }

        let started = Instant::now();
        let mut engine =
            self.engine
                .lock()
                .map_err(|_| IntelligenceError::ProviderUnavailable {
                    detail: "Moonshine engine mutex poisoned".to_string(),
                })?;
        let (transcript, timers) = engine.transcribe_samples(samples_f32, apply_hpf)?;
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
        })
    }

    /// Transcribes a RIFF/WAVE PCM16 buffer (`16000 Hz`) and reports timing metrics.
    pub fn transcribe_wav_with_stats(
        &self,
        wav_bytes: &[u8],
    ) -> Result<LocalTranscriptionStats, IntelligenceError> {
        let decoded = decode_pcm16_wav_to_f32(wav_bytes)?;
        self.transcribe_f32_inner(&decoded.samples_f32, true)
    }

    /// Transcribes a RIFF/WAVE PCM16 buffer already high-pass filtered at 80 Hz (e.g. `MicRecorder`).
    pub fn transcribe_wav_prefiltered_with_stats(
        &self,
        wav_bytes: &[u8],
    ) -> Result<LocalTranscriptionStats, IntelligenceError> {
        let decoded = decode_pcm16_wav_to_f32(wav_bytes)?;
        self.transcribe_f32_inner(&decoded.samples_f32, false)
    }

    /// Begins an incremental streaming recognition session that runs `frontend`,
    /// `encoder`, and `adapter` progressively while audio arrives so post-speech latency
    /// collapses to the tail chunk plus fast `decoder_kv` token emission.
    pub fn start_stream(self: &Arc<Self>) -> Result<MoonshineStreamSession, IntelligenceError> {
        self.start_stream_inner(true)
    }

    /// Begins a streaming session for samples already high-pass filtered at 80 Hz (e.g. `MicRecorder`),
    /// avoiding a duplicate 2nd-order Butterworth pass that hurts `test.other` WER.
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
            pending: Vec::with_capacity(CHUNK_SIZE * 2),
            total_samples: 0,
            sum_sq: 0.0,
            max_abs: 0.0,
            timers: StageTimersUs::default(),
            finish_tail_ms: 0,
        })
    }
}

/// Incremental streaming Moonshine recognition handle overlapping acoustic encoding with speech.
pub struct MoonshineStreamSession {
    stt: Arc<LocalMoonshineStt>,
    state: StreamingState,
    hpf: Option<StreamHpf80Hz>,
    pending: Vec<f32>,
    total_samples: usize,
    sum_sq: f64,
    max_abs: f32,
    timers: StageTimersUs,
    finish_tail_ms: u64,
}

impl MoonshineStreamSession {
    /// Appends 16 kHz mono float samples and processes full chunks (`1280` samples / `80 ms`)
    /// plus bounded-lookahead incremental encoder windows while speech is in progress.
    pub fn push_samples(&mut self, samples: &[f32]) -> Result<(), IntelligenceError> {
        if samples.is_empty() {
            return Ok(());
        }
        self.pending.reserve(samples.len());
        for &raw in samples {
            let s = if let Some(hpf) = self.hpf.as_mut() {
                hpf.process(raw)
            } else if raw.is_finite() {
                raw.clamp(-1.0, 1.0)
            } else {
                0.0
            };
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
        // Always drain already-processed chunks so a later failure never duplicates audio.
        if offset > 0 {
            self.pending.drain(..offset);
        }
        if let Some(err) = chunk_err {
            return Err(err);
        }
        engine.encode_window(&mut self.state, false, &mut self.timers)?;
        Ok(())
    }

    /// Resets accumulated streaming state cleanly for reuse across utterances without reallocation.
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
        self.pending.clear();
        self.total_samples = 0;
        self.sum_sq = 0.0;
        self.max_abs = 0.0;
        self.timers = StageTimersUs::default();
        self.finish_tail_ms = 0;
        Ok(())
    }

    /// Flushes remaining tail audio, builds cross-KV, decodes final tokens, and reports metrics
    /// where `inference_ms` measures ONLY the post-speech finalization wall latency!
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
                cross_kv_ms: 0,
                decoder_ms: 0,
                tokens_generated: 0,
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
        engine.encode_window(&mut self.state, true, &mut self.timers)?;
        let duration_sec = self.total_samples as f32 / SAMPLE_RATE_HZ as f32;
        let max_tokens = ((duration_sec * 6.5).ceil() as usize)
            .max(1)
            .min(engine.config.max_seq_len);
        let transcript = engine.decode_utterance(&mut self.state, max_tokens, &mut self.timers)?;
        self.finish_tail_ms = finish_started.elapsed().as_millis() as u64;

        Ok(LocalTranscriptionStats {
            transcript,
            audio_duration_ms: duration_ms,
            inference_ms: self.finish_tail_ms,
            threads_used: self.stt.threads,
            frontend_ms: self.timers.frontend_us / 1000,
            encoder_ms: self.timers.encoder_us / 1000,
            adapter_ms: self.timers.adapter_us / 1000,
            cross_kv_ms: self.timers.cross_kv_us / 1000,
            decoder_ms: self.timers.decoder_us / 1000,
            tokens_generated: self.timers.tokens_generated,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_gate_rejects_quiet_noise_and_short_clips_but_accepts_speech_level_audio() {
        let quiet_noise = vec![0.0005f32; 16_000];
        assert!(audio_is_silent(&quiet_noise));
        assert!(audio_is_silent(&vec![0.0f32; 320]));
        let speech = vec![0.08f32; 16_000];
        assert!(!audio_is_silent(&speech));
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
    #[ignore = "benchmarks local Moonshine streaming, batch frontend, and thread scaling"]
    fn benchmark_streaming_and_batch_frontend() -> Result<(), Box<dyn std::error::Error>> {
        let model_dir = resolve_moonshine_model_dir(None);
        if !missing_moonshine_model_files(&model_dir).is_empty() {
            return Ok(());
        }
        let Ok(wav_path) = std::env::var("SEADIVE_TEST_WAV") else {
            return Ok(());
        };
        let Ok(wav) = fs::read(Path::new(&wav_path)) else {
            return Ok(());
        };
        let decoded = decode_pcm16_wav_to_f32(&wav)?;
        let t_load = Instant::now();
        let stt = LocalMoonshineStt::load_cpu(&model_dir, recommended_cpu_threads())?;
        eprintln!("PARALLEL_LOAD_MS: {}", t_load.elapsed().as_millis());

        // 1. Warmup + baseline chunk-by-1280 offline batch
        let _ = stt.transcribe_f32_with_stats(&decoded.samples_f32)?;
        let batch_stats = stt.transcribe_f32_with_stats(&decoded.samples_f32)?;
        eprintln!("BATCH_WARM_1280: {batch_stats:?}");

        // 2. Test whether frontend accepts large batch chunk (whole utterance in 1 frontend call)
        {
            let mut engine = stt
                .engine
                .lock()
                .map_err(|_| "moonshine engine lock poisoned")?;
            let mut t_big = StageTimersUs::default();
            let mut state_big = StreamingState::new(&engine.config);
            let t0 = Instant::now();
            engine.process_audio_chunk(&mut state_big, &decoded.samples_f32, &mut t_big)?;
            engine.encode_window(&mut state_big, true, &mut t_big)?;
            let big_text = engine.decode_utterance(&mut state_big, 64, &mut t_big)?;
            let total_ms = t0.elapsed().as_millis();
            eprintln!(
                "SINGLE_SHOT_FRONTEND: total_ms={total_ms} timers={t_big:?} text={big_text:?}"
            );
        }

        // 3. Test live incremental MoonshineStreamSession (80ms packets arriving in real time)
        let mut stream = stt.start_stream()?;
        for chunk in decoded.samples_f32.chunks(CHUNK_SIZE) {
            stream.push_samples(chunk)?;
        }
        let stream_stats = stream.finish()?;
        eprintln!("STREAM_POST_SPEECH: {stream_stats:?}");
        assert_eq!(stream_stats.transcript, batch_stats.transcript);
        Ok(())
    }

    #[test]
    fn silence_gate_accepts_quiet_speech_peaks_and_hpf_removes_dc() {
        let mut quiet_speech = vec![0.0f32; 16_000];
        for (i, s) in quiet_speech.iter_mut().enumerate().take(400) {
            let t = i as f32 / 16_000.0;
            *s = 0.007 * (2.0 * std::f32::consts::PI * 300.0 * t).sin();
        }
        assert!(!audio_is_silent(&quiet_speech));

        let dc_signal = vec![0.25f32; 4_000];
        let filtered = apply_high_pass_80hz(&dc_signal);
        assert!(filtered[filtered.len() - 1].abs() < 1e-4);
    }

    #[test]
    #[ignore = "requires local Moonshine model"]
    fn load_cpu_reuses_shared_engine_for_same_model_and_threads()
    -> Result<(), Box<dyn std::error::Error>> {
        let model_dir = resolve_moonshine_model_dir(None);
        if !missing_moonshine_model_files(&model_dir).is_empty() {
            return Ok(());
        }
        let first = LocalMoonshineStt::load_cpu(&model_dir, 3)?;
        let second = LocalMoonshineStt::load_cpu(&model_dir, 3)?;
        assert!(
            Arc::ptr_eq(&first, &second),
            "same model+threads must reuse the warmed Moonshine engine"
        );
        Ok(())
    }

    #[test]
    #[ignore = "compares streaming vs batch transcripts across arbitrary chunk sizes on local model"]
    fn streaming_matches_batch_across_subframe_and_tail_chunk_sizes()
    -> Result<(), Box<dyn std::error::Error>> {
        let model_dir = resolve_moonshine_model_dir(None);
        if !missing_moonshine_model_files(&model_dir).is_empty() {
            return Ok(());
        }
        let Ok(wav_path) = std::env::var("SEADIVE_TEST_WAV") else {
            return Ok(());
        };
        let Ok(wav) = fs::read(&wav_path) else {
            return Ok(());
        };
        let decoded = decode_pcm16_wav_to_f32(&wav)?;
        let model_dir = resolve_moonshine_model_dir(None);
        let stt = LocalMoonshineStt::load_cpu(&model_dir, 2)?;
        let batch = stt.transcribe_f32_with_stats(&decoded.samples_f32)?;
        eprintln!("BATCH={:?}", batch.transcript);
        for chunk_size in [13usize, 40, 79, 80, 81, 160, 333, 512, 1000, 1279] {
            let mut stream = stt.start_stream()?;
            for chunk in decoded.samples_f32.chunks(chunk_size) {
                stream.push_samples(chunk)?;
            }
            let stats = stream.finish()?;
            eprintln!("chunk_size={chunk_size} => {:?}", stats.transcript);
            assert_eq!(
                stats.transcript, batch.transcript,
                "chunk_size={chunk_size} diverged from batch transcript"
            );
        }
        Ok(())
    }

    #[test]
    #[ignore = "compares streaming tail chunking against single-shot frontend state on local model"]
    fn streaming_tail_chunks_match_single_shot_frontend_state()
    -> Result<(), Box<dyn std::error::Error>> {
        let model_dir = resolve_moonshine_model_dir(None);
        if !missing_moonshine_model_files(&model_dir).is_empty() {
            return Ok(());
        }
        let stt = LocalMoonshineStt::load_cpu(&model_dir, 2)?;
        let mut audio = vec![0.0f32; 2560];
        for (i, s) in audio.iter_mut().enumerate() {
            let t = i as f32 / SAMPLE_RATE_HZ as f32;
            *s = 0.08 * (2.0 * std::f32::consts::PI * 220.0 * t).sin();
        }
        let mut engine = stt
            .engine
            .lock()
            .map_err(|_| "moonshine engine lock poisoned")?;
        let mut timers = StageTimersUs::default();
        for total in [1296usize, 1336, 1376, 1480, 1600, 1760, 1792, 2560] {
            let mut ref_state = StreamingState::new(&engine.config);
            engine.process_audio_chunk(&mut ref_state, &audio[..total], &mut timers)?;
            let mut stream_state = StreamingState::new(&engine.config);
            for chunk in audio[..total].chunks(CHUNK_SIZE) {
                engine.process_audio_chunk(&mut stream_state, chunk, &mut timers)?;
            }
            assert_eq!(
                stream_state.accumulated_feature_count, ref_state.accumulated_feature_count,
                "total={total}: production 1280-sample chunking must match single-shot feature count"
            );
            assert_eq!(
                stream_state.accumulated_features.len(),
                ref_state.accumulated_features.len()
            );
            let max_diff = ref_state
                .accumulated_features
                .iter()
                .zip(&stream_state.accumulated_features)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_diff < 1e-4,
                "total={total}: production streaming tail diverged from single-shot: {max_diff}"
            );
        }
        Ok(())
    }

    #[test]
    fn update_conv_buffer_shifts_short_channel_major_outputs_right() {
        // 2 channels, width 4: existing history per channel.
        let mut dst = vec![1.0, 2.0, 3.0, 4.0, 10.0, 20.0, 30.0, 40.0];
        // Short output [1, 2, 3]: 3 new columns per channel.
        let short = [5.0, 6.0, 7.0, 50.0, 60.0, 70.0];
        let res = update_conv_buffer(&short, &[1, 2, 3], 2, 4, &mut dst, "conv2_buffer_out");
        assert!(res.is_ok());
        assert_eq!(dst, vec![4.0, 5.0, 6.0, 7.0, 40.0, 50.0, 60.0, 70.0]);

        // Reject mismatched channel shape cleanly.
        let bad = update_conv_buffer(&short, &[1, 3, 2], 2, 4, &mut dst, "conv2_buffer_out");
        assert!(bad.is_err());

        // Full [1, 2, 4] replaces all columns directly.
        let full = [11.0, 12.0, 13.0, 14.0, 21.0, 22.0, 23.0, 24.0];
        assert!(update_conv_buffer(&full, &[1, 2, 4], 2, 4, &mut dst, "conv2_buffer_out").is_ok());
        assert_eq!(dst, full);
    }

    #[test]
    #[ignore = "reproduces Moonshine frontend short-tail conv2_buffer_out failure on local model"]
    fn streaming_finish_handles_short_and_subframe_tails() -> Result<(), Box<dyn std::error::Error>>
    {
        let model_dir = resolve_moonshine_model_dir(None);
        if !missing_moonshine_model_files(&model_dir).is_empty() {
            return Ok(());
        }
        let stt = LocalMoonshineStt::load_cpu(&model_dir, 2)?;

        // Multiple of 512 (Hands-Free VAD chunk size) where total % 1280 leaves short tails:
        // 3072 -> pending 512 (conv2_buffer_out [1,1536,3] = 4608 < 6144)
        // 2816 -> pending 256 (conv1 [1,768,3], conv2 [1,1536,2])
        // 2640 -> pending 80  (conv1 [1,768,1], conv2 [1,1536,1])
        // 2600 -> pending 40  (< 80 samples subframe buffered without /Conv crash)
        for total_samples in [3072usize, 2600, 2640, 2816, 4096, 512 * 10 + 512] {
            let mut audio = vec![0.0f32; total_samples];
            for (i, s) in audio.iter_mut().enumerate() {
                let t = i as f32 / SAMPLE_RATE_HZ as f32;
                *s = 0.08 * (2.0 * std::f32::consts::PI * 220.0 * t).sin();
            }
            let mut stream = stt.start_stream()?;
            for chunk in audio.chunks(512) {
                stream.push_samples(chunk)?;
            }
            let _stats = stream.finish().map_err(|e| {
                format!("stream.finish() failed for total_samples={total_samples}: {e}")
            })?;
        }

        // Verify mid-stream short chunk (480 samples = 6 * 80, exact frame multiple with conv2=[1,1536,3])
        // yields identical frontend features to single-shot!
        let mut audio = vec![0.0f32; 1280 + 480 + 1280];
        for (i, s) in audio.iter_mut().enumerate() {
            let t = i as f32 / SAMPLE_RATE_HZ as f32;
            *s = 0.08 * (2.0 * std::f32::consts::PI * 220.0 * t).sin();
        }
        let mut engine = stt
            .engine
            .lock()
            .map_err(|_| "moonshine engine lock poisoned")?;
        let mut timers = StageTimersUs::default();
        let mut ref_state = StreamingState::new(&engine.config);
        engine.process_audio_chunk(&mut ref_state, &audio, &mut timers)?;

        let mut split_state = StreamingState::new(&engine.config);
        engine.process_audio_chunk(&mut split_state, &audio[..1280], &mut timers)?;
        engine.process_audio_chunk(&mut split_state, &audio[1280..1760], &mut timers)?;
        let mut ref_mid = StreamingState::new(&engine.config);
        engine.process_audio_chunk(&mut ref_mid, &audio[..1760], &mut timers)?;
        let c1_diff = split_state
            .conv1_buffer
            .iter()
            .zip(&ref_mid.conv1_buffer)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        let c2_diff = split_state
            .conv2_buffer
            .iter()
            .zip(&ref_mid.conv2_buffer)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(c1_diff < 1e-6, "conv1_buffer diverged: {c1_diff}");
        assert!(c2_diff < 1e-6, "conv2_buffer diverged: {c2_diff}");
        engine.process_audio_chunk(&mut split_state, &audio[1760..], &mut timers)?;
        engine.process_audio_chunk(&mut ref_mid, &audio[1760..], &mut timers)?;
        let split_vs_ref_mid = split_state
            .accumulated_features
            .iter()
            .zip(&ref_mid.accumulated_features)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            split_vs_ref_mid < 1e-6,
            "update_conv_buffer diverged from exact [1,C,4] state: {split_vs_ref_mid}"
        );
        // The short-chunk features themselves also match full single-shot up to the chunk boundary.
        let tail_frames = split_state.accumulated_feature_count as usize;
        assert_eq!(tail_frames, ref_state.accumulated_feature_count as usize);
        let prefix_elems = 6 * engine.config.encoder_dim;
        let prefix_diff = split_state.accumulated_features[..prefix_elems]
            .iter()
            .zip(&ref_state.accumulated_features[..prefix_elems])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            prefix_diff < 1e-4,
            "short-chunk emitted features diverged from single-shot: {prefix_diff}"
        );
        Ok(())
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
    fn missing_files_rejects_empty_and_truncated_assets() {
        let dir = std::env::temp_dir().join(format!(
            "seadive-stt-trunc-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::create_dir_all(&dir);
        // Empty / 1-byte files must be flagged as missing so truncated downloads re-fetch cleanly.
        for name in DOWNLOAD_MODEL_FILES {
            let _ = fs::write(dir.join(name), b"x");
        }
        let missing = missing_moonshine_model_files(&dir);
        assert!(
            missing.contains(&"encoder.ort".to_string())
                && missing.contains(&"decoder_kv.ort".to_string())
                && missing.contains(&"frontend.weights.ort".to_string()),
            "expected truncated files to be rejected, got: {missing:?}"
        );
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
    fn log_prob_pruned_and_beam_gate_match_reference() {
        let logits = [0.0f32, 0.0, -25.0, 0.0];
        let best = 0.0f32;
        let expected = -((3.0f64).ln() as f32);
        let got = top_log_prob_pruned(&logits, best);
        assert!((got - expected).abs() < 1e-5);
        assert_eq!(top_k_log_probs(&logits, 2).len(), 2);
        assert!(should_run_beam_pass(22, -0.20 * 22.0));
        assert!(!should_run_beam_pass(22, -0.05 * 22.0));
        assert!(!should_run_beam_pass(65, -0.30 * 65.0));
        assert!(!should_run_beam_pass(0, -1.0));
        assert!(beam_norm_score(-1.0, 10) > beam_norm_score(-1.0, 5));
    }
}
