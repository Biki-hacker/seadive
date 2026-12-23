//! Streaming audio DSP helpers: 80 Hz HPF, pre-roll-seeded causal speech AGC with soft limiter,
//! silence gating, speech-only token budgeting, and O(1) suffix n-gram repetition breaking.

pub(crate) const SAMPLE_RATE_HZ: u32 = 16_000;
const MIN_SPEECH_SAMPLES: usize = 1_600; // 100 ms at 16 kHz
const SILENCE_PEAK_THRESHOLD: f32 = 1e-4;
const SILENCE_RMS_THRESHOLD: f32 = 0.001; // ~ -60 dBFS
const QUIET_SPEECH_PEAK_THRESHOLD: f32 = 0.004;
const QUIET_BOOST_MIN_RMS: f32 = 0.002;
const QUIET_BOOST_MAX_RMS: f32 = 0.020;
const QUIET_BOOST_MAX_PEAK: f32 = 0.25;
const QUIET_BOOST_TARGET_RMS: f32 = 0.08;
const QUIET_BOOST_MAX_GAIN: f32 = 10.0;

// AGC constants
const AGC_TARGET_RMS: f32 = 0.08; // ~ -22 dBFS (well inside Moonshine sweet spot)
const AGC_MAX_NOISE_FLOOR_AFTER_GAIN: f32 = 0.012_589; // -38 dBFS ceiling for ambient noise
const AGC_MAX_GAIN: f32 = 10.0; // +20 dB cap
const AGC_MIN_GAIN: f32 = 0.5;
const AGC_SOFT_KNEE: f32 = 0.85;
// Maximum upward slew rate: <= 3 dB/sec => 10^(3 / (20 * 16000)) ~= 1.00002158 per sample.
const AGC_UP_MULT_PER_SAMPLE: f32 = 1.000_021_6;
// Fast downward limiter/gain reduction (~5 ms time constant at 16 kHz).
const AGC_DOWN_ALPHA: f32 = 0.012_4;
const AGC_SPEECH_EMA_ALPHA: f32 = 0.15;

/// Direct Form II Transposed 2nd-order Butterworth high-pass filter (`80 Hz` @ `16 kHz`).
pub(crate) struct StreamHpf80Hz {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl StreamHpf80Hz {
    pub(crate) fn new() -> Self {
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

    pub(crate) fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    #[inline]
    pub(crate) fn process(&mut self, sample: f32) -> f32 {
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

/// Removes DC offset and sub-80 Hz rumble from offline 16 kHz audio.
pub(crate) fn apply_high_pass_80hz(samples: &[f32]) -> Vec<f32> {
    let mut hpf = StreamHpf80Hz::new();
    let mut out = Vec::with_capacity(samples.len());
    for &sample in samples {
        out.push(hpf.process(sample));
    }
    out
}

/// Cross-utterance smoothed speaker RMS EMA updated strictly during confirmed speech frames.
#[derive(Debug, Clone, Copy)]
pub struct SpeakerRmsEma {
    ema_rms: f32,
    samples_observed: u32,
}

impl Default for SpeakerRmsEma {
    fn default() -> Self {
        Self::new()
    }
}

impl SpeakerRmsEma {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            ema_rms: 0.0,
            samples_observed: 0,
        }
    }

    /// Updates the speaker RMS EMA only when `vad_prob >= 0.60` (frozen during silence/noise).
    pub fn observe_frame(&mut self, frame: &[f32], vad_prob: f32) {
        if vad_prob < 0.60 || frame.is_empty() {
            return;
        }
        let rms = slice_rms(frame);
        if rms <= 1e-4 || !rms.is_finite() {
            return;
        }
        if self.samples_observed == 0 {
            self.ema_rms = rms;
        } else {
            self.ema_rms = (1.0 - AGC_SPEECH_EMA_ALPHA) * self.ema_rms + AGC_SPEECH_EMA_ALPHA * rms;
        }
        self.samples_observed = self.samples_observed.saturating_add(1);
    }

    /// Returns the smoothed confirmed-speech RMS, if observed.
    #[must_use]
    pub const fn value(&self) -> Option<f32> {
        if self.samples_observed > 0 && self.ema_rms > 0.0 {
            Some(self.ema_rms)
        } else {
            None
        }
    }
}

/// Pre-roll-seeded causal speech AGC with slow upward slew (`<= 3 dB/s`) and fast `tanh` limiter.
#[derive(Debug, Clone, Copy)]
pub struct SpeechAgc {
    enabled: bool,
    current_gain: f32,
    target_gain: f32,
    noise_floor_rms: f32,
}

impl Default for SpeechAgc {
    fn default() -> Self {
        Self::disabled()
    }
}

impl SpeechAgc {
    #[must_use]
    pub const fn disabled() -> Self {
        Self {
            enabled: false,
            current_gain: 1.0,
            target_gain: 1.0,
            noise_floor_rms: 0.0,
        }
    }

    /// Computes initial safe gain from leading noise floor (pre-roll) and speech onset frames,
    /// blended with any cross-utterance speaker RMS EMA.
    #[must_use]
    pub fn from_seed(
        noise_floor_rms: f32,
        onset_rms: f32,
        onset_peak: f32,
        prior_speaker_rms: Option<f32>,
    ) -> Self {
        let noise = if noise_floor_rms.is_finite() {
            noise_floor_rms.max(0.0)
        } else {
            0.0
        };
        let eff_speech_rms = match (onset_rms, prior_speaker_rms) {
            (o, Some(p)) if o.is_finite() && o > QUIET_BOOST_MIN_RMS => 0.65 * o + 0.35 * p,
            (_, Some(p)) if p.is_finite() && p > QUIET_BOOST_MIN_RMS => p,
            (o, _) if o.is_finite() => o,
            _ => 0.0,
        };
        // Normal speech levels stay at unity gain to remain bit-identical on studio mics.
        if eff_speech_rms < QUIET_BOOST_MIN_RMS || eff_speech_rms >= 0.035 {
            return Self {
                enabled: true,
                current_gain: 1.0,
                target_gain: 1.0,
                noise_floor_rms: noise,
            };
        }
        let mut gain = (AGC_TARGET_RMS / eff_speech_rms).clamp(AGC_MIN_GAIN, AGC_MAX_GAIN);
        // Clamp so ambient noise floor never rises above -38 dBFS.
        if noise > 1e-6 {
            gain = gain.min((AGC_MAX_NOISE_FLOOR_AFTER_GAIN / noise).max(1.0));
        }
        // Clamp initial peak below soft-knee limiter ceiling.
        if onset_peak > 1e-5 && onset_peak.is_finite() {
            gain = gain.min((AGC_SOFT_KNEE / onset_peak).max(1.0));
        }
        let gain = gain.max(1.0);
        Self {
            enabled: true,
            current_gain: gain,
            target_gain: gain,
            noise_floor_rms: noise,
        }
    }

    /// Updates target gain using a confirmed speech frame (no-op when disabled or below speech gate).
    pub fn update_target_from_speech(&mut self, speech_rms: f32) {
        if !self.enabled || !speech_rms.is_finite() || speech_rms < QUIET_BOOST_MIN_RMS {
            return;
        }
        if speech_rms >= 0.035 && self.current_gain <= 1.01 {
            self.target_gain = 1.0;
            return;
        }
        let mut next = (AGC_TARGET_RMS / speech_rms).clamp(AGC_MIN_GAIN, AGC_MAX_GAIN);
        if self.noise_floor_rms > 1e-6 {
            next = next.min((AGC_MAX_NOISE_FLOOR_AFTER_GAIN / self.noise_floor_rms).max(1.0));
        }
        self.target_gain = next;
    }

    /// Applies smoothed causal gain and a soft-knee `tanh` limiter above `0.85`.
    #[inline]
    pub fn process_sample(&mut self, sample: f32) -> f32 {
        if !sample.is_finite() {
            return 0.0;
        }
        if !self.enabled {
            return sample.clamp(-1.0, 1.0);
        }
        if self.target_gain > self.current_gain {
            self.current_gain = (self.current_gain * AGC_UP_MULT_PER_SAMPLE).min(self.target_gain);
        } else if self.target_gain < self.current_gain {
            self.current_gain += AGC_DOWN_ALPHA * (self.target_gain - self.current_gain);
        }
        soft_limit_tanh(sample * self.current_gain)
    }

    #[must_use]
    pub const fn gain(&self) -> f32 {
        self.current_gain
    }
}

/// Fast soft-knee limiter mapping values above `0.85` smoothly into `(-1.0, 1.0)`.
#[inline]
pub(crate) fn soft_limit_tanh(x: f32) -> f32 {
    let mag = x.abs();
    if mag <= AGC_SOFT_KNEE {
        return x;
    }
    let headroom = 1.0 - AGC_SOFT_KNEE;
    let compressed = AGC_SOFT_KNEE + headroom * ((mag - AGC_SOFT_KNEE) / headroom).tanh();
    compressed.copysign(x)
}

#[must_use]
pub fn slice_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sum_sq = 0.0f64;
    for &s in samples {
        if s.is_finite() {
            let sf = f64::from(s);
            sum_sq += sf * sf;
        }
    }
    (sum_sq / samples.len() as f64).sqrt() as f32
}

#[must_use]
pub fn slice_peak(samples: &[f32]) -> f32 {
    let mut peak = 0.0f32;
    for &s in samples {
        if s.is_finite() {
            let a = s.abs();
            if a > peak {
                peak = a;
            }
        }
    }
    peak
}

/// Computes quiet-speech boost for offline batch mode (applied AFTER 80 Hz HPF).
pub(crate) fn boost_quiet_speech(samples: &mut [f32]) {
    if samples.is_empty() {
        return;
    }
    let peak = slice_peak(samples);
    let rms = slice_rms(samples);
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
        *s = soft_limit_tanh(*s * gain);
    }
}

pub(crate) fn is_below_speech_floor(sample_count: usize, peak: f32, rms: f32) -> bool {
    !peak.is_finite()
        || !rms.is_finite()
        || sample_count < MIN_SPEECH_SAMPLES
        || peak < SILENCE_PEAK_THRESHOLD
        || (rms < SILENCE_RMS_THRESHOLD && peak < QUIET_SPEECH_PEAK_THRESHOLD)
}

pub(crate) fn audio_is_silent(samples: &[f32]) -> bool {
    if samples.len() < MIN_SPEECH_SAMPLES {
        return true;
    }
    is_below_speech_floor(samples.len(), slice_peak(samples), slice_rms(samples))
}

/// Speech-aware token budget (`max(14, ceil(speech_only_sec * 9.5 + 4)).min(max_seq_len)`).
/// Prevents silent mid-word truncation of technical Windows commands and fast speakers.
#[must_use]
pub fn speech_token_budget(speech_only_samples: usize, max_seq_len: usize) -> usize {
    let speech_sec = speech_only_samples as f32 / SAMPLE_RATE_HZ as f32;
    let computed = ((speech_sec * 9.5 + 4.0).ceil() as usize).max(14);
    computed.min(max_seq_len.max(14))
}

/// O(1) bounded suffix n-gram repetition detector covering periods `p = 1..=8`.
/// Triggers when a period repeats `4` consecutive times for `p = 1`, or `3` consecutive times
/// for `p = 2..=8`. Returns `Some(keep_len)` indicating the prefix length after stripping
/// the redundant repeated tail.
#[must_use]
pub fn detect_ngram_repetition(tokens: &[i64]) -> Option<usize> {
    let len = tokens.len();
    for p in 1..=8usize {
        let reps = if p == 1 { 4 } else { 3 };
        let span = p * reps;
        if len < span {
            continue;
        }
        let base = len - span;
        let pattern = &tokens[base..base + p];
        let mut all_match = true;
        for r in 1..reps {
            if &tokens[base + r * p..base + (r + 1) * p] != pattern {
                all_match = false;
                break;
            }
        }
        if all_match {
            // Keep one canonical occurrence of the repeated phrase, strip the duplicate tail.
            return Some(base + p);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speech_agc_seeds_clamps_noise_floor_and_slews_smoothly() {
        // Quiet speaker (-40 dBFS ~ 0.01) with very quiet room floor (-66 dBFS ~ 0.0005)
        let mut agc = SpeechAgc::from_seed(0.0005, 0.01, 0.04, None);
        assert!(agc.gain() > 5.0 && agc.gain() <= 10.0);

        // Noisy room (-34 dBFS ~ 0.02) clamps gain so noise floor never rises above -38 dBFS.
        let noisy_agc = SpeechAgc::from_seed(0.02, 0.015, 0.05, None);
        assert!((noisy_agc.gain() - 1.0).abs() < 1e-5);

        // Normal speech keeps unity gain.
        let normal_agc = SpeechAgc::from_seed(0.001, 0.08, 0.3, None);
        assert!((normal_agc.gain() - 1.0).abs() < 1e-5);

        // Upward slew rate <= 3 dB/s
        agc.update_target_from_speech(0.005);
        let g0 = agc.gain();
        for _ in 0..16_000 {
            let _ = agc.process_sample(0.01);
        }
        let ratio_db = 20.0 * (agc.gain() / g0).log10();
        assert!(ratio_db <= 3.05, "upward slew exceeded 3 dB/s: {ratio_db}");

        // Soft limiter stays inside (-1, 1) and identity below 0.85
        assert_eq!(soft_limit_tanh(0.5), 0.5);
        let clamped = soft_limit_tanh(2.0);
        assert!(clamped > 0.85 && clamped < 1.0);
        assert_eq!(soft_limit_tanh(-2.0), -clamped);
    }

    #[test]
    fn speaker_rms_ema_ignores_silence_and_updates_on_speech() {
        let mut ema = SpeakerRmsEma::new();
        let noise = vec![0.05f32; 512];
        ema.observe_frame(&noise, 0.30);
        assert!(ema.value().is_none());

        ema.observe_frame(&vec![0.02f32; 512], 0.80);
        assert!((ema.value().unwrap_or(0.0) - 0.02).abs() < 1e-5);
        ema.observe_frame(&vec![0.10f32; 512], 0.10);
        assert!((ema.value().unwrap_or(0.0) - 0.02).abs() < 1e-5);
        ema.observe_frame(&vec![0.04f32; 512], 0.90);
        assert!(ema.value().unwrap_or(0.0) > 0.02 && ema.value().unwrap_or(0.0) < 0.04);
    }

    #[test]
    fn token_budget_and_ngram_loop_breaker_work() {
        assert_eq!(speech_token_budget(8_000, 448), 14); // 0.5s -> floor 14
        assert_eq!(speech_token_budget(160_000, 448), 99); // 10s -> ceil(99.0) = 99
        assert_eq!(speech_token_budget(1_000_000, 128), 128);

        assert_eq!(detect_ngram_repetition(&[1, 2, 3, 3, 3]), None);
        assert_eq!(detect_ngram_repetition(&[1, 2, 3, 3, 3, 3]), Some(3));
        assert_eq!(
            detect_ngram_repetition(&[9, 10, 11, 10, 11, 10, 11]),
            Some(3)
        );
        assert_eq!(
            detect_ngram_repetition(&[5, 6, 7, 8, 6, 7, 8, 6, 7, 8]),
            Some(4)
        );
        assert_eq!(detect_ngram_repetition(&[1, 2, 3, 4, 5, 6]), None);
    }
}
