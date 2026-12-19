#![forbid(unsafe_code)]
//! Structured logging and tracing initialization for Seadive.

use std::io::IsTerminal;

use seadive_core::{LogFormat, LogLevel, LoggingConfig};
use thiserror::Error;
use tracing::Subscriber;
use tracing::subscriber::SetGlobalDefaultError;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::ParseError;
use tracing_subscriber::fmt::MakeWriter;

/// Errors returned while configuring or initializing telemetry.
#[derive(Debug, Error)]
pub enum TelemetryError {
    /// A `RUST_LOG` or explicit filter directive could not be parsed.
    #[error("invalid log filter `{filter}`: {source}")]
    InvalidFilter {
        filter: String,
        #[source]
        source: ParseError,
    },

    /// Installing the global tracing subscriber failed.
    #[error("failed to initialize global logger: {0}")]
    InitFailed(#[from] SetGlobalDefaultError),
}

/// Builds an [`EnvFilter`] from the configured [`LogLevel`] and an optional `RUST_LOG` override.
pub fn build_env_filter(
    level: LogLevel,
    rust_log_override: Option<&str>,
) -> Result<EnvFilter, TelemetryError> {
    let raw = match rust_log_override.map(str::trim) {
        Some(value) if !value.is_empty() => value,
        _ => level.as_str(),
    };

    EnvFilter::try_new(raw).map_err(|source| TelemetryError::InvalidFilter {
        filter: raw.to_string(),
        source,
    })
}

/// Builds a configured `tracing` subscriber writing to `writer`.
pub fn build_subscriber<W>(
    config: &LoggingConfig,
    writer: W,
    rust_log_override: Option<&str>,
    ansi: bool,
) -> Result<Box<dyn Subscriber + Send + Sync>, TelemetryError>
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let filter = build_env_filter(config.level, rust_log_override)?;

    let subscriber: Box<dyn Subscriber + Send + Sync> = match config.format {
        LogFormat::Compact => Box::new(
            tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_writer(writer)
                .with_ansi(ansi)
                .compact()
                .finish(),
        ),
        LogFormat::Pretty => Box::new(
            tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_writer(writer)
                .with_ansi(ansi)
                .pretty()
                .finish(),
        ),
        LogFormat::Json => Box::new(
            tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_writer(writer)
                .json()
                .finish(),
        ),
    };

    Ok(subscriber)
}

/// Initializes global structured logging writing to `stderr`.
///
/// Honors a non-empty `RUST_LOG` environment variable when present.
pub fn init_logging(config: &LoggingConfig) -> Result<(), TelemetryError> {
    let rust_log = std::env::var("RUST_LOG").ok();
    let ansi = std::io::stderr().is_terminal();
    let subscriber = build_subscriber(config, std::io::stderr, rust_log.as_deref(), ansi)?;
    tracing::subscriber::set_global_default(subscriber)?;
    Ok(())
}
