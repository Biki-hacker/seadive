//! Streaming CPU Silero VAD ONNX (`2.10 MiB`) & utterance segmenter for `[F7]` Hands-Free mode.

use std::path::{Path, PathBuf};

use ort::inputs;
use ort::session::Session;
use ort::value::TensorRef;
use seadive_runtime::CancelToken;

use crate::error::IntelligenceError;
use crate::som::{
    default_model_asset_path, download_binary_asset_verified, is_valid_model_file,
    resolve_model_asset_path,
};
use crate::stt::{load_cpu_session_file_mode, ort_cpu_environment, ort_err};

/// Pinned Silero VAD v6.3 16 kHz opset-15 ONNX release URL (`1,250,932` bytes / `1.19 MiB`).
/// Contains zero `If` control-flow nodes and cuts median end-of-speech delay near zero.
pub const SILERO_VAD_DOWNLOAD_URL: &str = "https://raw.githubusercontent.com/snakers4/silero-vad/v6.3/src/silero_vad/data/silero_vad_16k_op15.onnx";

/// Pinned SHA-256 hex digest for Silero VAD v6.3 `silero_vad_16k_op15.onnx`.
pub const SILERO_VAD_SHA256: &str =
    "59892301a48e373121ff29ef512598b4e5ff7ebba1a461e05d490fb3c21b354b";

/// Subdirectory under `<data_dir>/models/` storing `silero_vad_16k_op15.onnx`.
pub const SILERO_VAD_MODEL_DIR_NAME: &str = "silero-vad";

/// Canonical ONNX filename for pinned Silero VAD v6.3 16 kHz opset-15.
pub const SILERO_VAD_MODEL_FILENAME: &str = "silero_vad_16k_op15.onnx";

/// Minimum plausible byte size for a valid `silero_vad_16k_op15.onnx` download (`1.19 MiB` real).
pub const SILERO_VAD_MIN_BYTES: u64 = 1_000_000;

/// Audio chunk length expected by 16 kHz Silero VAD (`32 ms` = `512` samples).
pub const VAD_CHUNK_SAMPLES: usize = 512;

const VAD_CONTEXT_SAMPLES: usize = 64;
const VAD_SAMPLE_RATE_HZ: i64 = 16_000;
const VAD_STATE_LEN: usize = 2 * 128;

/// Output event from [`VoiceActivityTracker`].
#[derive(Debug, Clone, PartialEq)]
pub enum VadEvent {
    SpeechStart,
    UtteranceComplete(Vec<f32>),
}

/// Pure-Rust utterance state machine (zero-alloc flat pre-speech ring buffer, onset hysteresis, trailing silence flush).
pub struct VoiceActivityTracker {
    speech_threshold: f32,
    exit_threshold: f32,
    onset_frames: usize,
    silence_frames: usize,
    pre_roll_frames: usize,
    /// Flat contiguous ring buffer storing up to `pre_roll_frames` fixed-size chunks.
    pre_roll_buf: Vec<f32>,
    pre_roll_lens: Vec<usize>,
    pre_roll_head: usize,
    pre_roll_count: usize,
    pre_roll_frame_cap: usize,
    onset_buf: Vec<f32>,
    active_samples: Vec<f32>,
    in_speech: bool,
    consecutive_speech: usize,
    consecutive_silence: usize,
    active_frames: usize,
    max_speech_frames: usize,
}

impl VoiceActivityTracker {
    /// Creates a 16 kHz `512`-sample (`32 ms`) chunk tracker.
    #[must_use]
    pub fn new(
        speech_threshold: f32,
        onset_frames: usize,
        silence_frames: usize,
        pre_roll_frames: usize,
    ) -> Self {
        let frame_cap = VAD_CHUNK_SAMPLES;
        Self {
            speech_threshold,
            exit_threshold: speech_threshold,
            onset_frames: onset_frames.max(1),
            silence_frames: silence_frames.max(1),
            pre_roll_frames,
            pre_roll_buf: vec![0.0; pre_roll_frames.saturating_mul(frame_cap)],
            pre_roll_lens: vec![0; pre_roll_frames],
            pre_roll_head: 0,
            pre_roll_count: 0,
            pre_roll_frame_cap: frame_cap,
            onset_buf: Vec::with_capacity(onset_frames.max(1) * frame_cap),
            active_samples: Vec::with_capacity(16_000 * 4),
            in_speech: false,
            consecutive_speech: 0,
            consecutive_silence: 0,
            active_frames: 0,
            // Safety cap (~30.7 s @ 32 ms/frame) so sustained noise cannot grow memory unboundedly.
            max_speech_frames: 960,
        }
    }

    /// Configures dual-threshold hysteresis (`exit_threshold <= speech_threshold`) so quiet
    /// trailing syllables and unvoiced consonants keep an active utterance open.
    #[must_use]
    pub fn with_exit_threshold(mut self, exit_threshold: f32) -> Self {
        let upper = if self.speech_threshold.is_finite() {
            self.speech_threshold.max(0.0)
        } else {
            0.5
        };
        let exit = if exit_threshold.is_finite() {
            exit_threshold
        } else {
            upper
        };
        self.exit_threshold = exit.clamp(0.0, upper);
        self
    }

    /// Feeds one audio frame and its VAD speech probability, returning any edge event.
    pub fn push_frame(&mut self, samples: &[f32], speech_prob: f32) -> Option<VadEvent> {
        let threshold = if self.in_speech {
            self.exit_threshold
        } else {
            self.speech_threshold
        };
        let is_speech = speech_prob >= threshold;

        if !self.in_speech {
            if is_speech {
                self.consecutive_speech += 1;
                self.onset_buf.extend_from_slice(samples);
                if self.consecutive_speech >= self.onset_frames {
                    self.in_speech = true;
                    self.consecutive_silence = 0;
                    self.active_frames = self.onset_frames;
                    self.active_samples.clear();
                    self.drain_pre_roll_into_active();
                    self.active_samples.extend_from_slice(&self.onset_buf);
                    self.onset_buf.clear();
                    return Some(VadEvent::SpeechStart);
                }
                return None;
            }

            // Failed onset candidates become normal pre-roll history without reallocating `onset_buf`.
            self.consecutive_speech = 0;
            if !self.onset_buf.is_empty() {
                let mut onset = std::mem::take(&mut self.onset_buf);
                if self.pre_roll_frames > 0 {
                    let step = self.pre_roll_frame_cap.max(1);
                    let mut idx = 0usize;
                    while idx < onset.len() {
                        let end = (idx + step).min(onset.len());
                        self.push_pre_roll_slice(&onset[idx..end]);
                        idx = end;
                    }
                }
                onset.clear();
                self.onset_buf = onset;
            }
            self.push_pre_roll_slice(samples);
            return None;
        }

        self.active_samples.extend_from_slice(samples);
        self.active_frames = self.active_frames.saturating_add(1);
        if self.active_frames >= self.max_speech_frames {
            let completed = std::mem::take(&mut self.active_samples);
            self.active_frames = 0;
            self.reset();
            return Some(VadEvent::UtteranceComplete(completed));
        }
        if is_speech {
            self.consecutive_silence = 0;
            None
        } else {
            self.consecutive_silence += 1;
            if self.consecutive_silence >= self.silence_frames {
                let completed = std::mem::take(&mut self.active_samples);
                self.active_frames = 0;
                self.reset();
                return Some(VadEvent::UtteranceComplete(completed));
            }
            None
        }
    }

    /// Returns the number of consecutive trailing silent frames observed during active speech.
    #[must_use]
    pub const fn consecutive_silence_frames(&self) -> usize {
        self.consecutive_silence
    }

    fn drain_pre_roll_into_active(&mut self) {
        if self.pre_roll_frames == 0 || self.pre_roll_count == 0 {
            return;
        }
        let start_slot = (self.pre_roll_head + self.pre_roll_frames - self.pre_roll_count)
            % self.pre_roll_frames;
        for i in 0..self.pre_roll_count {
            let slot = (start_slot + i) % self.pre_roll_frames;
            let len = self.pre_roll_lens[slot];
            let base = slot * self.pre_roll_frame_cap;
            self.active_samples
                .extend_from_slice(&self.pre_roll_buf[base..base + len]);
        }
        self.pre_roll_count = 0;
        self.pre_roll_head = 0;
    }

    fn push_pre_roll_slice(&mut self, samples: &[f32]) {
        if self.pre_roll_frames == 0 {
            return;
        }
        if samples.len() > self.pre_roll_frame_cap {
            // Retain existing pre-roll frames by repacking them into the wider stride.
            let old_cap = self.pre_roll_frame_cap;
            let new_cap = samples.len();
            let mut next_buf = vec![0.0f32; self.pre_roll_frames * new_cap];
            for i in 0..self.pre_roll_count {
                let src_slot = (self.pre_roll_head + self.pre_roll_frames - self.pre_roll_count
                    + i)
                    % self.pre_roll_frames;
                let len = self.pre_roll_lens[src_slot].min(old_cap);
                let src_base = src_slot * old_cap;
                let dst_base = i * new_cap;
                next_buf[dst_base..dst_base + len]
                    .copy_from_slice(&self.pre_roll_buf[src_base..src_base + len]);
                self.pre_roll_lens[i] = len;
            }
            self.pre_roll_buf = next_buf;
            self.pre_roll_frame_cap = new_cap;
            self.pre_roll_head = self.pre_roll_count % self.pre_roll_frames;
        }
        let slot = self.pre_roll_head;
        let base = slot * self.pre_roll_frame_cap;
        self.pre_roll_buf[base..base + samples.len()].copy_from_slice(samples);
        self.pre_roll_lens[slot] = samples.len();
        self.pre_roll_head = (slot + 1) % self.pre_roll_frames;
        if self.pre_roll_count < self.pre_roll_frames {
            self.pre_roll_count += 1;
        }
    }

    /// Returns `true` while currently inside an active utterance.
    #[must_use]
    pub const fn is_in_speech(&self) -> bool {
        self.in_speech
    }

    /// Returns accumulated samples for the active utterance (including pre-roll + onset frames).
    #[must_use]
    pub fn active_samples_slice(&self) -> &[f32] {
        &self.active_samples
    }

    /// Drops buffered state cleanly on pause/reset without discarding pre-allocated buffers.
    pub fn reset(&mut self) {
        self.pre_roll_head = 0;
        self.pre_roll_count = 0;
        self.onset_buf.clear();
        self.active_samples.clear();
        self.in_speech = false;
        self.consecutive_speech = 0;
        self.consecutive_silence = 0;
    }
}

/// CPU-only Silero VAD v5/v6 ONNX runner holding recurrent LSTM state across `32 ms` frames.
pub struct SileroVadSession {
    session: Session,
    state: Vec<f32>,
    context: [f32; VAD_CONTEXT_SAMPLES],
}

impl SileroVadSession {
    /// Loads `silero_vad.onnx` strictly on single-threaded CPU ONNX Runtime.
    pub fn load(model_path: &Path) -> Result<Self, IntelligenceError> {
        if !is_valid_model_file(model_path, SILERO_VAD_MIN_BYTES) {
            return Err(IntelligenceError::ProviderUnavailable {
                detail: format!(
                    "missing or incomplete Silero VAD ONNX at `{}`",
                    model_path.display()
                ),
            });
        }
        let env = ort_cpu_environment()?;
        // Fixed-shape 576-sample graph keeps `memory_pattern(true)` enabled.
        let session = load_cpu_session_file_mode(&env, model_path, 1, true)?;
        Ok(Self {
            session,
            state: vec![0.0; VAD_STATE_LEN],
            context: [0.0; VAD_CONTEXT_SAMPLES],
        })
    }

    /// Resets recurrent acoustic context/state between sessions.
    pub fn reset(&mut self) {
        self.state.fill(0.0);
        self.context.fill(0.0);
    }

    /// Scores speech probability `[0.0, 1.0]` for one `512`-sample (`32 ms`) 16 kHz mono frame.
    pub fn infer_prob(&mut self, samples_512: &[f32]) -> Result<f32, IntelligenceError> {
        if samples_512.len() != VAD_CHUNK_SAMPLES {
            return Err(IntelligenceError::ContextError {
                reason: format!(
                    "Silero VAD expects {VAD_CHUNK_SAMPLES} samples, got {}",
                    samples_512.len()
                ),
            });
        }

        let mut window = [0.0f32; VAD_CONTEXT_SAMPLES + VAD_CHUNK_SAMPLES];
        window[..VAD_CONTEXT_SAMPLES].copy_from_slice(&self.context);
        window[VAD_CONTEXT_SAMPLES..].copy_from_slice(samples_512);

        let sr = VAD_SAMPLE_RATE_HZ;
        let run_inputs = inputs![
            "input" => TensorRef::from_array_view(([1usize, VAD_CONTEXT_SAMPLES + VAD_CHUNK_SAMPLES], &window[..])).map_err(ort_err("silero input"))?,
            "state" => TensorRef::from_array_view(([2usize, 1, 128], self.state.as_slice())).map_err(ort_err("silero state"))?,
            "sr" => TensorRef::from_array_view(([] as [usize; 0], std::slice::from_ref(&sr))).map_err(ort_err("silero sr"))?,
        ];
        let outputs = self
            .session
            .run(run_inputs)
            .map_err(ort_err("silero_vad.run"))?;
        if outputs.len() < 2 {
            return Err(IntelligenceError::InvalidModelResponse {
                reason: format!(
                    "Silero VAD returned {} outputs, expected >= 2",
                    outputs.len()
                ),
            });
        }

        let prob_arr = outputs[0].try_extract_array::<f32>().map_err(|err| {
            IntelligenceError::InvalidModelResponse {
                reason: format!("failed extracting Silero output prob: {err}"),
            }
        })?;
        let prob = prob_arr
            .as_slice()
            .and_then(|s| s.first().copied())
            .ok_or_else(|| IntelligenceError::InvalidModelResponse {
                reason: "Silero VAD prob output was empty or non-contiguous".to_string(),
            })?;
        if !prob.is_finite() {
            return Err(IntelligenceError::InvalidModelResponse {
                reason: "Silero VAD emitted non-finite speech probability".to_string(),
            });
        }

        let next_state = outputs[1].try_extract_array::<f32>().map_err(|err| {
            IntelligenceError::InvalidModelResponse {
                reason: format!("failed extracting Silero next state: {err}"),
            }
        })?;
        let next_slice = next_state
            .as_slice()
            .filter(|s| s.len() == self.state.len())
            .ok_or_else(|| IntelligenceError::InvalidModelResponse {
                reason: "Silero VAD next state was non-contiguous or wrong length".to_string(),
            })?;

        self.state.copy_from_slice(next_slice);
        self.context
            .copy_from_slice(&samples_512[VAD_CHUNK_SAMPLES - VAD_CONTEXT_SAMPLES..]);

        Ok(prob.clamp(0.0, 1.0))
    }
}

/// Returns the default local path for `silero_vad.onnx`.
#[must_use]
pub fn default_silero_vad_model_path(data_dir: Option<&Path>) -> PathBuf {
    default_model_asset_path(
        data_dir,
        SILERO_VAD_MODEL_DIR_NAME,
        SILERO_VAD_MODEL_FILENAME,
    )
}

/// Resolves the Silero VAD ONNX path (`SEADIVE_SILERO_VAD_MODEL` -> `data_dir` -> default).
#[must_use]
pub fn resolve_silero_vad_model_path(data_dir: Option<&Path>) -> PathBuf {
    resolve_model_asset_path(
        "SEADIVE_SILERO_VAD_MODEL",
        data_dir,
        SILERO_VAD_MODEL_DIR_NAME,
        SILERO_VAD_MODEL_FILENAME,
    )
}

/// Downloads pinned Silero VAD v6.3 `silero_vad_16k_op15.onnx` (`1.19 MiB`) atomically with SHA-256 verification.
pub async fn download_silero_vad_model(
    dest_path: &Path,
    cancel: &CancelToken,
) -> Result<PathBuf, IntelligenceError> {
    download_binary_asset_verified(
        SILERO_VAD_DOWNLOAD_URL,
        dest_path,
        SILERO_VAD_MIN_BYTES,
        Some(SILERO_VAD_SHA256),
        "silero_vad_16k_op15",
        cancel,
    )
    .await
}
