use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use crate::error::AgentError;
use crate::system::{
    FilesystemScope, FsEntry, LaunchedApp, ProcessResult, launch_application,
    run_controlled_process,
};
use seadive_actuation::{
    Key, MouseButton, VerificationCondition, click_screen, click_window_point, double_click_screen,
    drag_path, key_combo, key_state, mouse_button_state, move_to, scroll_notches, type_text,
    verify_condition,
};
use seadive_browser::{
    BrowserError, PooledBrowserCommand, PooledCommandOutput, discover_targets,
    execute_pooled_target_command,
};
use seadive_core::{
    ActionKind, ActionTarget, CoreError, DesktopError, FailureClass, MouseButtonKind, ScreenPoint,
    UiElementInfo, VerificationSpec,
};
use seadive_intelligence::{compile_canvas_strokes_to_screen, describe_compiled_strokes};
use seadive_perception::{DesktopObservation, observe_desktop};
use seadive_runtime::{CancelToken, RuntimeError};
use seadive_windows::{UiaClient, focus_window};

/// Output produced by executing an [`ActionKind`].
#[derive(Debug, Clone)]
pub enum ActionOutput {
    None,
    Observed(Box<DesktopObservation>),
    Element(UiElementInfo),
    Text(String),
    Entries(Vec<FsEntry>),
    Process(ProcessResult),
    Launched(LaunchedApp),
}

/// Execution and verification boundary implemented by local Windows or test runners.
pub trait ActionExecutor: Send + Sync {
    /// Executes a validated, authorized [`ActionKind`].
    fn execute<'a>(
        &'a self,
        action: &'a ActionKind,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<ActionOutput, AgentError>> + Send + 'a>>;

    /// Verifies a declarative [`VerificationSpec`] within `timeout`.
    fn verify<'a>(
        &'a self,
        spec: &'a VerificationSpec,
        timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<(), AgentError>> + Send + 'a>>;
}

/// Live Windows executor bridging [`seadive_windows`], [`seadive_perception`], [`seadive_actuation`],
/// scoped filesystem/process runners, and [`seadive_browser`].
#[derive(Clone)]
pub struct DesktopExecutor {
    uia: UiaClient,
    fs_scope: Option<Arc<FilesystemScope>>,
}

impl DesktopExecutor {
    /// Connects to the dedicated COM MTA UI Automation worker.
    pub fn connect() -> Result<Self, AgentError> {
        Ok(Self {
            uia: UiaClient::connect()?,
            fs_scope: None,
        })
    }

    /// Connects to UI Automation with Seadive's safe default user, temp/cache, and secondary drive scope.
    pub fn connect_with_user_scope(extra_roots: &[PathBuf]) -> Result<Self, AgentError> {
        let scope = FilesystemScope::with_user_defaults(extra_roots)?;
        Ok(Self {
            uia: UiaClient::connect()?,
            fs_scope: Some(Arc::new(scope)),
        })
    }

    /// Configures an authorized [`FilesystemScope`] for file and working-directory actions.
    #[must_use]
    pub fn with_filesystem_scope(mut self, scope: FilesystemScope) -> Self {
        self.fs_scope = Some(Arc::new(scope));
        self
    }

    /// Returns the active [`FilesystemScope`], if configured.
    #[must_use]
    pub fn filesystem_scope(&self) -> Option<&FilesystemScope> {
        self.fs_scope.as_deref()
    }
}

impl ActionExecutor for DesktopExecutor {
    fn execute<'a>(
        &'a self,
        action: &'a ActionKind,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<ActionOutput, AgentError>> + Send + 'a>> {
        let uia = self.uia.clone();
        let fs_scope = self.fs_scope.clone();
        let action_owned = action.clone();
        let cancel_blocking = cancel.clone();
        Box::pin(async move {
            if cancel_blocking.is_cancelled() {
                return Err(AgentError::Runtime(RuntimeError::Cancelled));
            }

            match &action_owned {
                ActionKind::Wait { duration_ms } => {
                    tokio::select! {
                        () = cancel_blocking.cancelled() => return Err(AgentError::Runtime(RuntimeError::Cancelled)),
                        () = tokio::time::sleep(Duration::from_millis(*duration_ms)) => return Ok(ActionOutput::None),
                    }
                }
                ActionKind::RunProcess {
                    executable,
                    args,
                    working_dir,
                } => {
                    let result = run_controlled_process(
                        executable,
                        args,
                        working_dir.as_deref(),
                        fs_scope.as_deref(),
                        256 * 1024,
                        Duration::from_secs(30),
                        &cancel_blocking,
                    )
                    .await?;
                    // Return exit_code/stdout/stderr directly so tools like findstr/rg/robocopy
                    // (which use non-zero exit codes meaningfully) do not trigger false fatal turns.
                    return Ok(ActionOutput::Process(result));
                }
                ActionKind::BrowserNavigate { .. }
                | ActionKind::BrowserExtract { .. }
                | ActionKind::BrowserClick { .. }
                | ActionKind::BrowserType { .. } => {
                    return execute_browser_action(&action_owned, &cancel_blocking).await;
                }
                _ => {}
            }

            tokio::task::spawn_blocking(move || {
                execute_blocking(&uia, fs_scope.as_deref(), &action_owned, &cancel_blocking)
            })
            .await
            .map_err(|e| AgentError::Failure {
                class: FailureClass::Fatal,
                detail: format!("blocking executor panicked: {e}"),
            })?
        })
    }

    fn verify<'a>(
        &'a self,
        spec: &'a VerificationSpec,
        timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<(), AgentError>> + Send + 'a>> {
        let uia = self.uia.clone();
        let fs_scope = self.fs_scope.clone();
        let spec_owned = spec.clone();
        Box::pin(async move {
            if matches!(spec_owned, VerificationSpec::None) {
                return Ok(());
            }
            if let VerificationSpec::BrowserTabClosed {
                endpoint_port,
                target_id,
            } = &spec_owned
            {
                return verify_browser_tab_closed(*endpoint_port, target_id, timeout).await;
            }
            tokio::task::spawn_blocking(move || {
                verify_blocking(&uia, fs_scope.as_deref(), &spec_owned, timeout)
            })
            .await
            .map_err(|e| AgentError::Failure {
                class: FailureClass::Fatal,
                detail: format!("blocking verifier panicked: {e}"),
            })?
        })
    }
}

async fn verify_browser_tab_closed(
    port: u16,
    target_id: &str,
    timeout: Duration,
) -> Result<(), AgentError> {
    if port == 0 || target_id.trim().is_empty() {
        return Err(AgentError::Failure {
            class: FailureClass::ValidationFailed,
            detail: "browser tab verification requires a non-zero CDP port and target_id"
                .to_string(),
        });
    }
    let cancel = CancelToken::new();
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let probe_timeout = remaining
            .min(Duration::from_millis(250))
            .max(Duration::from_millis(1));
        match discover_targets(port, probe_timeout, &cancel).await {
            Ok(targets) => {
                if !targets.iter().any(|t| t.id == target_id) {
                    return Ok(());
                }
            }
            Err(BrowserError::CdpUnavailable { .. }) => {}
            Err(
                err @ (BrowserError::InvalidArgument { .. }
                | BrowserError::UntrustedEndpoint { .. }),
            ) => {
                return Err(AgentError::Failure {
                    class: FailureClass::ValidationFailed,
                    detail: err.to_string(),
                });
            }
            Err(
                BrowserError::Timeout { .. }
                | BrowserError::TargetNotFound { .. }
                | BrowserError::ProtocolError { .. },
            ) => {}
            Err(BrowserError::Cancelled) => {
                return Err(AgentError::Runtime(RuntimeError::Cancelled));
            }
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return Err(AgentError::Failure {
                class: FailureClass::Timeout,
                detail: format!(
                    "verification timed out after {} ms waiting for: browser tab {target_id} closed on CDP port {port}",
                    timeout.as_millis()
                ),
            });
        }
        tokio::time::sleep(Duration::from_millis(25).min(deadline.saturating_duration_since(now)))
            .await;
    }
}

async fn execute_browser_action(
    action: &ActionKind,
    cancel: &CancelToken,
) -> Result<ActionOutput, AgentError> {
    let timeout = if matches!(action, ActionKind::BrowserNavigate { .. }) {
        Duration::from_secs(15)
    } else {
        Duration::from_secs(5)
    };
    let (port, target_id, command) = match action {
        ActionKind::BrowserNavigate {
            endpoint_port,
            target_id,
            url,
        } => (
            *endpoint_port,
            target_id.as_deref(),
            PooledBrowserCommand::Navigate { url },
        ),
        ActionKind::BrowserExtract {
            endpoint_port,
            target_id,
            selector,
        } => (
            *endpoint_port,
            target_id.as_deref(),
            PooledBrowserCommand::ExtractText { selector },
        ),
        ActionKind::BrowserClick {
            endpoint_port,
            target_id,
            selector,
        } => (
            *endpoint_port,
            target_id.as_deref(),
            PooledBrowserCommand::ClickSelector { selector },
        ),
        ActionKind::BrowserType {
            endpoint_port,
            target_id,
            selector,
            text,
        } => (
            *endpoint_port,
            target_id.as_deref(),
            PooledBrowserCommand::TypeSelector { selector, text },
        ),
        _ => unreachable!(),
    };

    let (_, output) =
        execute_pooled_target_command(port, target_id, command, timeout, cancel).await?;
    Ok(match output {
        PooledCommandOutput::Text(text) => ActionOutput::Text(text),
        _ => ActionOutput::None,
    })
}

fn require_fs_scope(scope: Option<&FilesystemScope>) -> Result<&FilesystemScope, AgentError> {
    scope.ok_or_else(|| {
        AgentError::Core(CoreError::PermissionDenied {
            reason: "no FilesystemScope configured on DesktopExecutor".to_string(),
        })
    })
}

fn execute_blocking(
    uia: &UiaClient,
    fs_scope: Option<&FilesystemScope>,
    action: &ActionKind,
    cancel: &CancelToken,
) -> Result<ActionOutput, AgentError> {
    match action {
        ActionKind::Observe { window, capture } => {
            let timeout = if *capture {
                Some(Duration::from_secs(3))
            } else {
                None
            };
            let obs = observe_desktop(uia, *window, 14, 140, timeout)?;
            Ok(ActionOutput::Observed(Box::new(obs)))
        }
        ActionKind::FocusWindow { window } => {
            focus_window(*window)?;
            Ok(ActionOutput::None)
        }
        ActionKind::InvokeControl { target } => {
            let el = uia.invoke(target)?;
            Ok(ActionOutput::Element(el))
        }
        ActionKind::SetControlValue { target, value } => {
            let el = uia.set_value(target, value)?;
            Ok(ActionOutput::Element(el))
        }
        ActionKind::SelectControlItem { target } => {
            let el = uia.select(target)?;
            Ok(ActionOutput::Element(el))
        }
        ActionKind::MoveMouse { target } => {
            let pt = resolve_desktop_point(uia, target)?;
            move_to(pt)?;
            Ok(ActionOutput::None)
        }
        ActionKind::Click { target, button } => {
            click_target(uia, target, to_mouse_button(*button))?;
            Ok(ActionOutput::None)
        }
        ActionKind::DoubleClick { target } => {
            double_click_target(uia, target)?;
            Ok(ActionOutput::None)
        }
        ActionKind::Drag { button, points } => {
            drag_path(points, to_mouse_button(*button))?;
            let summary = match (points.first(), points.last()) {
                (Some(a), Some(z)) => {
                    format!(
                        "drag pts={} ({},{})->({},{})",
                        points.len(),
                        a.x,
                        a.y,
                        z.x,
                        z.y
                    )
                }
                _ => format!("drag pts={}", points.len()),
            };
            Ok(ActionOutput::Text(summary))
        }
        ActionKind::DrawCanvas {
            canvas_rect,
            preserve_aspect,
            strokes,
        } => {
            let compiled =
                compile_canvas_strokes_to_screen(*canvas_rect, *preserve_aspect, strokes);
            for stroke in &compiled {
                if cancel.is_cancelled() {
                    return Err(AgentError::Runtime(RuntimeError::Cancelled));
                }
                if stroke.points.len() >= 2 {
                    drag_path(&stroke.points, MouseButton::Left)?;
                }
            }
            Ok(ActionOutput::Text(describe_compiled_strokes(&compiled)))
        }
        ActionKind::Scroll {
            target,
            delta_x,
            delta_y,
        } => {
            let pt = match target {
                Some(t) => Some(resolve_desktop_point(uia, t)?),
                None => None,
            };
            scroll_notches(pt, *delta_x, *delta_y)?;
            Ok(ActionOutput::None)
        }
        ActionKind::MouseHold {
            target,
            button,
            down,
        } => {
            let pt = match target {
                Some(t) => Some(resolve_desktop_point(uia, t)?),
                None => None,
            };
            mouse_button_state(pt, to_mouse_button(*button), *down)?;
            Ok(ActionOutput::None)
        }
        ActionKind::TypeText { target, text } => {
            if let Some(t) = target {
                click_target(uia, t, MouseButton::Left)?;
            }
            type_text(text)?;
            Ok(ActionOutput::None)
        }
        ActionKind::PressKey { keys } => {
            let parsed: Result<Vec<Key>, DesktopError> =
                keys.iter().map(|s| Key::from_name(s)).collect();
            key_combo(&parsed?)?;
            Ok(ActionOutput::None)
        }
        ActionKind::KeyHold { keys, down } => {
            let parsed: Result<Vec<Key>, DesktopError> =
                keys.iter().map(|s| Key::from_name(s)).collect();
            key_state(&parsed?, *down)?;
            Ok(ActionOutput::None)
        }
        ActionKind::LaunchApp {
            executable,
            args,
            working_dir,
        } => {
            let launched = launch_application(executable, args, working_dir.as_deref(), fs_scope)?;
            Ok(ActionOutput::Launched(launched))
        }
        ActionKind::FsList { path } => {
            let entries = require_fs_scope(fs_scope)?.list_dir(path, 256)?;
            Ok(ActionOutput::Entries(entries))
        }
        ActionKind::FsRead { path } => {
            let text = require_fs_scope(fs_scope)?.read_file(path, 512 * 1024)?;
            Ok(ActionOutput::Text(text))
        }
        ActionKind::FsWrite {
            path,
            content,
            create_dirs,
        } => {
            let _ = require_fs_scope(fs_scope)?.write_file(path, content, *create_dirs)?;
            Ok(ActionOutput::None)
        }
        ActionKind::FsDelete { path } => {
            require_fs_scope(fs_scope)?.delete_file(path)?;
            Ok(ActionOutput::None)
        }
        ActionKind::Wait { .. }
        | ActionKind::RunProcess { .. }
        | ActionKind::BrowserNavigate { .. }
        | ActionKind::BrowserExtract { .. }
        | ActionKind::BrowserClick { .. }
        | ActionKind::BrowserType { .. }
        | ActionKind::AnnotateScreen { .. } => Ok(ActionOutput::None),
    }
}

const fn to_mouse_button(button: MouseButtonKind) -> MouseButton {
    match button {
        MouseButtonKind::Left => MouseButton::Left,
        MouseButtonKind::Right => MouseButton::Right,
        MouseButtonKind::Middle => MouseButton::Middle,
    }
}

pub(crate) fn resolve_desktop_point(
    uia: &UiaClient,
    target: &ActionTarget,
) -> Result<ScreenPoint, AgentError> {
    match target {
        ActionTarget::ScreenPoint(pt) => Ok(*pt),
        ActionTarget::WindowPoint(pt) => {
            let info = seadive_windows::inspect_window(pt.window)?;
            if info.is_minimized || !info.is_visible {
                return Err(DesktopError::InvalidCoordinates {
                    reason: format!("target window {} is minimized or hidden", pt.window),
                }
                .into());
            }
            Ok(seadive_core::resolve_window_relative_point(info.rect, *pt)?)
        }
        ActionTarget::UiaElement(ui_ref) => {
            let matches = uia.find_elements(ui_ref.window, &ui_ref.fallback_query)?;
            let found = matches
                .into_iter()
                .find(|e| ui_ref.runtime_id.is_empty() || e.runtime_id == ui_ref.runtime_id)
                .ok_or_else(|| DesktopError::ElementUnavailable {
                    detail: "UIA target not found".to_string(),
                })?;
            Ok(found
                .bounding_rect
                .center()
                .ok_or_else(|| DesktopError::InvalidCoordinates {
                    reason: "UIA target has empty bounding rectangle".to_string(),
                })?)
        }
        ActionTarget::WindowHandle(id) => {
            let info = seadive_windows::inspect_window(*id)?;
            if info.is_minimized || !info.is_visible {
                return Err(DesktopError::InvalidCoordinates {
                    reason: format!("target window {id} is minimized or hidden"),
                }
                .into());
            }
            Ok(info
                .rect
                .center()
                .ok_or_else(|| DesktopError::InvalidCoordinates {
                    reason: format!("window {id} has empty bounding rectangle"),
                })?)
        }
        ActionTarget::BrowserDom { .. } => Err(AgentError::Failure {
            class: FailureClass::Fatal,
            detail: "BrowserDom targets require browser CDP actions".to_string(),
        }),
        ActionTarget::ElementId(id) => Err(AgentError::Failure {
            class: FailureClass::ValidationFailed,
            detail: format!("unresolved element_id #{id}"),
        }),
    }
}

fn click_target(
    uia: &UiaClient,
    target: &ActionTarget,
    btn: MouseButton,
) -> Result<(), AgentError> {
    match target {
        ActionTarget::ScreenPoint(pt) => click_screen(*pt, btn)?,
        ActionTarget::WindowPoint(pt) => click_window_point(*pt, btn)?,
        ActionTarget::UiaElement(ui_ref) => {
            if btn == MouseButton::Left {
                match uia.invoke(ui_ref) {
                    Ok(_) => return Ok(()),
                    Err(DesktopError::PatternUnsupported { .. }) => {
                        if uia.select(ui_ref).is_ok() {
                            return Ok(());
                        }
                    }
                    Err(DesktopError::ElementUnavailable { .. }) => {
                        // Fall through to coordinate lookup only if invoke failed due to missing pattern/UI proxy.
                    }
                    Err(other) => return Err(other.into()),
                }
            }
            let center = resolve_desktop_point(uia, target)?;
            click_screen(center, btn)?;
        }
        ActionTarget::WindowHandle(id) => {
            focus_window(*id)?;
        }
        ActionTarget::BrowserDom { .. } => {
            return Err(AgentError::Failure {
                class: FailureClass::Fatal,
                detail: "BrowserDom targets require browser CDP actions".to_string(),
            });
        }
        ActionTarget::ElementId(id) => {
            return Err(AgentError::Failure {
                class: FailureClass::ValidationFailed,
                detail: format!("unresolved element_id #{id}"),
            });
        }
    }
    Ok(())
}

fn double_click_target(uia: &UiaClient, target: &ActionTarget) -> Result<(), AgentError> {
    let center = resolve_desktop_point(uia, target)?;
    double_click_screen(center)?;
    Ok(())
}

fn verify_blocking(
    uia: &UiaClient,
    fs_scope: Option<&FilesystemScope>,
    spec: &VerificationSpec,
    timeout: Duration,
) -> Result<(), AgentError> {
    if let VerificationSpec::FileExists { path } = spec {
        let sc = require_fs_scope(fs_scope)?;
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if sc
                .validate_existing(path)
                .map(|p| p.is_file())
                .unwrap_or(false)
            {
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                return Err(AgentError::Failure {
                    class: FailureClass::Timeout,
                    detail: format!(
                        "verified file `{}` does not exist inside scope",
                        path.display()
                    ),
                });
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    let cond = match spec {
        VerificationSpec::None | VerificationSpec::FileExists { .. } => return Ok(()),
        VerificationSpec::BrowserTabClosed { .. } => {
            return Err(AgentError::Failure {
                class: FailureClass::Fatal,
                detail: "browser tab verification must run asynchronously".to_string(),
            });
        }
        VerificationSpec::WindowActive { window } => VerificationCondition::WindowActive(*window),
        VerificationSpec::WindowClosed { window } => VerificationCondition::WindowClosed(*window),
        VerificationSpec::ElementPresent { window, query } => {
            VerificationCondition::ElementPresent {
                window: *window,
                query: query.clone(),
            }
        }
        VerificationSpec::ElementValueEquals { target, expected } => {
            VerificationCondition::ElementValueEquals {
                target: target.clone(),
                expected: expected.clone(),
            }
        }
    };
    verify_condition(Some(uia), &cond, timeout)?;
    Ok(())
}
