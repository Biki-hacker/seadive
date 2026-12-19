//! Intentional double-`Esc` keyboard abort guard (active only while tasks run).
//!
//! Deliberately avoids mouse/cursor polling so accidental trackpad bumps never disrupt execution.

use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use seadive_core::DesktopError;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};

const DEFAULT_DOUBLE_ESC_WINDOW: Duration = Duration::from_millis(600);
const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Deterministic rising-edge state machine detecting two `Esc` presses within `window`.
#[derive(Debug, Clone)]
pub struct DoubleEscTracker {
    window: Duration,
    last_press: Option<Instant>,
}

impl DoubleEscTracker {
    /// Creates a double-`Esc` tracker with `window` max interval between presses.
    #[must_use]
    pub const fn new(window: Duration) -> Self {
        Self {
            window,
            last_press: None,
        }
    }

    /// Records an `Esc` key-down edge at `now`, returning `true` if within `window` of the prior press.
    pub fn record_press(&mut self, now: Instant) -> bool {
        if let Some(prev) = self.last_press
            && now.saturating_duration_since(prev) <= self.window
        {
            self.last_press = None;
            return true;
        }
        self.last_press = Some(now);
        false
    }
}

/// Global-while-running `Esc`x2 watchdog firing `on_abort` cleanly when stopped or dropped.
pub struct EscAbortGuard {
    stop_tx: mpsc::SyncSender<()>,
    worker: Option<JoinHandle<()>>,
}

impl EscAbortGuard {
    /// Spawns a lightweight `25 ms` `VK_ESCAPE` double-tap detector until dropped (wakes immediately on drop).
    pub fn start<F>(on_abort: F) -> Result<Self, DesktopError>
    where
        F: Fn() + Send + 'static,
    {
        let (stop_tx, stop_rx) = mpsc::sync_channel::<()>(1);

        // Drain any stale key state held before task launch.
        // SAFETY: Querying `VK_ESCAPE` virtual key state requires no pointers.
        let mut was_down =
            unsafe { (GetAsyncKeyState(i32::from(VK_ESCAPE.0)) as u16 & 0x8000) != 0 };

        let worker = std::thread::Builder::new()
            .name("seadive-esc-guard".to_string())
            .spawn(move || {
                let mut tracker = DoubleEscTracker::new(DEFAULT_DOUBLE_ESC_WINDOW);
                loop {
                    match stop_rx.recv_timeout(POLL_INTERVAL) {
                        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    // SAFETY: Standard asynchronous key probe for intentional Esc double-tap abort.
                    let is_down =
                        unsafe { (GetAsyncKeyState(i32::from(VK_ESCAPE.0)) as u16 & 0x8000) != 0 };
                    if is_down && !was_down && tracker.record_press(Instant::now()) {
                        on_abort();
                        break;
                    }
                    was_down = is_down;
                }
            })
            .map_err(|err| DesktopError::PlatformError {
                operation: "EscAbortGuard::start",
                detail: err.to_string(),
            })?;

        Ok(Self {
            stop_tx,
            worker: Some(worker),
        })
    }
}

impl Drop for EscAbortGuard {
    fn drop(&mut self) {
        let _ = self.stop_tx.try_send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_esc_tracker_requires_two_presses_within_window() {
        let mut tracker = DoubleEscTracker::new(Duration::from_millis(600));
        let t0 = Instant::now();
        assert!(!tracker.record_press(t0));
        // Second press outside window must NOT abort; restarts window from t1.
        let t1 = t0 + Duration::from_millis(700);
        assert!(!tracker.record_press(t1));
        // Third press inside 600ms of t1 triggers abort.
        let t2 = t1 + Duration::from_millis(250);
        assert!(tracker.record_press(t2));
    }
}
