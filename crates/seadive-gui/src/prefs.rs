use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Preferred application color theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    #[must_use]
    pub fn resolves_dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

/// User preference for UI motion and microinteractions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MotionMode {
    #[default]
    System,
    Full,
    Reduced,
}

impl MotionMode {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Full => "Full",
            Self::Reduced => "Reduced",
        }
    }

    #[must_use]
    pub fn is_reduced(self, system_reduced: bool) -> bool {
        match self {
            Self::System => system_reduced,
            Self::Full => false,
            Self::Reduced => true,
        }
    }
}

/// Pure desktop presentation preferences stored separately from `config.toml`
/// (`%APPDATA%\Seadive\gui-prefs.json`) so core/CLI schemas stay unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GuiPrefs {
    pub theme_mode: ThemeMode,
    pub motion_mode: MotionMode,
    pub sidebar_collapsed: bool,
    pub show_raw_logs: bool,
    pub use_mica: bool,
    pub onboarding_completed: bool,
    /// App version for which automatic `wgpu` rendering panicked and fell back to `glow`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wgpu_fallback_version: Option<String>,
}

impl Default for GuiPrefs {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::System,
            motion_mode: MotionMode::System,
            sidebar_collapsed: false,
            show_raw_logs: false,
            use_mica: false,
            onboarding_completed: false,
            wgpu_fallback_version: None,
        }
    }
}

#[must_use]
pub fn gui_prefs_path() -> Option<PathBuf> {
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        return Some(
            PathBuf::from(appdata)
                .join("Seadive")
                .join("gui-prefs.json"),
        );
    }
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(|home| {
            PathBuf::from(home)
                .join(".config")
                .join("seadive")
                .join("gui-prefs.json")
        })
}

#[must_use]
pub fn load_gui_prefs() -> GuiPrefs {
    let Some(path) = gui_prefs_path() else {
        return GuiPrefs::default();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return GuiPrefs::default();
    };
    serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or_default()
}

pub fn save_gui_prefs(prefs: &GuiPrefs) -> Result<(), String> {
    let Some(path) = gui_prefs_path() else {
        return Ok(());
    };
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("create prefs dir failed: {e}"))?;
    }
    let json = serde_json::to_string_pretty(prefs).map_err(|e| format!("serialize prefs: {e}"))?;
    let tmp = path.with_file_name(format!("gui-prefs.json.tmp.{}", std::process::id()));
    std::fs::write(&tmp, json).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("write prefs failed: {e}")
    })?;
    if let Err(err) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("replace prefs failed: {err}"));
    }
    Ok(())
}
