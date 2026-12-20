use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::ConfigError;

/// Supported log verbosity levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
    Trace,
}

impl LogLevel {
    /// Returns the canonical lowercase name of the log level.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for LogLevel {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "error" => Ok(Self::Error),
            "warn" => Ok(Self::Warn),
            "info" => Ok(Self::Info),
            "debug" => Ok(Self::Debug),
            "trace" => Ok(Self::Trace),
            other => Err(format!(
                "expected one of `error`, `warn`, `info`, `debug`, `trace`, got `{other}`"
            )),
        }
    }
}

/// Supported log output formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    #[default]
    Compact,
    Pretty,
    Json,
}

impl LogFormat {
    /// Returns the canonical lowercase name of the log format.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Pretty => "pretty",
            Self::Json => "json",
        }
    }
}

impl fmt::Display for LogFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for LogFormat {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "compact" => Ok(Self::Compact),
            "pretty" => Ok(Self::Pretty),
            "json" => Ok(Self::Json),
            other => Err(format!(
                "expected one of `compact`, `pretty`, `json`, got `{other}`"
            )),
        }
    }
}

/// Structured logging configuration.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoggingConfig {
    pub level: LogLevel,
    pub format: LogFormat,
}

/// Filesystem path configuration.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PathsConfig {
    pub data_dir: Option<PathBuf>,
    pub fs_roots: Vec<PathBuf>,
}

/// Supported intelligence provider backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    #[default]
    OpenAi,
    Mock,
}

impl ProviderKind {
    /// Returns the canonical lowercase provider name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Mock => "mock",
        }
    }
}

impl fmt::Display for ProviderKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProviderKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "openai" => Ok(Self::OpenAi),
            "mock" => Ok(Self::Mock),
            other => Err(format!("expected `openai` or `mock`, got `{other}`")),
        }
    }
}

const DEFAULT_PROVIDER_TIMEOUT_MS: u64 = 120_000;

const fn is_false(b: &bool) -> bool {
    !*b
}

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_default_timeout_ms(v: &u64) -> bool {
    *v == DEFAULT_PROVIDER_TIMEOUT_MS
}

/// User-saved custom OpenAI-compatible provider endpoint profile (secrets live in Credential Manager).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomProviderProfile {
    pub name: String,
    pub base_url: String,
    pub credential_target: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub auth_optional: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
}

/// Provider- and model-specific reasoning/thinking depth preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingMode {
    #[default]
    Auto,
    Off,
    Minimal,
    Low,
    Medium,
    High,
    XHigh,
}

impl ThinkingMode {
    /// Returns `true` when set to `Auto` (omitted from serialized TOML defaults).
    #[must_use]
    pub const fn is_auto(&self) -> bool {
        matches!(self, Self::Auto)
    }

    /// Returns the canonical lowercase name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Off => "off",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
        }
    }

    /// Returns a concise human-readable label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Off => "Off",
            Self::Minimal => "Minimal",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::XHigh => "XHigh",
        }
    }
}

impl fmt::Display for ThinkingMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ThinkingMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "off" | "none" | "disabled" => Ok(Self::Off),
            "minimal" => Ok(Self::Minimal),
            "low" => Ok(Self::Low),
            "medium" | "med" => Ok(Self::Medium),
            "high" => Ok(Self::High),
            "xhigh" | "max" => Ok(Self::XHigh),
            other => Err(format!(
                "expected one of `auto`, `off`, `minimal`, `low`, `medium`, `high`, `xhigh`, got `{other}`"
            )),
        }
    }
}

const fn default_true() -> bool {
    true
}

/// Shared CLI & GUI user preferences persisted in `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PreferencesConfig {
    /// Persisted execution approval mode (`confirm`, `auto-ui`, `full-auto`, `guide`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_mode: Option<String>,
    /// Automatically check GitHub releases on app launch.
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
}

impl Default for PreferencesConfig {
    fn default() -> Self {
        Self {
            approval_mode: None,
            auto_check_updates: true,
        }
    }
}

impl PreferencesConfig {
    #[must_use]
    pub fn is_default(&self) -> bool {
        self.approval_mode.is_none() && self.auto_check_updates
    }
}

/// Non-secret configuration for the hybrid intelligence subsystem (`SPEC.md` §5.6, §6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IntelligenceConfig {
    pub provider: ProviderKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    pub model: String,
    pub base_url: String,
    #[serde(skip_serializing_if = "is_default_timeout_ms")]
    pub timeout_ms: u64,
    pub max_retries: usize,
    pub vision_enabled: bool,
    #[serde(default, skip_serializing_if = "ThinkingMode::is_auto")]
    pub thinking_mode: ThinkingMode,
    pub credential_target: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub auth_optional: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom_providers: Vec<CustomProviderProfile>,
}

impl Default for IntelligenceConfig {
    fn default() -> Self {
        Self {
            provider: ProviderKind::OpenAi,
            preset: None,
            model: "gpt-4o".to_string(),
            base_url: "https://api.openai.com/v1".to_string(),
            timeout_ms: DEFAULT_PROVIDER_TIMEOUT_MS,
            max_retries: 2,
            vision_enabled: true,
            thinking_mode: ThinkingMode::Auto,
            credential_target: "Seadive/OpenAI/api_key".to_string(),
            auth_optional: false,
            custom_providers: Vec::new(),
        }
    }
}

/// Complete validated application configuration.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    pub logging: LoggingConfig,
    pub paths: PathsConfig,
    pub intelligence: IntelligenceConfig,
    #[serde(default, skip_serializing_if = "PreferencesConfig::is_default")]
    pub preferences: PreferencesConfig,
}

use std::sync::atomic::{AtomicU64, Ordering};

static CONFIG_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

impl AppConfig {
    /// Validates configuration invariants.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if let Some(data_dir) = &self.paths.data_dir {
            let raw = data_dir.to_string_lossy();
            if raw.trim().is_empty() || raw.contains('\0') {
                return Err(ConfigError::Validation {
                    field: "paths.data_dir",
                    reason: "path must not be empty, whitespace, or contain NUL".to_string(),
                });
            }
        }
        for root in &self.paths.fs_roots {
            let raw = root.to_string_lossy();
            if raw.trim().is_empty() || raw.contains('\0') {
                return Err(ConfigError::Validation {
                    field: "paths.fs_roots",
                    reason: "path entry must not be empty, whitespace, or contain NUL".to_string(),
                });
            }
        }
        if self.intelligence.model.trim().is_empty() {
            return Err(ConfigError::Validation {
                field: "intelligence.model",
                reason: "model must not be empty".to_string(),
            });
        }
        if !is_allowed_provider_url(&self.intelligence.base_url) {
            return Err(ConfigError::Validation {
                field: "intelligence.base_url",
                reason:
                    "base_url must use https:// (or http:// for localhost, 127.0.0.1, or [::1] only)"
                        .to_string(),
            });
        }
        if !(100..=300_000).contains(&self.intelligence.timeout_ms) {
            return Err(ConfigError::Validation {
                field: "intelligence.timeout_ms",
                reason: "timeout_ms must be between 100 and 300000".to_string(),
            });
        }
        if self.intelligence.max_retries > 5 {
            return Err(ConfigError::Validation {
                field: "intelligence.max_retries",
                reason: "max_retries must be <= 5".to_string(),
            });
        }
        if self.intelligence.credential_target.trim().is_empty() {
            return Err(ConfigError::Validation {
                field: "intelligence.credential_target",
                reason: "credential_target must not be empty".to_string(),
            });
        }
        let mut seen_custom =
            std::collections::HashSet::with_capacity(self.intelligence.custom_providers.len());
        for custom in &self.intelligence.custom_providers {
            let trimmed_name = custom.name.trim();
            if trimmed_name.is_empty() {
                return Err(ConfigError::Validation {
                    field: "intelligence.custom_providers",
                    reason: "custom provider name must not be empty".to_string(),
                });
            }
            if !seen_custom.insert(trimmed_name.to_ascii_lowercase()) {
                return Err(ConfigError::Validation {
                    field: "intelligence.custom_providers",
                    reason: format!("duplicate custom provider name `{trimmed_name}`"),
                });
            }
            if !is_allowed_provider_url(&custom.base_url) {
                return Err(ConfigError::Validation {
                    field: "intelligence.custom_providers",
                    reason: format!(
                        "custom provider `{trimmed_name}` base_url must use https:// (or http:// for localhost, 127.0.0.1, or [::1] only)"
                    ),
                });
            }
            if custom.credential_target.trim().is_empty() {
                return Err(ConfigError::Validation {
                    field: "intelligence.custom_providers",
                    reason: format!(
                        "custom provider `{trimmed_name}` credential_target must not be empty"
                    ),
                });
            }
            if let Some(model) = &custom.default_model
                && model.trim().is_empty()
            {
                return Err(ConfigError::Validation {
                    field: "intelligence.custom_providers",
                    reason: format!(
                        "custom provider `{trimmed_name}` default_model must not be empty when set"
                    ),
                });
            }
        }
        if let Some(mode) = &self.preferences.approval_mode {
            let norm = mode.trim().to_ascii_lowercase();
            if !matches!(
                norm.as_str(),
                "confirm"
                    | "auto-ui"
                    | "autoui"
                    | "auto_ui"
                    | "full-auto"
                    | "fullauto"
                    | "full_auto"
                    | "guide"
                    | "show-me"
                    | "show_me"
            ) {
                return Err(ConfigError::Validation {
                    field: "preferences.approval_mode",
                    reason: format!(
                        "expected one of `confirm`, `auto-ui`, `full-auto`, `guide`, got `{mode}`"
                    ),
                });
            }
        }
        Ok(())
    }
}

/// Parsed components of a validated URL authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedUrl<'a> {
    pub scheme: &'a str,
    pub host: &'a str,
    pub port: Option<u16>,
}

/// Parses an HTTP(S) or WS(S) URL strictly, rejecting control chars, whitespace, backslashes,
/// userinfo (`@`), empty/invalid authorities, and malformed ports.
#[must_use]
pub fn parse_url_authority(url: &str) -> Option<ParsedUrl<'_>> {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    let (scheme, rest) = trimmed.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port_str) = if let Some(after_open) = authority.strip_prefix('[') {
        let (ipv6, tail) = after_open.split_once(']')?;
        if ipv6.is_empty() {
            return None;
        }
        let port = if tail.is_empty() {
            None
        } else {
            Some(tail.strip_prefix(':')?)
        };
        (ipv6, port)
    } else if let Some((h, p)) = authority.split_once(':') {
        if h.is_empty() || p.contains(':') {
            return None;
        }
        (h, Some(p))
    } else {
        (authority, None)
    };
    let port = match port_str {
        None => None,
        Some(p) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => {
            let parsed = p.parse::<u16>().ok()?;
            (parsed > 0).then_some(parsed)
        }
        Some(_) => return None,
    };
    Some(ParsedUrl { scheme, host, port })
}

/// Returns `true` when `host` is a canonical loopback host (`localhost`, `127.0.0.1`, or `::1`).
#[must_use]
pub fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

/// Returns the validated host portion of an `http://`, `https://`, `ws://`, or `wss://` URL.
#[must_use]
pub fn extract_url_host(url: &str) -> Option<&str> {
    let parsed = parse_url_authority(url)?;
    if parsed.scheme.eq_ignore_ascii_case("https")
        || parsed.scheme.eq_ignore_ascii_case("http")
        || parsed.scheme.eq_ignore_ascii_case("wss")
        || parsed.scheme.eq_ignore_ascii_case("ws")
    {
        Some(parsed.host)
    } else {
        None
    }
}

/// Returns `true` when `url` is a syntactically valid `http://` or `https://` URL.
#[must_use]
pub fn is_valid_http_url(url: &str) -> bool {
    parse_url_authority(url).is_some_and(|p| {
        p.scheme.eq_ignore_ascii_case("https") || p.scheme.eq_ignore_ascii_case("http")
    })
}

/// Returns `true` when `url` targets a loopback host (`localhost`, `127.0.0.1`, or `[::1]`).
#[must_use]
pub fn is_loopback_provider_url(url: &str) -> bool {
    parse_url_authority(url).is_some_and(|p| {
        (p.scheme.eq_ignore_ascii_case("https") || p.scheme.eq_ignore_ascii_case("http"))
            && is_loopback_host(p.host)
    })
}

/// Returns `true` when `url` is safe for provider requests (`https://` or loopback `http://`).
#[must_use]
pub fn is_allowed_provider_url(url: &str) -> bool {
    parse_url_authority(url).is_some_and(|p| {
        p.scheme.eq_ignore_ascii_case("https")
            || (p.scheme.eq_ignore_ascii_case("http") && is_loopback_host(p.host))
    })
}

/// Explicit CLI overrides applied after defaults, config file, and environment variables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliOverrides {
    pub log_level: Option<LogLevel>,
    pub log_format: Option<LogFormat>,
    pub data_dir: Option<PathBuf>,
}

/// Provenance metadata describing which configuration layers were applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConfigSource {
    pub config_file: Option<PathBuf>,
    pub config_file_loaded: bool,
    pub env_overrides: Vec<&'static str>,
    pub cli_overrides: Vec<&'static str>,
}

/// Effective configuration together with its source provenance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LoadedConfig {
    pub config: AppConfig,
    pub source: ConfigSource,
}

/// Returns the default user configuration file path (`%APPDATA%\Seadive\config.toml` on Windows).
#[must_use]
pub fn default_config_path() -> Option<PathBuf> {
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(appdata).join("Seadive").join("config.toml"));
    }
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(|home| {
            PathBuf::from(home)
                .join(".config")
                .join("seadive")
                .join("config.toml")
        })
}

/// Loads layered configuration in precedence order:
/// defaults -> config file -> environment overrides -> CLI overrides.
///
/// When `explicit_file` is `false`, a missing `config_file` falls back to defaults.
/// When `explicit_file` is `true`, a missing `config_file` returns [`ConfigError::FileNotFound`].
pub fn load_config<F>(
    config_file: Option<&Path>,
    explicit_file: bool,
    env_lookup: F,
    cli: &CliOverrides,
) -> Result<LoadedConfig, ConfigError>
where
    F: Fn(&str) -> Option<String>,
{
    let mut config = AppConfig::default();
    let mut source = ConfigSource {
        config_file: config_file.map(Path::to_path_buf),
        config_file_loaded: false,
        env_overrides: Vec::new(),
        cli_overrides: Vec::new(),
    };

    if let Some(path) = config_file {
        match std::fs::read_to_string(path) {
            Ok(raw) => {
                apply_toml_overlay(&raw, path, &mut config)?;
                source.config_file_loaded = true;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound && !explicit_file => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(ConfigError::FileNotFound {
                    path: path.to_path_buf(),
                });
            }
            Err(err) => {
                return Err(ConfigError::ReadFailed {
                    path: path.to_path_buf(),
                    source: err,
                });
            }
        }
    }

    apply_env_overrides(&env_lookup, &mut config, &mut source.env_overrides)?;
    apply_cli_overrides(cli, &mut config, &mut source.cli_overrides);

    config.validate()?;
    Ok(LoadedConfig { config, source })
}

/// Validates and atomically writes `config` as TOML to `path`, creating parent directories.
pub fn save_config(path: &Path, config: &AppConfig) -> Result<(), ConfigError> {
    config.validate()?;
    let toml_text = toml::to_string_pretty(config).map_err(|e| ConfigError::SerializeFailed {
        path: path.to_path_buf(),
        reason: e.to_string(),
    })?;
    let parsed: toml::Value =
        toml::from_str(&toml_text).map_err(|source| ConfigError::InvalidToml {
            path: path.to_path_buf(),
            source,
        })?;
    if let Some(secret_key) = find_secret_key(&parsed) {
        return Err(ConfigError::SecretInConfig {
            path: path.to_path_buf(),
            key: secret_key,
        });
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|source| ConfigError::WriteFailed {
            path: path.to_path_buf(),
            source,
        })?;
    }
    let seq = CONFIG_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut tmp_name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "config.toml".into());
    tmp_name.push(format!(".tmp.{}.{seq}", std::process::id()));
    let tmp_path = path.with_file_name(tmp_name);
    if let Err(source) = std::fs::write(&tmp_path, toml_text) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(ConfigError::WriteFailed {
            path: tmp_path,
            source,
        });
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(ConfigError::WriteFailed {
            path: path.to_path_buf(),
            source: err,
        });
    }
    Ok(())
}

/// Convenience wrapper over [`load_config`] reading process environment variables.
pub fn load_config_from_env(
    config_file: Option<&Path>,
    explicit_file: bool,
    cli: &CliOverrides,
) -> Result<LoadedConfig, ConfigError> {
    load_config(config_file, explicit_file, |k| std::env::var(k).ok(), cli)
}

fn apply_toml_overlay(raw: &str, path: &Path, config: &mut AppConfig) -> Result<(), ConfigError> {
    let value: toml::Value = toml::from_str(raw).map_err(|source| ConfigError::InvalidToml {
        path: path.to_path_buf(),
        source,
    })?;

    if let Some(secret_key) = find_secret_key(&value) {
        return Err(ConfigError::SecretInConfig {
            path: path.to_path_buf(),
            key: secret_key,
        });
    }

    *config = value
        .try_into()
        .map_err(|source| ConfigError::InvalidToml {
            path: path.to_path_buf(),
            source,
        })?;

    Ok(())
}

fn find_secret_key(value: &toml::Value) -> Option<String> {
    match value {
        toml::Value::Table(table) => {
            for (key, nested) in table {
                if is_secret_key_name(key) {
                    return Some(key.clone());
                }
                if let Some(found) = find_secret_key(nested) {
                    return Some(found);
                }
            }
            None
        }
        toml::Value::Array(items) => items.iter().find_map(find_secret_key),
        _ => None,
    }
}

/// Returns `true` when `key` looks like a secret field name (excluding non-secret `credential_target`).
#[must_use]
pub fn is_secret_key_name(key: &str) -> bool {
    let lower = key.trim().to_ascii_lowercase();
    if lower == "credential_target" {
        return false;
    }
    matches!(
        lower.as_str(),
        "api_key"
            | "apikey"
            | "secret"
            | "password"
            | "passwd"
            | "token"
            | "bearer"
            | "credential"
            | "private_key"
            | "secret_key"
    ) || lower.ends_with("_key")
        || lower.ends_with("_apikey")
        || lower.ends_with("_secret")
        || lower.ends_with("_token")
        || lower.ends_with("_password")
        || lower.ends_with("_passwd")
}

fn apply_env_overrides<F>(
    env_lookup: &F,
    config: &mut AppConfig,
    recorded: &mut Vec<&'static str>,
) -> Result<(), ConfigError>
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(val) = env_lookup("SEADIVE_LOG_LEVEL") {
        config.logging.level = val.parse().map_err(|reason| ConfigError::InvalidEnv {
            name: "SEADIVE_LOG_LEVEL",
            value: val,
            reason,
        })?;
        recorded.push("SEADIVE_LOG_LEVEL");
    }

    if let Some(val) = env_lookup("SEADIVE_LOG_FORMAT") {
        config.logging.format = val.parse().map_err(|reason| ConfigError::InvalidEnv {
            name: "SEADIVE_LOG_FORMAT",
            value: val,
            reason,
        })?;
        recorded.push("SEADIVE_LOG_FORMAT");
    }

    if let Some(val) = env_lookup("SEADIVE_DATA_DIR") {
        config.paths.data_dir = Some(PathBuf::from(val));
        recorded.push("SEADIVE_DATA_DIR");
    }

    if let Some(val) = env_lookup("SEADIVE_PROVIDER") {
        config.intelligence.provider = val.parse().map_err(|reason| ConfigError::InvalidEnv {
            name: "SEADIVE_PROVIDER",
            value: val,
            reason,
        })?;
        recorded.push("SEADIVE_PROVIDER");
    }

    if let Some(val) = env_lookup("SEADIVE_MODEL") {
        config.intelligence.model = val;
        recorded.push("SEADIVE_MODEL");
    }

    if let Some(val) = env_lookup("SEADIVE_BASE_URL") {
        config.intelligence.base_url = val;
        recorded.push("SEADIVE_BASE_URL");
    }

    Ok(())
}

fn apply_cli_overrides(
    cli: &CliOverrides,
    config: &mut AppConfig,
    recorded: &mut Vec<&'static str>,
) {
    if let Some(level) = cli.log_level {
        config.logging.level = level;
        recorded.push("--log-level");
    }
    if let Some(format) = cli.log_format {
        config.logging.format = format;
        recorded.push("--log-format");
    }
    if let Some(data_dir) = &cli.data_dir {
        config.paths.data_dir = Some(data_dir.clone());
        recorded.push("--data-dir");
    }
}
