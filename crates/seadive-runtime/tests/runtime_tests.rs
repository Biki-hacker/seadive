#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::time::Duration;

use seadive_runtime::{
    CancelToken, RuntimeError, RuntimeScheduler, TaskControl, run_cancellable_timeout,
};

#[tokio::test]
async fn cancellation_interrupts_in_flight_operation_immediately() {
    let token = CancelToken::new();
    let trigger = token.clone();

    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(25)).await;
        trigger.cancel();
    });

    let start = std::time::Instant::now();
    let err = run_cancellable_timeout(&token, Duration::from_secs(5), async {
        tokio::time::sleep(Duration::from_secs(5)).await;
        Ok::<_, RuntimeError>(())
    })
    .await
    .expect_err("cancelled work must terminate early");

    assert!(matches!(err, RuntimeError::Cancelled));
    assert!(start.elapsed() < Duration::from_millis(500));
}

#[tokio::test]
async fn timeout_enforces_execution_deadline() {
    let token = CancelToken::new();
    let err = run_cancellable_timeout(&token, Duration::from_millis(30), async {
        tokio::time::sleep(Duration::from_secs(2)).await;
        Ok::<_, RuntimeError>(42)
    })
    .await
    .expect_err("slow operation must time out");

    assert!(matches!(err, RuntimeError::Timeout { .. }));
}

#[tokio::test]
async fn scheduler_enforces_single_active_desktop_task() {
    let scheduler = RuntimeScheduler::new(1);
    let token = CancelToken::new();

    let permit = scheduler
        .try_acquire_desktop_permit()
        .expect("first permit acquired");
    assert!(matches!(
        scheduler.try_acquire_desktop_permit(),
        Err(RuntimeError::Busy)
    ));

    // A waiter respecting cancellation can be interrupted while blocked on permit.
    let cancel_waiter = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancel_waiter.cancel();
    });
    let err = scheduler
        .acquire_desktop_permit(&token, Duration::from_secs(2))
        .await
        .expect_err("waiting task must cancel");
    assert!(matches!(err, RuntimeError::Cancelled));

    drop(permit);
    assert!(scheduler.try_acquire_desktop_permit().is_ok());
}

#[tokio::test]
async fn task_control_pauses_and_wakes_with_steering_note() {
    let ctrl = TaskControl::default();
    ctrl.pause();
    assert!(ctrl.is_paused());

    let trigger = ctrl.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        trigger.steer("use Edge instead");
    });

    let steered = ctrl
        .wait_if_paused_or_steered()
        .await
        .expect("steer must wake paused task without cancelling");
    assert!(steered);
    assert!(!ctrl.is_paused());
    assert!(ctrl.has_pending_steering());
    assert_eq!(ctrl.drain_steering(), vec!["use Edge instead".to_string()]);
    assert!(!ctrl.has_pending_steering());
}

#[tokio::test]
async fn task_control_cancel_aborts_paused_waiter() {
    let ctrl = TaskControl::default();
    ctrl.pause();
    let trigger = ctrl.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        trigger.cancel();
    });

    let err = ctrl
        .wait_if_paused_or_steered()
        .await
        .expect_err("cancel must unblock paused waiter");
    assert!(matches!(err, RuntimeError::Cancelled));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn task_control_notify_does_not_lose_wakeups_under_race() {
    for _ in 0..200 {
        let ctrl = TaskControl::default();
        ctrl.pause();
        let waiter = ctrl.clone();
        let w = tokio::spawn(async move { waiter.wait_if_paused_or_steered().await });
        tokio::task::yield_now().await;
        ctrl.resume();
        let res = tokio::time::timeout(Duration::from_millis(500), w)
            .await
            .expect("resume wakeup must not be lost")
            .expect("join ok")
            .expect("not cancelled");
        assert!(!res);

        let interrupt_ctrl = TaskControl::default();
        let waiter = interrupt_ctrl.clone();
        let w = tokio::spawn(async move { waiter.wait_for_interrupt().await });
        tokio::task::yield_now().await;
        interrupt_ctrl.pause();
        tokio::time::timeout(Duration::from_millis(500), w)
            .await
            .expect("interrupt wakeup must not be lost")
            .expect("join ok");
    }
}
