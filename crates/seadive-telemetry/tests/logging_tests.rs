#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::io;
use std::sync::{Arc, Mutex};

use seadive_core::{LogFormat, LogLevel, LoggingConfig};
use seadive_telemetry::{TelemetryError, build_env_filter, build_subscriber};
use tracing_subscriber::fmt::MakeWriter;

#[derive(Clone, Default)]
struct BufferWriter {
    buf: Arc<Mutex<Vec<u8>>>,
}

impl BufferWriter {
    fn contents(&self) -> String {
        let guard = self.buf.lock().expect("buffer mutex poisoned");
        String::from_utf8(guard.clone()).expect("valid utf8 logs")
    }
}

struct GuardWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for GuardWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut guard = self.0.lock().expect("buffer mutex poisoned");
        guard.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for BufferWriter {
    type Writer = GuardWriter;

    fn make_writer(&'a self) -> Self::Writer {
        GuardWriter(Arc::clone(&self.buf))
    }
}

#[test]
fn json_format_emits_structured_json_lines_and_respects_level() {
    let writer = BufferWriter::default();
    let cfg = LoggingConfig {
        level: LogLevel::Warn,
        format: LogFormat::Json,
    };

    let subscriber =
        build_subscriber(&cfg, writer.clone(), None, false).expect("json subscriber should build");

    tracing::subscriber::with_default(subscriber, || {
        tracing::info!("ignored info event");
        tracing::warn!(component = "runtime", code = 42, "structured warning");
    });

    let output = writer.contents();
    assert!(!output.contains("ignored info event"));
    assert!(output.contains("structured warning"));
    assert!(output.contains("\"level\":\"WARN\""));
    assert!(output.contains("\"component\":\"runtime\""));
}

#[test]
fn compact_format_emits_human_readable_logs() {
    let writer = BufferWriter::default();
    let cfg = LoggingConfig {
        level: LogLevel::Info,
        format: LogFormat::Compact,
    };

    let subscriber = build_subscriber(&cfg, writer.clone(), None, false)
        .expect("compact subscriber should build");

    tracing::subscriber::with_default(subscriber, || {
        tracing::info!("seadive started");
    });

    let output = writer.contents();
    assert!(output.contains("INFO"));
    assert!(output.contains("seadive started"));
}

#[test]
fn pretty_format_emits_human_readable_logs() {
    let writer = BufferWriter::default();
    let cfg = LoggingConfig {
        level: LogLevel::Debug,
        format: LogFormat::Pretty,
    };

    let subscriber = build_subscriber(&cfg, writer.clone(), None, false)
        .expect("pretty subscriber should build");

    tracing::subscriber::with_default(subscriber, || {
        tracing::debug!("pretty debug log");
    });

    let output = writer.contents();
    assert!(output.contains("DEBUG"));
    assert!(output.contains("pretty debug log"));
}

#[test]
fn invalid_rust_log_filter_returns_typed_error() {
    let err = build_env_filter(LogLevel::Info, Some("seadive=[invalid"))
        .expect_err("invalid filter directive must fail");
    assert!(matches!(err, TelemetryError::InvalidFilter { .. }));
}
