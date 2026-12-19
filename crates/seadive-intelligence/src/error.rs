use thiserror::Error;

/// Errors returned by intelligence providers, context builders, and output validators.
#[derive(Debug, Error)]
pub enum IntelligenceError {
    /// Intelligence provider or credentials are unavailable.
    #[error("intelligence provider unavailable: {detail}")]
    ProviderUnavailable { detail: String },

    /// Provider rejected authentication credentials.
    #[error("provider authentication failed: {detail}")]
    AuthenticationFailed { detail: String },

    /// Provider rate limit exceeded.
    #[error("provider rate limited: {detail}")]
    RateLimited { detail: String },

    /// Provider request timed out.
    #[error("provider request timed out after {timeout_ms} ms")]
    Timeout { timeout_ms: u64 },

    /// Provider request was cancelled.
    #[error("provider request cancelled")]
    Cancelled,

    /// Model returned malformed or policy-invalid output.
    #[error("invalid model response: {reason}")]
    InvalidModelResponse { reason: String },

    /// Context construction or vision encoding failed.
    #[error("context construction failed: {reason}")]
    ContextError { reason: String },

    /// Non-retryable HTTP status returned by provider.
    #[error("provider returned HTTP {status}: {detail}")]
    HttpStatus { status: u16, detail: String },
}
