use std::time::{Duration, Instant};

use seadive_core::{DesktopError, UiQuery, UiTargetRef, WindowId};
use seadive_windows::{HighResTimer, UiaClient, active_window, inspect_window};

/// Declarative post-action verification condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerificationCondition {
    /// Target window is the active foreground window.
    WindowActive(WindowId),
    /// Target window has been closed or destroyed.
    WindowClosed(WindowId),
    /// At least one matching UI element exists inside `window`.
    ElementPresent { window: WindowId, query: UiQuery },
    /// UIA `ValuePattern` value equals `expected`.
    ElementValueEquals {
        target: UiTargetRef,
        expected: String,
    },
}

/// Polls `check` at `poll_interval` until it returns `Ok(true)` or `timeout` elapses.
pub fn verify_until<F>(
    description: impl Into<String>,
    timeout: Duration,
    poll_interval: Duration,
    mut check: F,
) -> Result<(), DesktopError>
where
    F: FnMut() -> Result<bool, DesktopError>,
{
    let condition = description.into();
    let deadline = Instant::now() + timeout;
    let max_step = poll_interval.max(Duration::from_millis(3));
    let mut step = Duration::from_millis(1).min(max_step);
    let timer = HighResTimer::new();

    loop {
        if check()? {
            return Ok(());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(DesktopError::VerificationTimeout {
                condition,
                timeout_ms: timeout.as_millis() as u64,
            });
        }
        timer.sleep(remaining.min(step));
        step = step.saturating_mul(2).min(max_step);
    }
}

/// Evaluates a [`VerificationCondition`] against live desktop state until satisfied or timed out.
pub fn verify_condition(
    uia: Option<&UiaClient>,
    condition: &VerificationCondition,
    timeout: Duration,
) -> Result<(), DesktopError> {
    let poll = Duration::from_millis(15);
    match condition {
        VerificationCondition::WindowActive(id) => {
            verify_until(format!("window {id} active"), timeout, poll, || {
                Ok(active_window().map(|w| w.id == *id).unwrap_or(false))
            })
        }
        VerificationCondition::WindowClosed(id) => verify_until(
            format!("window {id} closed"),
            timeout,
            poll,
            || match inspect_window(*id) {
                Err(DesktopError::WindowNotFound { .. }) => Ok(true),
                Ok(_) => Ok(false),
                Err(other) => Err(other),
            },
        ),
        VerificationCondition::ElementPresent { window, query } => {
            let client = uia.ok_or_else(|| DesktopError::ElementUnavailable {
                detail: "UiaClient required to verify ElementPresent".to_string(),
            })?;
            verify_until(
                format!("element present in window {window}"),
                timeout,
                poll,
                || match client.find_elements(*window, query) {
                    Ok(found) => Ok(!found.is_empty()),
                    Err(
                        DesktopError::ElementUnavailable { .. } | DesktopError::StaleElement { .. },
                    ) => Ok(false),
                    Err(other) => Err(other),
                },
            )
        }
        VerificationCondition::ElementValueEquals { target, expected } => {
            let client = uia.ok_or_else(|| DesktopError::ElementUnavailable {
                detail: "UiaClient required to verify ElementValueEquals".to_string(),
            })?;
            verify_until(
                format!("element value equals `{expected}`"),
                timeout,
                poll,
                || match client.get_value(target) {
                    Ok(actual) => Ok(actual == *expected),
                    Err(
                        DesktopError::ElementUnavailable { .. } | DesktopError::StaleElement { .. },
                    ) => Ok(false),
                    Err(other) => Err(other),
                },
            )
        }
    }
}
