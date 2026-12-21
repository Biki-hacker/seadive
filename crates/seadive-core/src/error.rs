use std::path::PathBuf;

use thiserror::Error;

use crate::desktop::WindowId;
use crate::task::{FailureClass, TaskState};

/// Errors returned while loading, parsing, or validating configuration.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// An explicitly requested configuration file does not exist.
    #[error("configuration file not found: {}", path.display())]
    FileNotFound { path: PathBuf },

    /// Reading a configuration file failed.
    #[error("failed to read configuration file {}: {source}", path.display())]
    ReadFailed {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// Writing a configuration file failed.
    #[error("failed to write configuration file {}: {source}", path.display())]
    WriteFailed {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// Serializing a configuration file as TOML failed.
    #[error("failed to serialize configuration file {}: {reason}", path.display())]
    SerializeFailed { path: PathBuf, reason: String },

    /// Parsing a configuration file as TOML failed.
    #[error("invalid TOML in configuration file {}: {source}", path.display())]
    InvalidToml {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },

    /// A secret-like key was detected in a configuration file.
    #[error(
        "secrets must not be stored in configuration file {} (detected key `{key}`); use the encrypted Seadive key store (keys.dpapi) instead",
        path.display()
    )]
    SecretInConfig { path: PathBuf, key: String },

    /// An environment variable override had an invalid value.
    #[error("invalid environment override `{name}` (`{value}`): {reason}")]
    InvalidEnv {
        name: &'static str,
        value: String,
        reason: String,
    },

    /// Configuration validation failed.
    #[error("invalid configuration value for `{field}`: {reason}")]
    Validation { field: &'static str, reason: String },
}

/// Top-level error type for domain operations in `seadive-core`.
#[derive(Debug, Error)]
pub enum CoreError {
    /// Configuration loading or validation failed.
    #[error(transparent)]
    Config(#[from] ConfigError),

    /// A domain argument failed validation.
    #[error("invalid argument `{field}`: {reason}")]
    InvalidArgument { field: &'static str, reason: String },

    /// Desktop runtime operation failed.
    #[error(transparent)]
    Desktop(#[from] DesktopError),

    /// Illegal task lifecycle transition attempted.
    #[error("illegal task state transition from {from} to {to}")]
    InvalidStateTransition { from: TaskState, to: TaskState },

    /// Action authorization was denied or unapproved.
    #[error("permission denied: {reason}")]
    PermissionDenied { reason: String },

    /// Task execution was cancelled.
    #[error("task cancelled")]
    TaskCancelled,

    /// Orchestrated action failed with classification.
    #[error("execution failed ({class}): {detail}")]
    ExecutionFailed { class: FailureClass, detail: String },
}

/// Errors produced by native desktop observation, capture, and actuation subsystems.
#[derive(Debug, Error)]
pub enum DesktopError {
    /// Target window handle is invalid or closed.
    #[error("window not found or closed: {id}")]
    WindowNotFound { id: WindowId },

    /// No active foreground window is currently available.
    #[error("no foreground window is currently active")]
    NoForegroundWindow,

    /// Requested UI element could not be located or accessed.
    #[error("UI element unavailable: {detail}")]
    ElementUnavailable { detail: String },

    /// Previously resolved UI element became stale and could not be re-resolved.
    #[error("UI element became stale: {detail}")]
    StaleElement { detail: String },

    /// Target element does not support the requested UI Automation pattern.
    #[error("UI element does not support `{pattern}` pattern: {detail}")]
    PatternUnsupported {
        pattern: &'static str,
        detail: String,
    },

    /// Coordinate or DPI transformation failed validation.
    #[error("invalid desktop coordinates: {reason}")]
    InvalidCoordinates { reason: String },

    /// Graphics capture is unavailable or target could not be captured.
    #[error("screen capture unavailable: {reason}")]
    CaptureUnavailable { reason: String },

    /// Graphics capture timed out waiting for a frame.
    #[error("screen capture timed out after {timeout_ms} ms")]
    CaptureTimeout { timeout_ms: u64 },

    /// Native input injection failed or injected fewer events than requested.
    #[error("input injection failed: {detail}")]
    InputInjectionFailed { detail: String },

    /// Post-action verification failed before timeout.
    #[error("verification timed out after {timeout_ms} ms waiting for: {condition}")]
    VerificationTimeout { condition: String, timeout_ms: u64 },

    /// Underlying Windows API call failed.
    #[error("Windows API `{operation}` failed: {detail}")]
    PlatformError {
        operation: &'static str,
        detail: String,
    },
}
