#![forbid(unsafe_code)]
//! Task lifecycle orchestration, recovery, verification, and desktop execution.

mod error;
mod executor;
mod helpers;
mod loop_runner;
mod observer;
mod orchestrator;
mod overlay;
pub mod system;

pub use error::AgentError;
pub use executor::{ActionExecutor, ActionOutput, AssertionBaseline, DesktopExecutor};
pub use helpers::{
    extract_approval_records, live_precondition_context, resolve_chromium_profile_directory,
    select_chromium_profile_from_local_state,
};
pub use loop_runner::{AgentLoopConfig, AgentLoopReport};
pub use observer::{
    DesktopLoopObserver, LoopObserver, TurnSnapshot, default_chrome_profile_dir,
    enrich_context_with_som, enrich_context_with_som_and_scale, to_compact_browser,
};
pub use orchestrator::{Orchestrator, TaskReport};
pub use overlay::{
    AgentEvent, AgentEventSink, LazyWindowsUiOverlaySink, ObserveStageTimings, StepExecTelemetry,
    UiOverlaySink, WindowsUiOverlaySink,
};
pub use system::{
    FilesystemScope, FsEntry, LaunchedApp, ProcessResult, is_protected_system_path,
    launch_application, run_controlled_process,
};
