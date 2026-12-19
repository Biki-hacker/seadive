use seadive_browser::BrowserError;
use seadive_core::{CoreError, DesktopError, FailureClass};
use seadive_intelligence::IntelligenceError;
use seadive_memory::MemoryError;
use seadive_runtime::RuntimeError;
use seadive_safety::SafetyError;
use thiserror::Error;
/// Errors emitted by agent action execution and orchestration.
#[derive(Debug, Error)]
pub enum AgentError {
    /// Core validation or lifecycle error.
    #[error(transparent)]
    Core(#[from] CoreError),

    /// Native desktop runtime error.
    #[error(transparent)]
    Desktop(#[from] DesktopError),

    /// Browser CDP automation error.
    #[error(transparent)]
    Browser(#[from] BrowserError),

    /// Safety validation or approval error.
    #[error(transparent)]
    Safety(#[from] SafetyError),

    /// Async runtime scheduling, timeout, or cancellation error.
    #[error(transparent)]
    Runtime(#[from] RuntimeError),

    /// Persistent SQLite memory or workflow validation error.
    #[error(transparent)]
    Memory(#[from] MemoryError),

    /// Hybrid intelligence planning or parsing error.
    #[error(transparent)]
    Intelligence(#[from] IntelligenceError),

    /// Classified execution or verification failure.
    #[error("agent failure ({class}): {detail}")]
    Failure { class: FailureClass, detail: String },
}

impl AgentError {
    /// Classifies the error into a [`FailureClass`] for bounded recovery.
    #[must_use]
    pub const fn failure_class(&self) -> FailureClass {
        match self {
            Self::Core(CoreError::TaskCancelled) | Self::Runtime(RuntimeError::Cancelled) => {
                FailureClass::Cancelled
            }
            Self::Safety(SafetyError::Validation(_))
            | Self::Core(CoreError::InvalidArgument { .. }) => FailureClass::ValidationFailed,
            Self::Core(CoreError::PermissionDenied { .. }) | Self::Safety(_) => {
                FailureClass::PermissionDenied
            }
            Self::Core(CoreError::InvalidStateTransition { .. }) => FailureClass::Fatal,
            Self::Core(CoreError::Config(_)) => FailureClass::Fatal,
            Self::Core(CoreError::Desktop(d)) | Self::Desktop(d) => classify_desktop_error(d),
            Self::Browser(b) => b.failure_class(),
            Self::Core(CoreError::ExecutionFailed { class, .. }) | Self::Failure { class, .. } => {
                *class
            }
            Self::Runtime(r) => r.failure_class(),
            Self::Memory(m) => match m {
                MemoryError::Validation(_) | MemoryError::Core(_) => FailureClass::ValidationFailed,
                _ => FailureClass::Fatal,
            },
            Self::Intelligence(i) => match i {
                IntelligenceError::Cancelled => FailureClass::Cancelled,
                IntelligenceError::Timeout { .. } => FailureClass::Timeout,
                IntelligenceError::AuthenticationFailed { .. } => FailureClass::PermissionDenied,
                IntelligenceError::InvalidModelResponse { .. }
                | IntelligenceError::ContextError { .. } => FailureClass::ValidationFailed,
                _ => FailureClass::Transient,
            },
        }
    }
}

pub(crate) const fn classify_desktop_error(err: &DesktopError) -> FailureClass {
    match err {
        DesktopError::StaleElement { .. } => FailureClass::StaleTarget,
        DesktopError::CaptureTimeout { .. } | DesktopError::VerificationTimeout { .. } => {
            FailureClass::Timeout
        }
        DesktopError::ElementUnavailable { .. } | DesktopError::CaptureUnavailable { .. } => {
            FailureClass::Transient
        }
        DesktopError::WindowNotFound { .. }
        | DesktopError::NoForegroundWindow
        | DesktopError::PatternUnsupported { .. }
        | DesktopError::InvalidCoordinates { .. } => FailureClass::Fatal,
        DesktopError::InputInjectionFailed { .. } | DesktopError::PlatformError { .. } => {
            FailureClass::Transient
        }
    }
}
