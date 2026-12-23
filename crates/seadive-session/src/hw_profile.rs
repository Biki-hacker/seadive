//! Persistent hardware & RTF profile (`%LOCALAPPDATA%\Seadive\hw_profile.json`) enabling
//! adaptive model tiering (`Medium` vs `Small` Turbo CPU Mode) and idle memory hygiene.

use std::fs;
use std::path::{Path, PathBuf};

use seadive_intelligence::{MoonshineModelTier, set_measured_decoder_ms_per_token};
use seadive_windows::{
    cpu_brand_string, detect_cpu_isa_features, ort_llc_thread_config, physical_memory_bytes,
};
use serde::{Deserialize, Serialize};

const LOW_RAM_THRESHOLD_BYTES: u64 = 9 * 1024 * 1024 * 1024; // <= ~8-9 GiB physical RAM
const COMFORTABLE_RAM_THRESHOLD_BYTES: u64 = 11 * 1024 * 1024 * 1024; // >= ~12 GiB physical RAM
const SLOW_FINISH_RECOMMEND_SMALL_MS: f64 = 500.0;
const EST_TYPICAL_UTTERANCE_TOKENS: f64 = 24.0;
const EST_TAIL_OVERHEAD_MS: f64 = 140.0;

/// Cached per-CPU hardware & RTF profile stored under `%LOCALAPPDATA%\Seadive\hw_profile.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HardwareProfile {
    pub cpu_brand: String,
    pub total_ram_bytes: u64,
    pub isa_features: Vec<String>,
    pub encoder_threads: usize,
    pub decoder_threads: usize,
    pub decoder_ms_per_token: f64,
    pub estimated_finish_ms: f64,
    pub recommended_tier: MoonshineModelTier,
    pub turbo_cpu_recommended: bool,
}

impl HardwareProfile {
    /// Returns `true` when host RAM warrants aggressive idle eviction of cached STT weights.
    #[must_use]
    pub const fn is_low_ram(&self) -> bool {
        self.total_ram_bytes > 0 && self.total_ram_bytes <= LOW_RAM_THRESHOLD_BYTES
    }

    /// Computes a baseline hardware profile prior to running the decoder micro-probe.
    #[must_use]
    pub fn from_host_basics() -> Self {
        let cpu_brand = cpu_brand_string();
        let (total_ram_bytes, _) = physical_memory_bytes().unwrap_or((0, 0));
        let isa_features = detect_cpu_isa_features()
            .into_iter()
            .map(str::to_string)
            .collect();
        let cfg = ort_llc_thread_config();
        let low_ram = total_ram_bytes > 0 && total_ram_bytes <= LOW_RAM_THRESHOLD_BYTES;
        Self {
            cpu_brand,
            total_ram_bytes,
            isa_features,
            encoder_threads: cfg.encoder_threads,
            decoder_threads: cfg.decoder_threads,
            decoder_ms_per_token: 0.0,
            estimated_finish_ms: 0.0,
            recommended_tier: if low_ram {
                MoonshineModelTier::Small
            } else {
                MoonshineModelTier::Medium
            },
            turbo_cpu_recommended: low_ram,
        }
    }

    /// Evaluates tier recommendation from physical RAM and measured `decoder_ms_per_token`.
    pub fn apply_measured_decoder_speed(&mut self, ms_per_token: f64) {
        if !ms_per_token.is_finite() || ms_per_token <= 0.0 {
            return;
        }
        self.decoder_ms_per_token = ms_per_token;
        self.estimated_finish_ms =
            EST_TAIL_OVERHEAD_MS + ms_per_token * EST_TYPICAL_UTTERANCE_TOKENS;
        let low_ram = self.is_low_ram();
        let slow_cpu = self.estimated_finish_ms > SLOW_FINISH_RECOMMEND_SMALL_MS;
        let comfortable =
            self.total_ram_bytes == 0 || self.total_ram_bytes >= COMFORTABLE_RAM_THRESHOLD_BYTES;
        self.turbo_cpu_recommended = low_ram || slow_cpu || !comfortable;
        self.recommended_tier = if low_ram || slow_cpu {
            MoonshineModelTier::Small
        } else {
            MoonshineModelTier::Medium
        };
        set_measured_decoder_ms_per_token(ms_per_token);
    }
}

/// Resolves `%LOCALAPPDATA%\Seadive\hw_profile.json`.
#[must_use]
pub fn default_hw_profile_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|local| PathBuf::from(local).join("Seadive").join("hw_profile.json"))
}

/// Loads a cached hardware profile only if its `cpu_brand` matches the active host CPU.
#[must_use]
pub fn load_hw_profile(path: Option<&Path>) -> Option<HardwareProfile> {
    let p = path?;
    let raw = fs::read_to_string(p).ok()?;
    let profile: HardwareProfile = serde_json::from_str(&raw).ok()?;
    if profile.cpu_brand != cpu_brand_string() {
        return None;
    }
    if profile.decoder_ms_per_token > 0.0 {
        set_measured_decoder_ms_per_token(profile.decoder_ms_per_token);
    }
    Some(profile)
}

/// Persists `profile` atomically to `path`.
pub fn save_hw_profile(path: &Path, profile: &HardwareProfile) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(profile).map_err(std::io::Error::other)?;
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hw_profile_recommends_small_tier_on_low_ram_or_slow_cpu() {
        let mut fast = HardwareProfile {
            cpu_brand: "Test CPU".to_string(),
            total_ram_bytes: 24 * 1024 * 1024 * 1024,
            isa_features: vec!["avx2".to_string()],
            encoder_threads: 6,
            decoder_threads: 4,
            decoder_ms_per_token: 0.0,
            estimated_finish_ms: 0.0,
            recommended_tier: MoonshineModelTier::Medium,
            turbo_cpu_recommended: false,
        };
        fast.apply_measured_decoder_speed(8.5);
        assert_eq!(fast.recommended_tier, MoonshineModelTier::Medium);
        assert!(!fast.turbo_cpu_recommended);

        let mut slow = fast.clone();
        slow.apply_measured_decoder_speed(18.0);
        assert_eq!(slow.recommended_tier, MoonshineModelTier::Small);
        assert!(slow.turbo_cpu_recommended);

        let mut low_ram = fast.clone();
        low_ram.total_ram_bytes = 8 * 1024 * 1024 * 1024;
        low_ram.apply_measured_decoder_speed(8.5);
        assert_eq!(low_ram.recommended_tier, MoonshineModelTier::Small);
        assert!(low_ram.is_low_ram());
    }
}
