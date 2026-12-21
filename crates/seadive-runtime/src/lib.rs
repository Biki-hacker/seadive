#![forbid(unsafe_code)]
//! Bounded async runtime scheduler, timeout enforcement, and cancellation for Seadive.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use seadive_core::FailureClass;
use thiserror::Error;
use tokio::sync::{Notify, Semaphore, SemaphorePermit, TryAcquireError, broadcast, watch};

/// Errors produced by runtime scheduling, timeouts, and cancellation.
#[derive(Debug, Error)]
pub enum RuntimeError {
    /// Operation was cancelled via [`CancelToken`].
    #[error("operation cancelled")]
    Cancelled,

    /// Operation exceeded its configured deadline.
    #[error("operation timed out after {timeout_ms} ms")]
    Timeout { timeout_ms: u64 },

    /// Another exclusive desktop-control task is already active.
    #[error("desktop runtime is busy executing another task")]
    Busy,

    /// Internal runtime synchronization closed unexpectedly.
    #[error("runtime scheduler closed")]
    Closed,
}

impl RuntimeError {
    /// Maps the runtime error to a [`FailureClass`] for recovery decisions.
    #[must_use]
    pub const fn failure_class(&self) -> FailureClass {
        match self {
            Self::Cancelled => FailureClass::Cancelled,
            Self::Timeout { .. } => FailureClass::Timeout,
            Self::Busy => FailureClass::Transient,
            Self::Closed => FailureClass::Fatal,
        }
    }
}

#[derive(Debug)]
struct CancelState {
    flag: AtomicBool,
    tx: watch::Sender<bool>,
}

/// Cooperative cancellation handle propagated through tasks and action steps.
#[derive(Debug, Clone)]
pub struct CancelToken {
    state: Arc<CancelState>,
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    /// Creates an active, uncancelled token.
    #[must_use]
    pub fn new() -> Self {
        let (tx, _rx) = watch::channel(false);
        Self {
            state: Arc::new(CancelState {
                flag: AtomicBool::new(false),
                tx,
            }),
        }
    }

    /// Triggers cancellation and wakes all pending tasks immediately.
    pub fn cancel(&self) {
        self.state.flag.store(true, Ordering::SeqCst);
        let _ = self.state.tx.send_replace(true);
    }

    /// Returns `true` if cancellation has been requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.state.flag.load(Ordering::SeqCst)
    }

    /// Resolves when cancellation is requested (immediately if already cancelled).
    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        let mut rx = self.state.tx.subscribe();
        if self.is_cancelled() || *rx.borrow_and_update() {
            return;
        }
        while rx.changed().await.is_ok() {
            if self.is_cancelled() || *rx.borrow() {
                return;
            }
        }
    }
}

#[derive(Debug)]
struct TaskControlInner {
    paused: AtomicBool,
    steering_queue: Mutex<VecDeque<String>>,
    notify: Notify,
}

/// Shared mid-flight pause, resume, steering, and cancellation handle.
#[derive(Debug, Clone)]
pub struct TaskControl {
    cancel: CancelToken,
    inner: Arc<TaskControlInner>,
}

impl Default for TaskControl {
    fn default() -> Self {
        Self::new(CancelToken::new())
    }
}

impl TaskControl {
    /// Creates an active control handle backed by `cancel`.
    #[must_use]
    pub fn new(cancel: CancelToken) -> Self {
        Self {
            cancel,
            inner: Arc::new(TaskControlInner {
                paused: AtomicBool::new(false),
                steering_queue: Mutex::new(VecDeque::new()),
                notify: Notify::new(),
            }),
        }
    }

    /// Underlying cancellation handle.
    #[must_use]
    pub fn cancel_token(&self) -> &CancelToken {
        &self.cancel
    }

    /// Requests task cancellation and wakes any paused waiter.
    pub fn cancel(&self) {
        self.cancel.cancel();
        self.inner.notify.notify_waiters();
    }

    /// Returns `true` if cancelled.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Pauses further step dispatch before the next action.
    pub fn pause(&self) {
        self.inner.paused.store(true, Ordering::SeqCst);
        self.inner.notify.notify_waiters();
    }

    /// Resumes execution without injecting a new steering note.
    pub fn resume(&self) {
        self.inner.paused.store(false, Ordering::SeqCst);
        self.inner.notify.notify_waiters();
    }

    /// Returns `true` while execution is paused.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.inner.paused.load(Ordering::SeqCst)
    }

    /// Enqueues a context-aware steering instruction and resumes paused waiters.
    pub fn steer(&self, note: impl Into<String>) {
        let raw = note.into();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        let mut queue = self
            .inner
            .steering_queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if trimmed.len() == raw.len() {
            queue.push_back(raw);
        } else {
            queue.push_back(trimmed.to_string());
        }
        drop(queue);
        self.inner.paused.store(false, Ordering::SeqCst);
        self.inner.notify.notify_waiters();
    }

    /// Returns `true` if unconsumed steering instructions are queued.
    #[must_use]
    pub fn has_pending_steering(&self) -> bool {
        !self
            .inner
            .steering_queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }

    /// Drains queued steering instructions in FIFO order.
    #[must_use]
    pub fn drain_steering(&self) -> Vec<String> {
        self.inner
            .steering_queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .drain(..)
            .collect()
    }

    /// Blocks while paused; returns `Ok(true)` if steering is pending, `Ok(false)` otherwise.
    pub async fn wait_if_paused_or_steered(&self) -> Result<bool, RuntimeError> {
        loop {
            if self.is_cancelled() {
                return Err(RuntimeError::Cancelled);
            }
            if self.has_pending_steering() {
                self.inner.paused.store(false, Ordering::SeqCst);
                return Ok(true);
            }
            if !self.is_paused() {
                return Ok(false);
            }
            let notified = self.inner.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if !self.is_paused() || self.is_cancelled() || self.has_pending_steering() {
                continue;
            }
            tokio::select! {
                biased;
                () = self.cancel.cancelled() => return Err(RuntimeError::Cancelled),
                () = &mut notified => {}
            }
        }
    }

    /// Resolves as soon as the task is cancelled, paused, or receives a steering prompt.
    pub async fn wait_for_interrupt(&self) {
        loop {
            if self.is_cancelled() || self.is_paused() || self.has_pending_steering() {
                return;
            }
            let notified = self.inner.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_cancelled() || self.is_paused() || self.has_pending_steering() {
                return;
            }
            tokio::select! {
                biased;
                () = self.cancel.cancelled() => return,
                () = &mut notified => {}
            }
        }
    }
}

/// Exclusive permit ensuring only one active desktop-control task runs at a time.
#[derive(Debug)]
pub struct DesktopPermit<'a> {
    _permit: SemaphorePermit<'a>,
}

/// Bounded scheduler guarding exclusive desktop actuation concurrency.
#[derive(Debug)]
pub struct RuntimeScheduler {
    desktop_permits: Semaphore,
}

impl Default for RuntimeScheduler {
    fn default() -> Self {
        Self::new(1)
    }
}

impl RuntimeScheduler {
    /// Creates a scheduler permitting at most `max_concurrent_desktop_tasks.max(1)` active desktop tasks.
    #[must_use]
    pub fn new(max_concurrent_desktop_tasks: usize) -> Self {
        Self {
            desktop_permits: Semaphore::new(max_concurrent_desktop_tasks.max(1)),
        }
    }

    /// Attempts to acquire an exclusive desktop permit immediately without waiting.
    pub fn try_acquire_desktop_permit(&self) -> Result<DesktopPermit<'_>, RuntimeError> {
        match self.desktop_permits.try_acquire() {
            Ok(permit) => Ok(DesktopPermit { _permit: permit }),
            Err(TryAcquireError::NoPermits) => Err(RuntimeError::Busy),
            Err(TryAcquireError::Closed) => Err(RuntimeError::Closed),
        }
    }

    /// Waits up to `timeout` for a desktop permit unless `cancel` triggers first.
    pub async fn acquire_desktop_permit(
        &self,
        cancel: &CancelToken,
        timeout: Duration,
    ) -> Result<DesktopPermit<'_>, RuntimeError> {
        if cancel.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        let acquire_fut = async {
            self.desktop_permits
                .acquire()
                .await
                .map(|permit| DesktopPermit { _permit: permit })
                .map_err(|_| RuntimeError::Closed)
        };
        run_cancellable_timeout(cancel, timeout, acquire_fut).await
    }
}

/// Runs `fut` with an explicit deadline and immediate cancellation interruption.
pub async fn run_cancellable_timeout<F, T>(
    cancel: &CancelToken,
    timeout: Duration,
    fut: F,
) -> Result<T, RuntimeError>
where
    F: Future<Output = Result<T, RuntimeError>>,
{
    if cancel.is_cancelled() {
        return Err(RuntimeError::Cancelled);
    }

    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(RuntimeError::Cancelled),
        timed = tokio::time::timeout(timeout, fut) => match timed {
            Ok(inner) => inner,
            Err(_) => Err(RuntimeError::Timeout {
                timeout_ms: u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
            }),
        }
    }
}

/// Top-level native window transition kind emitted by task-scoped watchers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowEventKind {
    Foreground,
    Shown,
    Destroyed,
}

/// Lightweight in-process event published while a task executes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeEvent {
    WindowChanged {
        reason: WindowEventKind,
    },
    BrowserDomChanged {
        port: u16,
        target_id: String,
        revision: u64,
    },
    BrowserNetworkIdle {
        port: u16,
        target_id: String,
    },
}

/// In-process task-scoped event bus pairing `broadcast` fan-out with a lossless `watch` revision.
#[derive(Debug, Clone)]
pub struct EventBus {
    tx: broadcast::Sender<RuntimeEvent>,
    rev_tx: watch::Sender<u64>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(64)
    }
}

impl EventBus {
    /// Creates an in-process bus holding up to `capacity` recent broadcast events.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let (tx, _rx) = broadcast::channel(capacity.max(1));
        let (rev_tx, _rev_rx) = watch::channel(0u64);
        Self { tx, rev_tx }
    }

    /// Publishes `event` to active subscribers and monotonically advances the watch revision.
    pub fn publish(&self, event: RuntimeEvent) {
        self.rev_tx.send_modify(|rev| *rev = rev.wrapping_add(1));
        let _ = self.tx.send(event);
    }

    /// Subscribes to the broadcast stream of recent events.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<RuntimeEvent> {
        self.tx.subscribe()
    }

    /// Subscribes to the lossless monotonic revision counter.
    #[must_use]
    pub fn watch_revision(&self) -> watch::Receiver<u64> {
        self.rev_tx.subscribe()
    }

    /// Returns the latest published revision counter.
    #[must_use]
    pub fn revision(&self) -> u64 {
        *self.rev_tx.borrow()
    }
}
