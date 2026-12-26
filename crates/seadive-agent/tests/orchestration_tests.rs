#![allow(clippy::expect_used, clippy::unwrap_used, unsafe_code)]

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use seadive_agent::{
    ActionExecutor, ActionOutput, AgentError, AgentEvent, AgentEventSink, AgentLoopConfig,
    DesktopExecutor, LoopObserver, Orchestrator, TurnSnapshot, UiOverlaySink,
};
use seadive_browser::{BrowserDomSnapshot, DomElementInfo};
use seadive_core::{
    ActionId, ActionKind, ActionStep, AnnotationColor, AnnotationMode, AnnotationShape,
    FailureClass, OverlayAnchor, Rect, ScreenAnnotation, ScreenPoint, TaskId, TaskState, UiQuery,
    UiTargetRef, VerificationSpec, WindowId, WindowInfo,
};
use seadive_intelligence::{
    CompactContext, IntelligenceError, IntelligenceProvider, MockProvider, TurnPlan,
};
use seadive_memory::{
    MemoryStore, WorkflowDefinition, WorkflowPreconditionContext, WorkflowStepSpec,
};
use seadive_perception::DesktopObservation;
use seadive_runtime::{CancelToken, TaskControl};
use seadive_safety::{ApprovalDecision, ApprovalHandler};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    BS_PUSHBUTTON, CreateWindowExW, DefWindowProcW, DispatchMessageW, ES_AUTOHSCROLL, GetMessageW,
    HMENU, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SW_SHOWNOACTIVATE, ShowWindow,
    TranslateMessage, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_DESTROY, WNDCLASSW, WS_BORDER,
    WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

struct ApproveAll;
impl ApprovalHandler for ApproveAll {
    fn decide(&self, _step: &ActionStep, _fingerprint: &str) -> ApprovalDecision {
        ApprovalDecision::Approve
    }
}

struct ScriptedExecutor {
    calls: AtomicU32,
    fail_first_attempts: u32,
    verify_already_true: bool,
    step_delay: Duration,
}

impl ActionExecutor for ScriptedExecutor {
    fn execute<'a>(
        &'a self,
        _action: &'a ActionKind,
        _cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<ActionOutput, AgentError>> + Send + 'a>> {
        Box::pin(async move {
            if !self.step_delay.is_zero() {
                tokio::time::sleep(self.step_delay).await;
            }
            let attempt = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            if attempt <= self.fail_first_attempts {
                return Err(AgentError::Failure {
                    class: FailureClass::Transient,
                    detail: format!("transient failure on attempt {attempt}"),
                });
            }
            Ok(ActionOutput::None)
        })
    }

    fn verify<'a>(
        &'a self,
        spec: &'a VerificationSpec,
        _timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<(), AgentError>> + Send + 'a>> {
        Box::pin(async move {
            if matches!(spec, VerificationSpec::None) {
                return Ok(());
            }
            if self.verify_already_true
                || self.calls.load(Ordering::SeqCst) > self.fail_first_attempts
            {
                Ok(())
            } else {
                Err(AgentError::Failure {
                    class: FailureClass::Timeout,
                    detail: "verification not yet satisfied".to_string(),
                })
            }
        })
    }
}

#[tokio::test]
async fn unapproved_modifying_action_stops_before_execution() {
    let orchestrator = Orchestrator::default();
    let executor = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let cancel = CancelToken::new();

    let steps = vec![ActionStep {
        id: ActionId(1),
        action: ActionKind::TypeText {
            target: None,
            text: "hello".to_string(),
        },
        timeout_ms: 500,
        verification: VerificationSpec::None,
    }];

    let report = orchestrator
        .execute_plan(TaskId(1), steps, &executor, None, &cancel)
        .await;

    assert_eq!(report.final_state, TaskState::Failed);
    assert_eq!(executor.calls.load(Ordering::SeqCst), 0);
    assert_eq!(report.audit.len(), 1);
}

#[tokio::test]
async fn bounded_recovery_retries_safe_action_and_skips_retry_if_goal_already_achieved() {
    let orchestrator = Orchestrator::new(2);
    let target = UiTargetRef {
        window: WindowId(10),
        runtime_id: vec![1],
        fallback_query: UiQuery::default(),
    };

    // Case 1: transient failure on safe SetControlValue, verification fails -> retries once and succeeds.
    let retry_exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 1,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let step = ActionStep {
        id: ActionId(10),
        action: ActionKind::SetControlValue {
            target: target.clone(),
            value: "ok".to_string(),
        },
        timeout_ms: 1000,
        verification: VerificationSpec::ElementValueEquals {
            target: target.clone(),
            expected: "ok".to_string(),
        },
    };
    let report = orchestrator
        .execute_plan(
            TaskId(2),
            vec![step.clone()],
            &retry_exec,
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;
    assert_eq!(report.final_state, TaskState::Completed);
    assert_eq!(retry_exec.calls.load(Ordering::SeqCst), 2);

    // Case 2: goal already achieved during recovery -> no redundant retry!
    let already_exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 1,
        verify_already_true: true,
        step_delay: Duration::ZERO,
    };
    let report2 = orchestrator
        .execute_plan(
            TaskId(3),
            vec![step],
            &already_exec,
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;
    assert_eq!(report2.final_state, TaskState::Completed);
    assert_eq!(already_exec.calls.load(Ordering::SeqCst), 1);

    // Case 3: retry budget exhausted fails cleanly without exceeding max_recovery_attempts + 1 calls.
    let exhausted_exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 10,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let fail_step = ActionStep {
        id: ActionId(11),
        action: ActionKind::Observe {
            window: None,
            capture: false,
        },
        timeout_ms: 500,
        verification: VerificationSpec::None,
    };
    let report3 = orchestrator
        .execute_plan(
            TaskId(4),
            vec![fail_step],
            &exhausted_exec,
            None,
            &CancelToken::new(),
        )
        .await;
    assert_eq!(report3.final_state, TaskState::Failed);
    assert_eq!(exhausted_exec.calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn cancellation_aborts_running_workflow_cleanly() {
    let orchestrator = Orchestrator::default();
    let executor = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::from_secs(3),
    };
    let cancel = CancelToken::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(25)).await;
        trigger.cancel();
    });

    let steps = vec![ActionStep {
        id: ActionId(1),
        action: ActionKind::Observe {
            window: None,
            capture: false,
        },
        timeout_ms: 5000,
        verification: VerificationSpec::None,
    }];

    let report = orchestrator
        .execute_plan(TaskId(4), steps, &executor, None, &cancel)
        .await;
    assert_eq!(report.final_state, TaskState::Cancelled);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{GWLP_USERDATA, GetWindowLongPtrW};
    if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const AtomicU32;
    if !ptr.is_null() && msg == WM_COMMAND && (wparam.0 & 0xFFFF) == 201 {
        unsafe { (&*ptr).fetch_add(1, Ordering::SeqCst) };
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

struct Win32WorkflowHost {
    id: WindowId,
    clicks: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl Win32WorkflowHost {
    fn spawn() -> Self {
        let (tx, rx) = mpsc::channel();
        let clicks = Arc::new(AtomicU32::new(0));
        let clicks_ref = Arc::clone(&clicks);
        let thread = std::thread::spawn(move || unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{GWLP_USERDATA, SetWindowLongPtrW};
            let hinst = GetModuleHandleW(None).expect("module handle");
            let class_name: Vec<u16> =
                format!("SeadiveAgentHost_{:?}\0", std::thread::current().id())
                    .encode_utf16()
                    .collect();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as *mut _),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                Default::default(),
                PCWSTR(class_name.as_ptr()),
                w!("Seadive Orchestration Host"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                160,
                160,
                320,
                180,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .expect("create window");
            let _btn = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!("RunStep"),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32),
                20,
                20,
                100,
                30,
                Some(hwnd),
                Some(HMENU(201 as *mut _)),
                Some(hinst.into()),
                None,
            )
            .expect("create button");
            let _edit = CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                w!("start"),
                WS_CHILD | WS_VISIBLE | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                20,
                70,
                200,
                28,
                Some(hwnd),
                Some(HMENU(202 as *mut _)),
                Some(hinst.into()),
                None,
            )
            .expect("create edit");

            let raw_clicks = Arc::into_raw(clicks_ref);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_clicks as isize);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            tx.send(WindowId(hwnd.0 as isize)).expect("send hwnd");

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            drop(Arc::from_raw(raw_clicks));
        });
        let id = rx.recv_timeout(Duration::from_secs(5)).expect("hwnd ready");
        std::thread::sleep(Duration::from_millis(80));
        Self {
            id,
            clicks,
            thread: Some(thread),
        }
    }
}

impl Drop for Win32WorkflowHost {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.id.0 as *mut _)),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            );
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[tokio::test]
async fn executes_verified_multi_step_workflow_against_live_win32_app() {
    let host = Win32WorkflowHost::spawn();
    let executor = DesktopExecutor::connect().expect("desktop executor connects");
    let orchestrator = Orchestrator::default();

    let edit_target = UiTargetRef {
        window: host.id,
        runtime_id: Vec::new(),
        fallback_query: UiQuery {
            control_type: Some(50004),
            max_results: 4,
            ..Default::default()
        },
    };
    let btn_target = UiTargetRef {
        window: host.id,
        runtime_id: Vec::new(),
        fallback_query: UiQuery {
            name: Some("RunStep".to_string()),
            max_results: 4,
            ..Default::default()
        },
    };

    let steps = vec![
        ActionStep {
            id: ActionId(1),
            action: ActionKind::Observe {
                window: Some(host.id),
                capture: false,
            },
            timeout_ms: 2000,
            verification: VerificationSpec::ElementPresent {
                window: host.id,
                query: btn_target.fallback_query.clone(),
            },
        },
        ActionStep {
            id: ActionId(2),
            action: ActionKind::SetControlValue {
                target: edit_target.clone(),
                value: "orchestrated".to_string(),
            },
            timeout_ms: 2000,
            verification: VerificationSpec::ElementValueEquals {
                target: edit_target,
                expected: "orchestrated".to_string(),
            },
        },
        ActionStep {
            id: ActionId(3),
            action: ActionKind::InvokeControl { target: btn_target },
            timeout_ms: 2000,
            verification: VerificationSpec::None,
        },
    ];

    let report = orchestrator
        .execute_plan(
            TaskId(99),
            steps,
            &executor,
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;

    assert_eq!(report.final_state, TaskState::Completed);
    assert_eq!(report.audit.len(), 3);
    assert!(report.audit.iter().all(|a| a.verified));
    let click_deadline = std::time::Instant::now() + Duration::from_millis(500);
    while host.clicks.load(Ordering::SeqCst) < 1 && std::time::Instant::now() < click_deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(host.clicks.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn workflow_replay_enforces_preconditions_and_reauthorizes_modifying_steps() {
    let store = MemoryStore::open_in_memory().unwrap();
    store
        .record_workflow(
            &WorkflowDefinition {
                name: "type-guarded".to_string(),
                description: "Re-validates window precondition and still requires approval"
                    .to_string(),
                steps: vec![WorkflowStepSpec {
                    step: ActionStep {
                        id: ActionId(1),
                        action: ActionKind::TypeText {
                            target: None,
                            text: "replay".to_string(),
                        },
                        timeout_ms: 500,
                        verification: VerificationSpec::None,
                    },
                    expected_window_title: Some("RequiredWindow".to_string()),
                    required_process: None,
                    required_path: None,
                }],
            },
            false,
        )
        .unwrap();

    let orchestrator = Orchestrator::default();
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };

    // 1. Precondition failure aborts BEFORE any action executes.
    let missing_win = WorkflowPreconditionContext {
        visible_window_titles: vec!["OtherWindow".to_string()],
        running_processes: vec![],
        verify_filesystem_paths: false,
    };
    let err = orchestrator
        .replay_workflow(
            &store,
            "type-guarded",
            &missing_win,
            &exec,
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await
        .expect_err("missing window precondition must fail before replay");
    assert_eq!(err.failure_class(), FailureClass::ValidationFailed);
    assert_eq!(exec.calls.load(Ordering::SeqCst), 0);

    // 2. Recorded workflow must NEVER bypass approval for modifying actions.
    let good_ctx = WorkflowPreconditionContext {
        visible_window_titles: vec!["RequiredWindow - Ready".to_string()],
        running_processes: vec![],
        verify_filesystem_paths: false,
    };
    let denied = orchestrator
        .replay_workflow(
            &store,
            "type-guarded",
            &good_ctx,
            &exec,
            None,
            &CancelToken::new(),
        )
        .await
        .expect("replay returns failed task report on missing approval");
    assert_eq!(denied.final_state, TaskState::Failed);
    assert_eq!(exec.calls.load(Ordering::SeqCst), 0);

    // 3. With valid preconditions and approval, replay executes, persists history, and updates last_run_at_ms.
    let ok = orchestrator
        .replay_workflow(
            &store,
            "type-guarded",
            &good_ctx,
            &exec,
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await
        .expect("authorized replay succeeds");
    assert_eq!(ok.final_state, TaskState::Completed);
    assert_eq!(exec.calls.load(Ordering::SeqCst), 1);
    assert!(
        store
            .get_workflow("type-guarded")
            .unwrap()
            .last_run_at_ms
            .is_some()
    );
    assert_eq!(store.list_recent_tasks(10).unwrap().len(), 2);
}

struct MultiTurnObserver {
    observed_turns: Arc<AtomicU32>,
}

impl LoopObserver for MultiTurnObserver {
    fn observe<'a>(
        &'a self,
        turn: usize,
        _cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
        Box::pin(async move {
            self.observed_turns.fetch_add(1, Ordering::SeqCst);
            let browser = if turn >= 2 {
                Some(BrowserDomSnapshot {
                    port: 9222,
                    target_id: "tab-gmail".to_string(),
                    title: "Inbox - Gmail".to_string(),
                    url: "https://mail.google.com/mail/u/0/#inbox".to_string(),
                    page_state: None,
                    elements: vec![DomElementInfo {
                        selector: "[aria-label=\"Compose\"]".to_string(),
                        tag: "div".to_string(),
                        role: "button".to_string(),
                        label: "Compose".to_string(),
                        text: "Compose".to_string(),
                        input_type: String::new(),
                        visible: true,
                        ..Default::default()
                    }],
                })
            } else {
                None
            };
            Ok(TurnSnapshot {
                observation: DesktopObservation {
                    active_window: None,
                    target_window: None,
                    windows: Vec::new(),
                    focused_element: None,
                    tree: Vec::new(),
                    uia_error: None,
                    capture: None,
                    timestamp_ms: turn as u64,
                },
                browser,
                screenshot: None,
                frame_origin: ScreenPoint { x: 0, y: 0 },
            })
        })
    }

    fn observe_with_options<'a>(
        &'a self,
        turn: usize,
        force_vision: bool,
        _prefer_dom: bool,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
        Box::pin(async move {
            let mut snapshot = self.observe(turn, cancel).await?;
            if force_vision {
                snapshot.screenshot = Some(seadive_core::CapturedFrame {
                    width: 2,
                    height: 2,
                    bgra_pixels: vec![0x80; 16],
                });
            }
            Ok(snapshot)
        })
    }
}

#[tokio::test]
async fn interactive_loop_reobserves_browser_dom_and_enforces_approval_denials() {
    let observed_turns = Arc::new(AtomicU32::new(0));
    let observer = MultiTurnObserver {
        observed_turns: Arc::clone(&observed_turns),
    };
    let orchestrator = Orchestrator::default();

    // Case 1: Turn 1 fails transiently (`fail_first_attempts: 1` consumes internal retries or fails turn),
    // wait -> let's test clean 2-turn progression where Turn 1 opens app (`done: false`), Turn 2 observes DOM and types (`done: true`).
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let provider = MockProvider::with_turn_plans(vec![
        TurnPlan {
            done: false,
            summary: "Launched Chrome with CDP port".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: vec![ActionStep {
                id: ActionId(1),
                action: ActionKind::LaunchApp {
                    executable: "chrome.exe".to_string(),
                    args: vec!["--remote-debugging-port=9222".to_string()],
                    working_dir: None,
                },
                timeout_ms: 1000,
                verification: VerificationSpec::None,
            }],
        },
        TurnPlan {
            done: true,
            summary: "Typed email content via observed DOM".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: vec![ActionStep {
                id: ActionId(2),
                action: ActionKind::BrowserType {
                    endpoint_port: 9222,
                    target_id: Some("tab-gmail".to_string()),
                    selector: "[aria-label=\"Message Body\"]".to_string(),
                    text: "Hello?".to_string(),
                },
                timeout_ms: 1000,
                verification: VerificationSpec::None,
            }],
        },
        TurnPlan {
            done: true,
            summary: "Confirmed typed email content on updated DOM".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: Vec::new(),
        },
    ]);

    let report = orchestrator
        .execute_interactive_task(
            TaskId(500),
            "Open Chrome and send Hello?",
            &[],
            &AgentLoopConfig::default(),
            &observer,
            &provider,
            &exec,
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;
    assert_eq!(report.final_state, TaskState::Completed);
    // Unverified BrowserType with done:true triggers one post-action confirmation re-observe turn.
    assert_eq!(report.turns_executed, 3);
    assert_eq!(observed_turns.load(Ordering::SeqCst), 3);
    assert_eq!(report.audit.len(), 2);

    // Case 2: Unapproved modifying step on Turn 1 must halt immediately without running Turn 2.
    let denied_exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let deny_turns = Arc::new(AtomicU32::new(0));
    let deny_obs = MultiTurnObserver {
        observed_turns: Arc::clone(&deny_turns),
    };
    let deny_provider = MockProvider::with_turn_plans(vec![
        TurnPlan {
            done: false,
            summary: "Attempt modifying action".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: vec![ActionStep {
                id: ActionId(1),
                action: ActionKind::TypeText {
                    target: None,
                    text: "secret".to_string(),
                },
                timeout_ms: 500,
                verification: VerificationSpec::None,
            }],
        },
        TurnPlan {
            done: true,
            summary: "Should never run".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: Vec::new(),
        },
    ]);
    let deny_report = orchestrator
        .execute_interactive_task(
            TaskId(501),
            "Type without approval",
            &[],
            &AgentLoopConfig::default(),
            &deny_obs,
            &deny_provider,
            &denied_exec,
            None,
            &CancelToken::new(),
        )
        .await;
    assert_eq!(deny_report.final_state, TaskState::Failed);
    assert_eq!(deny_turns.load(Ordering::SeqCst), 1);
    assert_eq!(denied_exec.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn mid_flight_pause_and_context_steering_adapts_plan_preserving_history() {
    use std::sync::Mutex;

    struct ContextCaptureProvider {
        contexts: Arc<Mutex<Vec<Vec<String>>>>,
        inner: MockProvider,
        control: TaskControl,
        paused_once: AtomicU32,
    }

    impl IntelligenceProvider for ContextCaptureProvider {
        fn plan<'a>(
            &'a self,
            ctx: &'a CompactContext,
            cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::AgentPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            self.inner.plan(ctx, cancel)
        }

        fn plan_turn<'a>(
            &'a self,
            ctx: &'a CompactContext,
            cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnPlan, IntelligenceError>> + Send + 'a>>
        {
            let contexts = Arc::clone(&self.contexts);
            let recent = ctx.recent_results.clone();
            let first = self.paused_once.fetch_add(1, Ordering::SeqCst) == 0;
            let control = self.control.clone();
            Box::pin(async move {
                contexts.lock().unwrap().push(recent);
                let plan = self.inner.plan_turn(ctx, cancel).await?;
                if first {
                    // Simulate user pausing right as Turn 1 plan is about to run, then steering.
                    control.pause();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        control.steer("Save to Desktop instead");
                    });
                }
                Ok(plan)
            })
        }

        fn interpret<'a>(
            &'a self,
            ctx: &'a CompactContext,
            cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::Interpretation, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            self.inner.interpret(ctx, cancel)
        }

        fn recover<'a>(
            &'a self,
            ctx: &'a CompactContext,
            recovery: &'a seadive_intelligence::RecoveryContext,
            cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::RecoveryPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            self.inner.recover(ctx, recovery, cancel)
        }

        fn transcribe_wav<'a>(
            &'a self,
            wav_bytes: &'a [u8],
            cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<String, IntelligenceError>> + Send + 'a>> {
            self.inner.transcribe_wav(wav_bytes, cancel)
        }
    }

    let observed = Arc::new(AtomicU32::new(0));
    let observer = MultiTurnObserver {
        observed_turns: Arc::clone(&observed),
    };
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let control = TaskControl::default();
    let recorded_contexts = Arc::new(Mutex::new(Vec::new()));
    let provider = ContextCaptureProvider {
        contexts: Arc::clone(&recorded_contexts),
        inner: MockProvider::with_turn_plans(vec![
            TurnPlan {
                done: false,
                summary: "Old click target".to_string(),
                display_text: None,
                question: None,
                needs_vision: false,
                blocked: false,
                steps: vec![ActionStep {
                    id: ActionId(1),
                    action: ActionKind::TypeText {
                        target: None,
                        text: "stale".to_string(),
                    },
                    timeout_ms: 500,
                    verification: VerificationSpec::None,
                }],
            },
            TurnPlan {
                done: true,
                summary: "Saved to Desktop instead".to_string(),
                display_text: None,
                question: None,
                needs_vision: false,
                blocked: false,
                steps: Vec::new(),
            },
        ]),
        control: control.clone(),
        paused_once: AtomicU32::new(0),
    };

    let report = Orchestrator::default()
        .execute_interactive_task_with_control(
            TaskId(900),
            "Create Countries.txt",
            &["initial context note".to_string()],
            &AgentLoopConfig::default(),
            &observer,
            &provider,
            &exec,
            Some(&ApproveAll),
            None,
            &control,
        )
        .await;

    assert_eq!(report.final_state, TaskState::Completed);
    // Stale Turn 1 TypeText step must NEVER run after pause+steer redirected Turn 1!
    assert_eq!(exec.calls.load(Ordering::SeqCst), 0);
    let turns = recorded_contexts.lock().unwrap();
    assert_eq!(turns.len(), 2);
    assert!(
        turns[1]
            .iter()
            .any(|n| n.contains("user_steering: Save to Desktop instead")),
        "Turn 2 must see context-aware steering note, got: {:?}",
        turns[1]
    );
    assert!(
        turns[1].iter().any(|n| n.contains("initial context note")),
        "Turn 2 must preserve prior run history, got: {:?}",
        turns[1]
    );
}

#[tokio::test]
async fn guide_mode_and_on_screen_questioning_emit_animated_overlays_without_input() {
    use seadive_core::ActionTarget;
    use seadive_windows::{OverlayCue, OverlayIntent};
    use std::sync::Mutex;

    struct RecordingOverlay {
        cues: Arc<Mutex<Vec<OverlayCue>>>,
        cleared: AtomicU32,
        control: TaskControl,
        steer_on_cue: &'static str,
    }

    impl UiOverlaySink for RecordingOverlay {
        fn show(&self, cue: OverlayCue) {
            let trigger_answer = matches!(
                cue.intent,
                OverlayIntent::UserQuestion | OverlayIntent::GuideInstruction
            );
            self.cues.lock().unwrap().push(cue);
            if trigger_answer {
                let ctrl = self.control.clone();
                let reply = self.steer_on_cue;
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(15)).await;
                    ctrl.steer(reply);
                });
            }
        }

        fn clear(&self) {
            self.cleared.fetch_add(1, Ordering::SeqCst);
        }
    }

    // 1. Guide mode must show colored highlight targets + typing instructions & NEVER call executor.
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let obs = MultiTurnObserver {
        observed_turns: Arc::new(AtomicU32::new(0)),
    };
    let ctrl = TaskControl::default();
    let cues = Arc::new(Mutex::new(Vec::new()));
    let overlay = RecordingOverlay {
        cues: Arc::clone(&cues),
        cleared: AtomicU32::new(0),
        control: ctrl.clone(),
        steer_on_cue: "next",
    };
    let provider = MockProvider::with_turn_plans(vec![
        TurnPlan {
            done: true,
            summary: "Click Save".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: vec![ActionStep {
                id: ActionId(1),
                action: ActionKind::Click {
                    target: ActionTarget::ScreenPoint(ScreenPoint { x: 250, y: 350 }),
                    button: seadive_core::MouseButtonKind::Left,
                },
                timeout_ms: 500,
                verification: VerificationSpec::None,
            }],
        },
        TurnPlan {
            done: true,
            summary: "Guide complete".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: Vec::new(),
        },
    ]);
    let cfg = AgentLoopConfig {
        guide_mode: true,
        ..Default::default()
    };
    let rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(910),
            "Show me how to save",
            &[],
            &cfg,
            &obs,
            &provider,
            &exec,
            None,
            None,
            &ctrl,
            Some(&overlay),
        )
        .await;
    assert_eq!(rep.final_state, TaskState::Completed);
    assert_eq!(
        exec.calls.load(Ordering::SeqCst),
        0,
        "Guide mode must never inject modifying input!"
    );
    {
        let recorded = cues.lock().unwrap();
        assert!(
            recorded.iter().any(|c| {
                c.intent == OverlayIntent::GuideInstruction
                    && c.animate_typing
                    && !c.targets.is_empty()
                    && c.targets[0].step_number == Some(1)
            }),
            "expected GuideInstruction overlay cue with numbered target, got: {recorded:?}"
        );
    }
    assert!(overlay.cleared.load(Ordering::SeqCst) >= 1);

    // 2. Clarifying question pauses task, displays Amber animated UserQuestion cue, and injects user answer.
    let q_ctrl = TaskControl::default();
    let q_cues = Arc::new(Mutex::new(Vec::new()));
    let q_overlay = RecordingOverlay {
        cues: Arc::clone(&q_cues),
        cleared: AtomicU32::new(0),
        control: q_ctrl.clone(),
        steer_on_cue: "D drive",
    };
    let q_provider = MockProvider::with_turn_plans(vec![
        TurnPlan {
            done: false,
            summary: "Need drive preference".to_string(),
            display_text: None,
            question: Some("Save file to C or D drive?".to_string()),
            needs_vision: false,
            blocked: false,
            steps: Vec::new(),
        },
        TurnPlan {
            done: true,
            summary: "Saved to D drive".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: Vec::new(),
        },
    ]);
    let q_rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(911),
            "Create notes.txt",
            &[],
            &AgentLoopConfig::default(),
            &obs,
            &q_provider,
            &exec,
            None,
            None,
            &q_ctrl,
            Some(&q_overlay),
        )
        .await;
    assert_eq!(q_rep.final_state, TaskState::Completed);
    assert!(
        q_cues.lock().unwrap().iter().any(|c| {
            c.intent == OverlayIntent::UserQuestion
                && c.animate_typing
                && c.message == "Save file to C or D drive?"
        }),
        "expected UserQuestion overlay cue"
    );

    // 3. Multi-window context propagation + new drag/scroll/key_hold steps execute cleanly.
    let bg_obs = MultiTurnObserverWithBgWindow {
        bg_id: WindowId(777),
    };
    let seen_windows = Arc::new(std::sync::Mutex::new(Vec::new()));
    let recording_provider = RecordingContextProvider {
        seen_windows: Arc::clone(&seen_windows),
        plans: Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from([
            TurnPlan {
                done: true,
                summary: "Drag across canvas and scroll".to_string(),
                display_text: None,
                question: None,
                needs_vision: false,
                blocked: false,
                steps: vec![
                    ActionStep {
                        id: ActionId(1),
                        action: ActionKind::Drag {
                            button: seadive_core::MouseButtonKind::Left,
                            points: vec![
                                ScreenPoint { x: 100, y: 120 },
                                ScreenPoint { x: 180, y: 200 },
                                ScreenPoint { x: 240, y: 160 },
                            ],
                        },
                        timeout_ms: 1000,
                        verification: VerificationSpec::None,
                    },
                    ActionStep {
                        id: ActionId(2),
                        action: ActionKind::Scroll {
                            target: None,
                            delta_x: 0,
                            delta_y: -2,
                        },
                        timeout_ms: 1000,
                        verification: VerificationSpec::None,
                    },
                    ActionStep {
                        id: ActionId(3),
                        action: ActionKind::KeyHold {
                            keys: vec!["shift".to_string()],
                            down: true,
                        },
                        timeout_ms: 1000,
                        verification: VerificationSpec::None,
                    },
                ],
            },
            TurnPlan {
                done: true,
                summary: "Verified multi-window steps visually".to_string(),
                display_text: None,
                question: None,
                needs_vision: false,
                blocked: false,
                steps: Vec::new(),
            },
        ]))),
    };
    let exec_multi = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let rep_multi = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(912),
            "Act on background window",
            &[],
            &AgentLoopConfig::default(),
            &bg_obs,
            &recording_provider,
            &exec_multi,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(rep_multi.final_state, TaskState::Completed);
    assert_eq!(exec_multi.calls.load(Ordering::SeqCst), 3);
    assert_eq!(
        seen_windows.lock().unwrap().as_slice(),
        &[WindowId(111), WindowId(777)]
    );
}

struct MultiTurnObserverWithBgWindow {
    bg_id: WindowId,
}

impl LoopObserver for MultiTurnObserverWithBgWindow {
    fn observe<'a>(
        &'a self,
        _turn: usize,
        _cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
        let bg_id = self.bg_id;
        Box::pin(async move {
            let fg = seadive_core::WindowInfo {
                id: WindowId(111),
                pid: 10,
                process_name: Some("terminal.exe".to_string()),
                title: "Terminal".to_string(),
                class_name: "Term".to_string(),
                rect: seadive_core::Rect {
                    left: 0,
                    top: 0,
                    right: 500,
                    bottom: 400,
                },
                client_rect: seadive_core::Rect::default(),
                dpi: 96,
                is_visible: true,
                is_minimized: false,
                is_foreground: true,
            };
            let bg = seadive_core::WindowInfo {
                id: bg_id,
                pid: 20,
                process_name: Some("canvas.exe".to_string()),
                title: "Untitled Document".to_string(),
                class_name: "CanvasClass".to_string(),
                rect: seadive_core::Rect {
                    left: 520,
                    top: 0,
                    right: 1200,
                    bottom: 800,
                },
                client_rect: seadive_core::Rect::default(),
                dpi: 96,
                is_visible: true,
                is_minimized: false,
                is_foreground: false,
            };
            Ok(TurnSnapshot {
                observation: DesktopObservation {
                    active_window: Some(fg.clone()),
                    target_window: Some(fg.clone()),
                    windows: vec![fg, bg],
                    focused_element: None,
                    tree: Vec::new(),
                    uia_error: None,
                    capture: None,
                    timestamp_ms: 1,
                },
                browser: None,
                screenshot: None,
                frame_origin: ScreenPoint { x: 0, y: 0 },
            })
        })
    }

    fn observe_with_options<'a>(
        &'a self,
        turn: usize,
        force_vision: bool,
        _prefer_dom: bool,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
        Box::pin(async move {
            let mut snapshot = self.observe(turn, cancel).await?;
            if force_vision {
                snapshot.screenshot = Some(seadive_core::CapturedFrame {
                    width: 2,
                    height: 2,
                    bgra_pixels: vec![0x80; 16],
                });
            }
            Ok(snapshot)
        })
    }
}

struct RecordingContextProvider {
    seen_windows: Arc<std::sync::Mutex<Vec<WindowId>>>,
    plans: Arc<std::sync::Mutex<std::collections::VecDeque<TurnPlan>>>,
}

impl IntelligenceProvider for RecordingContextProvider {
    fn plan<'a>(
        &'a self,
        _ctx: &'a CompactContext,
        _cancel: &'a CancelToken,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<seadive_intelligence::AgentPlan, IntelligenceError>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async { unreachable!("unused") })
    }

    fn plan_turn<'a>(
        &'a self,
        ctx: &'a CompactContext,
        _cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnPlan, IntelligenceError>> + Send + 'a>> {
        let ids: Vec<WindowId> = ctx.windows.iter().map(|w| w.id).collect();
        *self.seen_windows.lock().unwrap() = ids;
        let next = self.plans.lock().unwrap().pop_front();
        Box::pin(async move {
            Ok(next.unwrap_or(TurnPlan {
                done: true,
                summary: "done".to_string(),
                display_text: None,
                question: None,
                needs_vision: false,
                blocked: false,
                steps: Vec::new(),
            }))
        })
    }

    fn interpret<'a>(
        &'a self,
        _ctx: &'a CompactContext,
        _cancel: &'a CancelToken,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<seadive_intelligence::Interpretation, IntelligenceError>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async { unreachable!("unused") })
    }

    fn recover<'a>(
        &'a self,
        _ctx: &'a CompactContext,
        _failure: &'a seadive_intelligence::RecoveryContext,
        _cancel: &'a CancelToken,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<seadive_intelligence::RecoveryPlan, IntelligenceError>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async { unreachable!("unused") })
    }

    fn transcribe_wav<'a>(
        &'a self,
        _wav_bytes: &'a [u8],
        _cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<String, IntelligenceError>> + Send + 'a>> {
        Box::pin(async { unreachable!("unused") })
    }
}

#[tokio::test]
async fn dom_first_skips_screenshot_until_model_flags_needs_vision() {
    use seadive_core::CapturedFrame;

    struct DomFirstObserver {
        observed_flags: Arc<std::sync::Mutex<Vec<(usize, bool, bool)>>>,
    }

    impl LoopObserver for DomFirstObserver {
        fn observe<'a>(
            &'a self,
            turn: usize,
            cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            self.observe_with_options(turn, false, false, cancel)
        }

        fn observe_with_options<'a>(
            &'a self,
            turn: usize,
            force_vision: bool,
            prefer_dom: bool,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            self.observed_flags
                .lock()
                .unwrap()
                .push((turn, force_vision, prefer_dom));
            let screenshot = force_vision.then(|| CapturedFrame {
                width: 4,
                height: 4,
                bgra_pixels: vec![0xFF; 64],
            });
            Box::pin(async move {
                Ok(TurnSnapshot {
                    observation: DesktopObservation {
                        active_window: None,
                        target_window: None,
                        windows: Vec::new(),
                        focused_element: None,
                        tree: Vec::new(),
                        uia_error: None,
                        capture: None,
                        timestamp_ms: turn as u64,
                    },
                    browser: Some(BrowserDomSnapshot {
                        port: 9222,
                        target_id: "tab-yt".to_string(),
                        title: "Ed Sheeran - Shape of You - YouTube".to_string(),
                        url: "https://www.youtube.com/watch?v=JGwWNGJdvx8".to_string(),
                        page_state: Some(
                            "ready=complete | media: video playing@3.2s/233.0s".to_string(),
                        ),
                        elements: vec![DomElementInfo {
                            selector: "button[aria-label=\"Pause (k)\"]".to_string(),
                            tag: "button".to_string(),
                            role: "button".to_string(),
                            label: "Pause (k)".to_string(),
                            text: String::new(),
                            input_type: String::new(),
                            visible: true,
                            ..Default::default()
                        }],
                    }),
                    screenshot,
                    frame_origin: ScreenPoint { x: 0, y: 0 },
                })
            })
        }
    }

    // 1. Model flags needs_vision=true after receiving DOM-only Turn 1 -> Turn 2 attaches screenshot.
    let flags = Arc::new(std::sync::Mutex::new(Vec::new()));
    let obs = DomFirstObserver {
        observed_flags: Arc::clone(&flags),
    };
    let saw_screenshots = Arc::new(std::sync::Mutex::new(Vec::new()));
    struct ScreenshotInspectProvider {
        saw_screenshots: Arc<std::sync::Mutex<Vec<bool>>>,
        plans: Arc<std::sync::Mutex<std::collections::VecDeque<TurnPlan>>>,
    }
    impl IntelligenceProvider for ScreenshotInspectProvider {
        fn plan<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::AgentPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn plan_turn<'a>(
            &'a self,
            ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnPlan, IntelligenceError>> + Send + 'a>>
        {
            self.saw_screenshots
                .lock()
                .unwrap()
                .push(ctx.screenshot.is_some());
            let next = self.plans.lock().unwrap().pop_front().unwrap();
            Box::pin(async move { Ok(next) })
        }
        fn interpret<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::Interpretation, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn recover<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _failure: &'a seadive_intelligence::RecoveryContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::RecoveryPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn transcribe_wav<'a>(
            &'a self,
            _wav_bytes: &'a [u8],
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<String, IntelligenceError>> + Send + 'a>> {
            Box::pin(async { unreachable!("unused") })
        }
    }

    let prov = ScreenshotInspectProvider {
        saw_screenshots: Arc::clone(&saw_screenshots),
        plans: Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from([
            TurnPlan {
                done: false,
                summary: "Need visual check of player frame".to_string(),
                display_text: None,
                question: None,
                needs_vision: true,
                blocked: false,
                steps: Vec::new(),
            },
            TurnPlan {
                done: true,
                summary: "Confirmed visually".to_string(),
                display_text: None,
                question: None,
                needs_vision: false,
                blocked: false,
                steps: Vec::new(),
            },
        ]))),
    };
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(920),
            "Play Shape of You",
            &[],
            &AgentLoopConfig::default(),
            &obs,
            &prov,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(rep.final_state, TaskState::Completed);
    assert_eq!(rep.turns_executed, 2);
    assert_eq!(saw_screenshots.lock().unwrap().as_slice(), &[false, true]);
    assert_eq!(
        flags.lock().unwrap().as_slice(),
        &[(1, false, false), (2, true, false)]
    );

    // 2. When DOM verifies completion directly on Turn 1, force_vision stays false and 0 screenshots are sent.
    let flags_dom = Arc::new(std::sync::Mutex::new(Vec::new()));
    let obs_dom = DomFirstObserver {
        observed_flags: Arc::clone(&flags_dom),
    };
    let saw_dom_shots = Arc::new(std::sync::Mutex::new(Vec::new()));
    let prov_dom = ScreenshotInspectProvider {
        saw_screenshots: Arc::clone(&saw_dom_shots),
        plans: Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from([
            TurnPlan {
                done: true,
                summary: "Verified playing from DOM page_state".to_string(),
                display_text: None,
                question: None,
                needs_vision: false,
                blocked: false,
                steps: Vec::new(),
            },
        ]))),
    };
    let rep_dom = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(921),
            "Play Shape of You",
            &[],
            &AgentLoopConfig::default(),
            &obs_dom,
            &prov_dom,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(rep_dom.final_state, TaskState::Completed);
    assert_eq!(rep_dom.turns_executed, 1);
    assert_eq!(saw_dom_shots.lock().unwrap().as_slice(), &[false]);
    assert_eq!(flags_dom.lock().unwrap().as_slice(), &[(1, false, false)]);
}

#[tokio::test]
async fn annotate_screen_renders_persistent_overlay_until_cleared_and_surfaces_vision_off() {
    use seadive_windows::{HighlightShape, OverlayCue};
    use std::sync::Mutex;

    struct PassiveOverlayRecorder {
        cues: Arc<Mutex<Vec<OverlayCue>>>,
        cleared: AtomicU32,
    }
    impl UiOverlaySink for PassiveOverlayRecorder {
        fn show(&self, cue: OverlayCue) {
            self.cues.lock().unwrap().push(cue);
        }
        fn clear(&self) {
            self.cleared.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct EventRecorder(Arc<Mutex<Vec<bool>>>);
    impl AgentEventSink for EventRecorder {
        fn on_event(&self, event: AgentEvent) {
            if let AgentEvent::OverlayUpdated { active } = event {
                self.0.lock().unwrap().push(active);
            }
        }
    }

    struct VisionOffObserver {
        seen_recent: Arc<Mutex<Vec<Vec<String>>>>,
        inner: MultiTurnObserver,
        plans: Arc<Mutex<std::collections::VecDeque<TurnPlan>>>,
    }
    impl LoopObserver for VisionOffObserver {
        fn observe<'a>(
            &'a self,
            turn: usize,
            cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            self.inner.observe(turn, cancel)
        }
        fn vision_enabled(&self) -> bool {
            false
        }
    }
    impl IntelligenceProvider for VisionOffObserver {
        fn plan<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::AgentPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn plan_turn<'a>(
            &'a self,
            ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnPlan, IntelligenceError>> + Send + 'a>>
        {
            self.seen_recent
                .lock()
                .unwrap()
                .push(ctx.recent_results.clone());
            let next = self.plans.lock().unwrap().pop_front().unwrap();
            Box::pin(async move { Ok(next) })
        }
        fn interpret<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::Interpretation, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn recover<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _failure: &'a seadive_intelligence::RecoveryContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::RecoveryPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn transcribe_wav<'a>(
            &'a self,
            _wav_bytes: &'a [u8],
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<String, IntelligenceError>> + Send + 'a>> {
            Box::pin(async { unreachable!("unused") })
        }
    }

    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let obs = MultiTurnObserver {
        observed_turns: Arc::new(AtomicU32::new(0)),
    };

    // 1. AnnotateScreen emits OverlayCue with box/circle/arrow/text, emits OverlayUpdated(true), and does NOT clear on completion.
    let cues = Arc::new(Mutex::new(Vec::new()));
    let overlay = PassiveOverlayRecorder {
        cues: Arc::clone(&cues),
        cleared: AtomicU32::new(0),
    };
    let evs = Arc::new(Mutex::new(Vec::new()));
    let sink = EventRecorder(Arc::clone(&evs));
    let prov = MockProvider::with_turn_plans(vec![
        TurnPlan {
            done: true,
            summary: "Pointed to input".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: vec![ActionStep {
                id: ActionId(1),
                action: ActionKind::AnnotateScreen {
                    title: Some("Copilot Input".to_string()),
                    message: Some("Type message here".to_string()),
                    annotations: vec![
                        ScreenAnnotation {
                            shape: AnnotationShape::Box,
                            color: AnnotationColor::Cyan,
                            rect: Some(Rect {
                                left: 200,
                                top: 700,
                                right: 900,
                                bottom: 780,
                            }),
                            label: Some("Chat box".to_string()),
                            step: Some(1),
                            ..Default::default()
                        },
                        ScreenAnnotation {
                            shape: AnnotationShape::Arrow,
                            color: AnnotationColor::Amber,
                            from: Some(ScreenPoint { x: 180, y: 620 }),
                            to: Some(ScreenPoint { x: 240, y: 698 }),
                            label: Some("Look".to_string()),
                            ..Default::default()
                        },
                    ],
                    clear: false,
                    mode: AnnotationMode::Replace,
                    layer: None,
                    ids: Vec::new(),
                    ttl_ms: None,
                    anchor: OverlayAnchor::Screen,
                    spotlight: None,
                    verify_overlay: false,
                },
                timeout_ms: 1000,
                verification: VerificationSpec::None,
            }],
        },
        TurnPlan {
            done: true,
            summary: "Verified overlay visually".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: Vec::new(),
        },
    ]);
    let rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(930),
            "Draw box with arrow",
            &[],
            &AgentLoopConfig::default(),
            &obs,
            &prov,
            &exec,
            Some(&ApproveAll),
            Some(&sink),
            &TaskControl::default(),
            Some(&overlay),
        )
        .await;
    assert_eq!(rep.final_state, TaskState::Completed);
    assert_eq!(
        overlay.cleared.load(Ordering::SeqCst),
        0,
        "AnnotateScreen overlay must stay visible on screen after task completion"
    );
    assert_eq!(evs.lock().unwrap().as_slice(), &[true]);
    {
        let recorded = cues.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].targets[0].shape, HighlightShape::RoundedBox);
        assert_eq!(recorded[0].targets[0].label.as_deref(), Some("Chat box"));
        assert_eq!(recorded[0].arrows.len(), 1);
    }

    // 2. Explicit clear=true hides overlay and emits OverlayUpdated(false).
    let clr_prov = MockProvider::with_turn_plans(vec![
        TurnPlan {
            done: true,
            summary: "Cleared screen drawings".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: vec![ActionStep {
                id: ActionId(1),
                action: ActionKind::AnnotateScreen {
                    title: None,
                    message: None,
                    annotations: Vec::new(),
                    clear: true,
                    mode: AnnotationMode::Replace,
                    layer: None,
                    ids: Vec::new(),
                    ttl_ms: None,
                    anchor: OverlayAnchor::Screen,
                    spotlight: None,
                    verify_overlay: false,
                },
                timeout_ms: 1000,
                verification: VerificationSpec::None,
            }],
        },
        TurnPlan {
            done: true,
            summary: "Verified cleared overlay visually".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: Vec::new(),
        },
    ]);
    let clr_rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(931),
            "Clear drawings",
            &[],
            &AgentLoopConfig::default(),
            &obs,
            &clr_prov,
            &exec,
            Some(&ApproveAll),
            Some(&sink),
            &TaskControl::default(),
            Some(&overlay),
        )
        .await;
    assert_eq!(clr_rep.final_state, TaskState::Completed);
    assert!(overlay.cleared.load(Ordering::SeqCst) >= 1);
    assert_eq!(evs.lock().unwrap().as_slice(), &[true, false]);

    // 3. When vision_enabled() is false, recent_results tells the model Vision is OFF and needs_vision does not spin.
    let v_obs = VisionOffObserver {
        seen_recent: Arc::new(Mutex::new(Vec::new())),
        inner: MultiTurnObserver {
            observed_turns: Arc::new(AtomicU32::new(0)),
        },
        plans: Arc::new(Mutex::new(std::collections::VecDeque::from([TurnPlan {
            done: false,
            summary: "Need screenshot".to_string(),
            display_text: None,
            question: None,
            needs_vision: true,
            blocked: false,
            steps: Vec::new(),
        }]))),
    };
    let v_rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(932),
            "Inspect pixels while Vision OFF",
            &[],
            &AgentLoopConfig {
                max_turns: 4,
                ..Default::default()
            },
            &v_obs,
            &v_obs,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(v_rep.turns_executed, 1);
    assert!(
        v_obs.seen_recent.lock().unwrap()[0]
            .iter()
            .any(|s| s.contains("vision_capture: OFF"))
    );
}

struct RetryAfterInvalidProvider {
    calls: AtomicU32,
    seen_recent: std::sync::Mutex<Vec<Vec<String>>>,
}

impl IntelligenceProvider for RetryAfterInvalidProvider {
    fn plan<'a>(
        &'a self,
        _ctx: &'a CompactContext,
        _cancel: &'a CancelToken,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<seadive_intelligence::AgentPlan, IntelligenceError>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async { unreachable!("unused") })
    }

    fn plan_turn<'a>(
        &'a self,
        ctx: &'a CompactContext,
        _cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnPlan, IntelligenceError>> + Send + 'a>> {
        self.seen_recent
            .lock()
            .unwrap()
            .push(ctx.recent_results.clone());
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            if call == 0 {
                Err(IntelligenceError::InvalidModelResponse {
                    reason: "malformed plan JSON".to_string(),
                })
            } else {
                Ok(TurnPlan {
                    done: true,
                    summary: "Recovered after correction".to_string(),
                    display_text: None,
                    question: None,
                    needs_vision: false,
                    blocked: false,
                    steps: Vec::new(),
                })
            }
        })
    }

    fn interpret<'a>(
        &'a self,
        _ctx: &'a CompactContext,
        _cancel: &'a CancelToken,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<seadive_intelligence::Interpretation, IntelligenceError>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async { unreachable!("unused") })
    }

    fn recover<'a>(
        &'a self,
        _ctx: &'a CompactContext,
        _failure: &'a seadive_intelligence::RecoveryContext,
        _cancel: &'a CancelToken,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<seadive_intelligence::RecoveryPlan, IntelligenceError>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async { unreachable!("unused") })
    }

    fn transcribe_wav<'a>(
        &'a self,
        _wav_bytes: &'a [u8],
        _cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<String, IntelligenceError>> + Send + 'a>> {
        Box::pin(async { unreachable!("unused") })
    }
}

#[tokio::test]
async fn invalid_model_response_is_retried_and_headless_clarification_or_guide_never_hangs() {
    let obs = MultiTurnObserver {
        observed_turns: Arc::new(AtomicU32::new(0)),
    };
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let provider = RetryAfterInvalidProvider {
        calls: AtomicU32::new(0),
        seen_recent: std::sync::Mutex::new(Vec::new()),
    };
    let rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(940),
            "Do the task",
            &[],
            &AgentLoopConfig {
                max_turns: 1,
                cdp_port: None,
                ..Default::default()
            },
            &obs,
            &provider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(rep.final_state, TaskState::Completed);
    assert_eq!(rep.turns_executed, 2);
    assert_eq!(rep.summary, "Recovered after correction");
    assert!(
        provider.seen_recent.lock().unwrap()[1]
            .iter()
            .any(|n| n.contains("invalid plan rejected"))
    );

    // Headless question fails clearly instead of pausing forever waiting for UI steering.
    let q_provider = MockProvider::with_turn_plans(vec![TurnPlan {
        done: false,
        summary: "Need input".to_string(),
        display_text: None,
        question: Some("Which drive should I use?".to_string()),
        needs_vision: false,
        blocked: false,
        steps: Vec::new(),
    }]);
    let q_rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(941),
            "Create a file",
            &[],
            &AgentLoopConfig {
                stdin_prompts: false,
                interactive_steering: false,
                cdp_port: None,
                ..Default::default()
            },
            &obs,
            &q_provider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(q_rep.final_state, TaskState::Failed);
    assert!(
        q_rep
            .error
            .as_deref()
            .is_some_and(|e| e.contains("Which drive should I use?"))
    );

    // Headless Guide mode returns the planned steps without blocking for click/steer input.
    use seadive_core::ActionTarget;
    let guide_provider = MockProvider::with_turn_plans(vec![TurnPlan {
        done: true,
        summary: "Click save".to_string(),
        display_text: None,
        question: None,
        needs_vision: false,
        blocked: false,
        steps: vec![ActionStep {
            id: ActionId(1),
            action: ActionKind::Click {
                target: ActionTarget::ScreenPoint(ScreenPoint { x: 50, y: 60 }),
                button: seadive_core::MouseButtonKind::Left,
            },
            timeout_ms: 1000,
            verification: VerificationSpec::None,
        }],
    }]);
    let g_rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(942),
            "Show me how to save",
            &[],
            &AgentLoopConfig {
                guide_mode: true,
                stdin_prompts: false,
                interactive_steering: false,
                cdp_port: None,
                ..Default::default()
            },
            &obs,
            &guide_provider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(g_rep.final_state, TaskState::Completed);
    assert_eq!(g_rep.steps.len(), 1);
    assert_eq!(exec.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn model_blocked_state_fails_honestly_and_unlimited_loop_allows_more_than_ten_turns() {
    let obs = MultiTurnObserver {
        observed_turns: Arc::new(AtomicU32::new(0)),
    };
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };

    // Model explicitly declares it is blocked -> honest failure, no execution.
    let blocked_provider = MockProvider::with_turn_plans(vec![TurnPlan {
        done: true,
        summary: "Blocked by sign-in page".to_string(),
        display_text: None,
        question: None,
        needs_vision: false,
        blocked: true,
        steps: Vec::new(),
    }]);
    let blocked_rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(950),
            "Sign me in",
            &[],
            &AgentLoopConfig {
                cdp_port: None,
                ..Default::default()
            },
            &obs,
            &blocked_provider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(blocked_rep.final_state, TaskState::Failed);
    assert!(
        blocked_rep
            .error
            .as_deref()
            .is_some_and(|e| e.contains("Blocked by sign-in page"))
    );
    assert_eq!(exec.calls.load(Ordering::SeqCst), 0);

    // Unlimited mode must survive well past the old 10-turn default.
    let mut plans = Vec::new();
    for i in 0..15u64 {
        plans.push(TurnPlan {
            done: false,
            summary: format!("Progress step {i}"),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: vec![ActionStep {
                id: ActionId(i + 1),
                action: ActionKind::MoveMouse {
                    target: seadive_core::ActionTarget::ScreenPoint(ScreenPoint {
                        x: 100 + i as i32,
                        y: 100,
                    }),
                },
                timeout_ms: 500,
                verification: VerificationSpec::None,
            }],
        });
    }
    plans.push(TurnPlan {
        done: true,
        summary: "All progress steps complete".to_string(),
        display_text: None,
        question: None,
        needs_vision: false,
        blocked: false,
        steps: Vec::new(),
    });
    let long_provider = MockProvider::with_turn_plans(plans);
    let long_rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(951),
            "Progress beyond ten turns",
            &[],
            &AgentLoopConfig {
                cdp_port: None,
                ..Default::default()
            },
            &obs,
            &long_provider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(long_rep.final_state, TaskState::Completed);
    assert_eq!(long_rep.turns_executed, 16);
    assert_eq!(long_rep.steps.len(), 15);
}

#[tokio::test]
async fn identical_plan_and_context_stops_as_stuck_without_a_turn_cap() {
    let obs = MultiTurnObserver {
        observed_turns: Arc::new(AtomicU32::new(0)),
    };
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let plans = (0..10)
        .map(|i| TurnPlan {
            done: false,
            summary: format!("Repeating step {i}"),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: vec![ActionStep {
                id: ActionId(i + 1),
                action: ActionKind::Wait { duration_ms: 1 },
                timeout_ms: 500,
                verification: VerificationSpec::None,
            }],
        })
        .collect();
    let provider = MockProvider::with_turn_plans(plans);
    let rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(952),
            "Repeat forever",
            &[],
            &AgentLoopConfig {
                cdp_port: None,
                ..Default::default()
            },
            &obs,
            &provider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(rep.final_state, TaskState::Failed);
    assert!(
        rep.error
            .as_deref()
            .is_some_and(|e| e.contains("identical plans")),
        "stuck detection should stop identical plan/context loops: {:?}",
        rep.error
    );
}

struct ForcedVisionObserver {
    flags: Arc<std::sync::Mutex<Vec<(usize, bool, bool)>>>,
}

impl LoopObserver for ForcedVisionObserver {
    fn observe<'a>(
        &'a self,
        turn: usize,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
        self.observe_with_options(turn, false, false, cancel)
    }

    fn observe_with_options<'a>(
        &'a self,
        turn: usize,
        force_vision: bool,
        prefer_dom: bool,
        _cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
        self.flags
            .lock()
            .unwrap()
            .push((turn, force_vision, prefer_dom));
        let screenshot = force_vision.then(|| seadive_core::CapturedFrame {
            width: 2,
            height: 2,
            bgra_pixels: vec![0x80; 16],
        });
        Box::pin(async move {
            Ok(TurnSnapshot {
                observation: DesktopObservation {
                    active_window: None,
                    target_window: None,
                    windows: Vec::new(),
                    focused_element: None,
                    tree: Vec::new(),
                    uia_error: None,
                    capture: None,
                    timestamp_ms: turn as u64,
                },
                browser: None,
                screenshot,
                frame_origin: ScreenPoint { x: 0, y: 0 },
            })
        })
    }
}

#[tokio::test]
async fn draw_tasks_require_a_final_visual_verification_screenshot() {
    let flags = Arc::new(std::sync::Mutex::new(Vec::new()));
    let obs = ForcedVisionObserver {
        flags: Arc::clone(&flags),
    };
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let provider = MockProvider::with_turn_plans(vec![
        TurnPlan {
            done: true,
            summary: "Drew the requested shape".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: vec![ActionStep {
                id: ActionId(1),
                action: ActionKind::Drag {
                    button: seadive_core::MouseButtonKind::Left,
                    points: vec![ScreenPoint { x: 10, y: 10 }, ScreenPoint { x: 80, y: 60 }],
                },
                timeout_ms: 1000,
                verification: VerificationSpec::None,
            }],
        },
        TurnPlan {
            done: true,
            summary: "Verified the drawing visually".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: Vec::new(),
        },
    ]);
    let rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(953),
            "Draw a line on the canvas",
            &[],
            &AgentLoopConfig {
                cdp_port: None,
                ..Default::default()
            },
            &obs,
            &provider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(rep.final_state, TaskState::Completed);
    assert_eq!(rep.turns_executed, 2);
    assert_eq!(exec.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        flags.lock().unwrap().as_slice(),
        &[(1, false, false), (2, true, false)],
        "the final draw/annotation turn must force a verification screenshot"
    );
}

#[tokio::test]
async fn done_false_draw_turn_accepts_fresh_screenshot_without_extra_round_trip() {
    struct AlwaysScreenshotObserver;
    impl LoopObserver for AlwaysScreenshotObserver {
        fn observe<'a>(
            &'a self,
            turn: usize,
            cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            self.observe_with_options(turn, false, false, cancel)
        }

        fn observe_with_options<'a>(
            &'a self,
            turn: usize,
            _force_vision: bool,
            _prefer_dom: bool,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            Box::pin(async move {
                Ok(TurnSnapshot {
                    observation: DesktopObservation {
                        active_window: None,
                        target_window: None,
                        windows: Vec::new(),
                        focused_element: None,
                        tree: Vec::new(),
                        uia_error: None,
                        capture: None,
                        timestamp_ms: turn as u64,
                    },
                    screenshot: Some(seadive_core::CapturedFrame {
                        width: 10,
                        height: 10,
                        bgra_pixels: vec![if turn == 1 { 0x80 } else { 0x10 }; 400],
                    }),
                    frame_origin: ScreenPoint { x: 0, y: 0 },
                    browser: None,
                })
            })
        }
    }

    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let provider = MockProvider::with_turn_plans(vec![
        TurnPlan {
            done: false,
            summary: "Drew the requested line".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: vec![ActionStep {
                id: ActionId(1),
                action: ActionKind::Drag {
                    button: seadive_core::MouseButtonKind::Left,
                    points: vec![ScreenPoint { x: 10, y: 10 }, ScreenPoint { x: 80, y: 60 }],
                },
                timeout_ms: 1000,
                verification: VerificationSpec::None,
            }],
        },
        TurnPlan {
            done: true,
            summary: "Verified visually".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: Vec::new(),
        },
    ]);
    let rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(9531),
            "Draw a line on the canvas",
            &[],
            &AgentLoopConfig {
                cdp_port: None,
                ..Default::default()
            },
            &AlwaysScreenshotObserver,
            &provider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(
        rep.final_state,
        TaskState::Completed,
        "unexpected failure: {:?}",
        rep.error
    );
    assert_eq!(
        rep.turns_executed, 2,
        "fresh post-action screenshot on turn 2 must satisfy final visual verification without turn 3"
    );
}

#[tokio::test]
async fn click_then_type_does_not_trigger_submit_verification_turn() {
    let obs = MultiTurnObserver {
        observed_turns: Arc::new(AtomicU32::new(0)),
    };
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let provider = MockProvider::with_turn_plans(vec![TurnPlan {
        done: true,
        summary: "Focused input and typed text".to_string(),
        display_text: None,
        question: None,
        needs_vision: false,
        blocked: false,
        steps: vec![
            ActionStep {
                id: ActionId(1),
                action: ActionKind::Click {
                    button: seadive_core::MouseButtonKind::Left,
                    target: seadive_core::ActionTarget::ScreenPoint(ScreenPoint { x: 40, y: 40 }),
                },
                timeout_ms: 1000,
                verification: VerificationSpec::None,
            },
            ActionStep {
                id: ActionId(2),
                action: ActionKind::TypeText {
                    target: None,
                    text: "hello".to_string(),
                },
                timeout_ms: 1000,
                verification: VerificationSpec::None,
            },
        ],
    }]);
    let rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(9532),
            "Type hello in the editor",
            &[],
            &AgentLoopConfig {
                cdp_port: None,
                ..Default::default()
            },
            &obs,
            &provider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(rep.final_state, TaskState::Completed);
    assert_eq!(rep.turns_executed, 1);
}

#[tokio::test]
async fn annotation_and_draw_tasks_reject_fake_empty_completion_without_action() {
    let obs = MultiTurnObserver {
        observed_turns: Arc::new(AtomicU32::new(0)),
    };
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    // Turn 1 hallucinates `done: true` with `steps: []` on an annotation request.
    // Guard must reject fake completion, request vision, and execute Turn 2 `AnnotateScreen`.
    let provider = MockProvider::with_turn_plans(vec![
        TurnPlan {
            done: true,
            summary: "I circled VirtualBox already.".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: Vec::new(),
        },
        TurnPlan {
            done: true,
            summary: "Actually circled VirtualBox icon now.".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: vec![ActionStep {
                id: ActionId(1),
                action: ActionKind::AnnotateScreen {
                    title: Some("Oracle VirtualBox".to_string()),
                    message: Some("Located icon".to_string()),
                    annotations: vec![ScreenAnnotation {
                        shape: AnnotationShape::Circle,
                        color: AnnotationColor::Cyan,
                        point: Some(ScreenPoint { x: 47, y: 180 }),
                        radius: Some(45),
                        label: Some("Oracle VirtualBox".to_string()),
                        ..Default::default()
                    }],
                    clear: false,
                    mode: AnnotationMode::Replace,
                    layer: None,
                    ids: Vec::new(),
                    ttl_ms: None,
                    anchor: OverlayAnchor::Screen,
                    spotlight: None,
                    verify_overlay: false,
                },
                timeout_ms: 1000,
                verification: VerificationSpec::None,
            }],
        },
        TurnPlan {
            done: true,
            summary: "Verified overlay visually.".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: Vec::new(),
        },
    ]);

    let rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(954),
            "On the desktop screen, circle and point out where Oracle VirtualBox icon is.",
            &[],
            &AgentLoopConfig {
                cdp_port: None,
                ..Default::default()
            },
            &obs,
            &provider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(rep.final_state, TaskState::Completed);
    assert_eq!(rep.steps.len(), 1);
    assert!(matches!(
        rep.steps[0].action,
        ActionKind::AnnotateScreen { clear: false, .. }
    ));
}

#[tokio::test]
async fn preprocess_fast_path_focuses_open_app_without_calling_llm() {
    use seadive_core::WindowInfo;

    struct OpenNotepadObserver;
    impl LoopObserver for OpenNotepadObserver {
        fn observe<'a>(
            &'a self,
            turn: usize,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            let win = WindowInfo {
                id: WindowId(77),
                pid: 777,
                process_name: Some("notepad.exe".to_string()),
                title: "Untitled - Notepad".to_string(),
                class_name: "Notepad".to_string(),
                rect: Rect {
                    left: 50,
                    top: 50,
                    right: 850,
                    bottom: 650,
                },
                client_rect: Rect::default(),
                dpi: 96,
                is_visible: true,
                is_minimized: false,
                is_foreground: false,
            };
            Box::pin(async move {
                Ok(TurnSnapshot {
                    observation: DesktopObservation {
                        active_window: None,
                        target_window: None,
                        windows: vec![win],
                        focused_element: None,
                        tree: Vec::new(),
                        uia_error: None,
                        capture: None,
                        timestamp_ms: turn as u64,
                    },
                    browser: None,
                    screenshot: None,
                    frame_origin: ScreenPoint { x: 0, y: 0 },
                })
            })
        }
    }

    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    // Empty MockProvider would fail if called — proves 0-LLM local deterministic fast-path ran!
    let provider = MockProvider::with_turn_plans(vec![]);
    let rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(955),
            "Open Notepad",
            &[],
            &AgentLoopConfig {
                cdp_port: None,
                ..Default::default()
            },
            &OpenNotepadObserver,
            &provider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(rep.final_state, TaskState::Completed, "err={:?}", rep.error);
    assert_eq!(rep.turns_executed, 0);
    assert_eq!(exec.calls.load(Ordering::SeqCst), 1);
    assert!(matches!(
        rep.steps.first().map(|s| &s.action),
        Some(ActionKind::FocusWindow {
            window: WindowId(77)
        })
    ));
}

#[tokio::test]
async fn multistep_app_prompt_prefocuses_open_app_before_calling_llm() {
    use seadive_core::WindowInfo;

    struct OpenNotepadObserver {
        observe_calls: Arc<AtomicU32>,
    }
    impl LoopObserver for OpenNotepadObserver {
        fn observe<'a>(
            &'a self,
            turn: usize,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            self.observe_calls.fetch_add(1, Ordering::SeqCst);
            let win = WindowInfo {
                id: WindowId(88),
                pid: 888,
                process_name: Some("notepad.exe".to_string()),
                title: "Notes - Notepad".to_string(),
                class_name: "Notepad".to_string(),
                rect: Rect {
                    left: 50,
                    top: 50,
                    right: 850,
                    bottom: 650,
                },
                client_rect: Rect::default(),
                dpi: 96,
                is_visible: true,
                is_minimized: false,
                is_foreground: false,
            };
            Box::pin(async move {
                Ok(TurnSnapshot {
                    observation: DesktopObservation {
                        active_window: None,
                        target_window: None,
                        windows: vec![win],
                        focused_element: None,
                        tree: Vec::new(),
                        uia_error: None,
                        capture: None,
                        timestamp_ms: turn as u64,
                    },
                    browser: None,
                    screenshot: None,
                    frame_origin: ScreenPoint { x: 0, y: 0 },
                })
            })
        }
    }

    struct ExpectPrefocusProvider {
        calls: Arc<AtomicU32>,
    }
    impl IntelligenceProvider for ExpectPrefocusProvider {
        fn plan<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::AgentPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn plan_turn<'a>(
            &'a self,
            ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnPlan, IntelligenceError>> + Send + 'a>>
        {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let saw_prefocus = ctx
                .recent_results
                .iter()
                .any(|r| r.contains("turn 0 pre-focused"));
            Box::pin(async move {
                assert!(
                    saw_prefocus,
                    "expected turn 0 pre-focus note before LLM turn, got {:?}",
                    ctx.recent_results
                );
                Ok(TurnPlan {
                    done: true,
                    summary: "Done after pre-focus".to_string(),
                    display_text: None,
                    question: None,
                    needs_vision: false,
                    blocked: false,
                    steps: Vec::new(),
                })
            })
        }
        fn interpret<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::Interpretation, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn recover<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _failure: &'a seadive_intelligence::RecoveryContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::RecoveryPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn transcribe_wav<'a>(
            &'a self,
            _wav: &'a [u8],
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<String, IntelligenceError>> + Send + 'a>> {
            Box::pin(async { unreachable!("unused") })
        }
    }

    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: true,
        step_delay: Duration::ZERO,
    };
    let obs_calls = Arc::new(AtomicU32::new(0));
    let llm_calls = Arc::new(AtomicU32::new(0));
    let rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(956),
            "Open Notepad and check the text",
            &[],
            &AgentLoopConfig {
                cdp_port: None,
                ..Default::default()
            },
            &OpenNotepadObserver {
                observe_calls: Arc::clone(&obs_calls),
            },
            &ExpectPrefocusProvider {
                calls: Arc::clone(&llm_calls),
            },
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(rep.final_state, TaskState::Completed, "err={:?}", rep.error);
    assert_eq!(llm_calls.load(Ordering::SeqCst), 1);
    assert_eq!(exec.calls.load(Ordering::SeqCst), 1);
    assert_eq!(obs_calls.load(Ordering::SeqCst), 2);
    assert!(matches!(
        rep.steps.first().map(|s| &s.action),
        Some(ActionKind::FocusWindow {
            window: WindowId(88)
        })
    ));
}

#[tokio::test]
async fn preprocess_enforces_annotate_screen_even_when_turn_returns_non_annotation_done() {
    let obs = MultiTurnObserver {
        observed_turns: Arc::new(AtomicU32::new(0)),
    };
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    // Turn 1 tries to finish with a Wait step instead of AnnotateScreen on "show on the screen".
    let provider = MockProvider::with_turn_plans(vec![
        TurnPlan {
            done: true,
            summary: "Waited without annotating".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: vec![ActionStep {
                id: ActionId(1),
                action: ActionKind::Wait { duration_ms: 10 },
                timeout_ms: 1000,
                verification: VerificationSpec::None,
            }],
        },
        TurnPlan {
            done: true,
            summary: "Annotated Settings".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: vec![ActionStep {
                id: ActionId(2),
                action: ActionKind::AnnotateScreen {
                    title: Some("Settings".to_string()),
                    message: Some("Step 1".to_string()),
                    annotations: vec![ScreenAnnotation {
                        shape: AnnotationShape::Box,
                        color: AnnotationColor::Cyan,
                        rect: Some(Rect {
                            left: 100,
                            top: 100,
                            right: 180,
                            bottom: 140,
                        }),
                        label: Some("Settings".to_string()),
                        step: Some(1),
                        ..Default::default()
                    }],
                    clear: false,
                    mode: AnnotationMode::Replace,
                    layer: None,
                    ids: Vec::new(),
                    ttl_ms: None,
                    anchor: OverlayAnchor::Screen,
                    spotlight: None,
                    verify_overlay: false,
                },
                timeout_ms: 1000,
                verification: VerificationSpec::None,
            }],
        },
        TurnPlan {
            done: true,
            summary: "Verified visually".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: Vec::new(),
        },
    ]);

    let rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(956),
            "Show on the screen with numbered steps where Settings is",
            &[],
            &AgentLoopConfig {
                cdp_port: None,
                ..Default::default()
            },
            &obs,
            &provider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(rep.final_state, TaskState::Completed, "err={:?}", rep.error);
    assert!(
        rep.steps
            .iter()
            .any(|s| matches!(s.action, ActionKind::AnnotateScreen { clear: false, .. })),
        "must enforce annotate_screen before completing: {:?}",
        rep.steps
    );
}

#[tokio::test]
async fn identical_frames_attach_screen_delta_and_reuse_som_cache() {
    use seadive_core::CapturedFrame;
    use std::sync::Mutex;

    struct IdenticalFrameProvider {
        seen_recent: Arc<Mutex<Vec<Vec<String>>>>,
        plans: Arc<Mutex<std::collections::VecDeque<TurnPlan>>>,
    }
    impl IntelligenceProvider for IdenticalFrameProvider {
        fn plan<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::AgentPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn plan_turn<'a>(
            &'a self,
            ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnPlan, IntelligenceError>> + Send + 'a>>
        {
            self.seen_recent
                .lock()
                .unwrap()
                .push(ctx.recent_results.clone());
            let next = self.plans.lock().unwrap().pop_front().unwrap();
            Box::pin(async move { Ok(next) })
        }
        fn interpret<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::Interpretation, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn recover<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _failure: &'a seadive_intelligence::RecoveryContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::RecoveryPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn transcribe_wav<'a>(
            &'a self,
            _wav: &'a [u8],
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<String, IntelligenceError>> + Send + 'a>> {
            Box::pin(async { unreachable!("unused") })
        }
    }

    struct FixedShotObserver {
        frame: CapturedFrame,
    }
    impl LoopObserver for FixedShotObserver {
        fn observe<'a>(
            &'a self,
            turn: usize,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            let f = self.frame.clone();
            Box::pin(async move {
                Ok(TurnSnapshot {
                    observation: DesktopObservation {
                        active_window: None,
                        target_window: None,
                        windows: Vec::new(),
                        focused_element: None,
                        tree: Vec::new(),
                        uia_error: None,
                        capture: None,
                        timestamp_ms: turn as u64,
                    },
                    browser: None,
                    screenshot: Some(f),
                    frame_origin: ScreenPoint { x: 0, y: 0 },
                })
            })
        }
    }

    let mut bgra = vec![0xF0; CapturedFrame::expected_len(160, 120)];
    for y in 20..44u32 {
        for x in 20..44u32 {
            let idx = ((y * 160 + x) * 4) as usize;
            bgra[idx] = 20;
            bgra[idx + 1] = 20;
            bgra[idx + 2] = 20;
            bgra[idx + 3] = 255;
        }
    }
    let obs = FixedShotObserver {
        frame: CapturedFrame {
            width: 160,
            height: 120,
            bgra_pixels: bgra,
        },
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let provider = IdenticalFrameProvider {
        seen_recent: Arc::clone(&seen),
        plans: Arc::new(Mutex::new(std::collections::VecDeque::from(vec![
            TurnPlan {
                done: false,
                summary: "Wait once".to_string(),
                display_text: None,
                question: None,
                needs_vision: false,
                blocked: false,
                steps: vec![ActionStep {
                    id: ActionId(1),
                    action: ActionKind::Wait { duration_ms: 5 },
                    timeout_ms: 1000,
                    verification: VerificationSpec::None,
                }],
            },
            TurnPlan {
                done: true,
                summary: "Done".to_string(),
                display_text: None,
                question: None,
                needs_vision: false,
                blocked: false,
                steps: Vec::new(),
            },
        ]))),
    };
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };

    let rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(957),
            "Inspect screen",
            &[],
            &AgentLoopConfig {
                cdp_port: None,
                ..Default::default()
            },
            &obs,
            &provider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(rep.final_state, TaskState::Completed);
    let recents = seen.lock().unwrap();
    assert_eq!(recents.len(), 2);
    assert!(
        recents[1]
            .iter()
            .any(|r| r.contains("screen_delta: unchanged")),
        "expected Turn 2 screen_delta unchanged hint, got: {:?}",
        recents[1]
    );
}

#[tokio::test]
async fn zero_observe_fast_paths_skip_observer_and_llm() {
    struct PanicObserver;
    impl LoopObserver for PanicObserver {
        fn observe<'a>(
            &'a self,
            _turn: usize,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            Box::pin(async { panic!("observer must NOT be called for zero-observe fast paths") })
        }
    }

    struct PanicProvider;
    impl IntelligenceProvider for PanicProvider {
        fn plan<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::AgentPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { panic!("LLM must NOT be called for fast path") })
        }
        fn plan_turn<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnPlan, IntelligenceError>> + Send + 'a>>
        {
            Box::pin(async { panic!("LLM must NOT be called for fast path") })
        }
        fn interpret<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::Interpretation, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { panic!("LLM must NOT be called for fast path") })
        }
        fn recover<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _failure: &'a seadive_intelligence::RecoveryContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::RecoveryPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { panic!("LLM must NOT be called for fast path") })
        }
        fn transcribe_wav<'a>(
            &'a self,
            _wav: &'a [u8],
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<String, IntelligenceError>> + Send + 'a>> {
            Box::pin(async { unreachable!("unused") })
        }
    }

    struct RecordingOverlay(Arc<AtomicU32>);
    impl UiOverlaySink for RecordingOverlay {
        fn show(&self, _cue: seadive_windows::OverlayCue) {}
        fn clear(&self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: true,
        step_delay: Duration::ZERO,
    };
    let cleared = Arc::new(AtomicU32::new(0));
    let overlay = RecordingOverlay(Arc::clone(&cleared));
    let orch = Orchestrator::default();

    let clear_rep = orch
        .execute_interactive_task_with_overlay(
            TaskId(960),
            "Please clear the annotations",
            &[],
            &AgentLoopConfig::default(),
            &PanicObserver,
            &PanicProvider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            Some(&overlay),
        )
        .await;
    assert_eq!(clear_rep.final_state, TaskState::Completed);
    assert_eq!(clear_rep.turns_executed, 0);
    assert!(cleared.load(Ordering::SeqCst) >= 1);

    for prompt in [
        "Mute volume",
        "Show desktop",
        "Open wifi settings",
        "Open Downloads folder",
    ] {
        let rep = orch
            .execute_interactive_task_with_overlay(
                TaskId(961),
                prompt,
                &[],
                &AgentLoopConfig::default(),
                &PanicObserver,
                &PanicProvider,
                &exec,
                Some(&ApproveAll),
                None,
                &TaskControl::default(),
                None,
            )
            .await;
        assert_eq!(rep.final_state, TaskState::Completed, "failed for {prompt}");
        assert_eq!(rep.turns_executed, 0, "expected 0 turns for {prompt}");
    }
    assert_eq!(exec.calls.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn forbidden_browser_guard_rejects_hallucinated_browser_on_local_app_prompt() {
    struct EmptyObserver;
    impl LoopObserver for EmptyObserver {
        fn observe<'a>(
            &'a self,
            turn: usize,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            Box::pin(async move {
                Ok(TurnSnapshot {
                    observation: DesktopObservation {
                        active_window: None,
                        target_window: None,
                        windows: Vec::new(),
                        focused_element: None,
                        tree: Vec::new(),
                        uia_error: None,
                        capture: None,
                        timestamp_ms: turn as u64,
                    },
                    browser: None,
                    screenshot: None,
                    frame_origin: ScreenPoint { x: 0, y: 0 },
                })
            })
        }
    }

    struct HallucinatingBrowserProvider {
        calls: Arc<AtomicU32>,
    }
    impl IntelligenceProvider for HallucinatingBrowserProvider {
        fn plan<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::AgentPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn plan_turn<'a>(
            &'a self,
            ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnPlan, IntelligenceError>> + Send + 'a>>
        {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            let saw_reject = ctx
                .recent_results
                .iter()
                .any(|r| r.contains("forbidden_tools includes `launch_browser`"));
            Box::pin(async move {
                if n == 0 {
                    Ok(TurnPlan {
                        done: false,
                        summary: "Wrongly launching chrome".to_string(),
                        display_text: None,
                        question: None,
                        needs_vision: false,
                        blocked: false,
                        steps: vec![ActionStep {
                            id: ActionId(1),
                            action: ActionKind::LaunchApp {
                                executable: "chrome.exe".to_string(),
                                args: Vec::new(),
                                working_dir: None,
                            },
                            timeout_ms: 2000,
                            verification: VerificationSpec::None,
                        }],
                    })
                } else {
                    assert!(saw_reject, "expected guard feedback on retry turn");
                    Ok(TurnPlan {
                        done: true,
                        summary: "Launched MyCustomApp".to_string(),
                        display_text: None,
                        question: None,
                        needs_vision: false,
                        blocked: false,
                        steps: vec![ActionStep {
                            id: ActionId(1),
                            action: ActionKind::LaunchApp {
                                executable: "MyCustomApp".to_string(),
                                args: Vec::new(),
                                working_dir: None,
                            },
                            timeout_ms: 2000,
                            verification: VerificationSpec::None,
                        }],
                    })
                }
            })
        }
        fn interpret<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::Interpretation, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn recover<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _failure: &'a seadive_intelligence::RecoveryContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::RecoveryPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { unreachable!("unused") })
        }
        fn transcribe_wav<'a>(
            &'a self,
            _wav: &'a [u8],
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<String, IntelligenceError>> + Send + 'a>> {
            Box::pin(async { unreachable!("unused") })
        }
    }

    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: true,
        step_delay: Duration::ZERO,
    };
    let calls = Arc::new(AtomicU32::new(0));
    let provider = HallucinatingBrowserProvider {
        calls: Arc::clone(&calls),
    };
    let rep = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(962),
            "Open MyCustomApp and check status",
            &[],
            &AgentLoopConfig::default(),
            &EmptyObserver,
            &provider,
            &exec,
            Some(&ApproveAll),
            None,
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(rep.final_state, TaskState::Completed);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        exec.calls.load(Ordering::SeqCst),
        1,
        "hallucinated browser launch must be rejected BEFORE execution"
    );
}

#[tokio::test]
async fn orchestrator_forwards_display_text_in_planned_event() {
    use seadive_agent::{AgentEvent, AgentEventSink};

    struct CaptureSink(Arc<std::sync::Mutex<Vec<Option<String>>>>);
    impl AgentEventSink for CaptureSink {
        fn on_event(&self, event: AgentEvent) {
            if let AgentEvent::Planned { display_text, .. } = event {
                self.0.lock().unwrap().push(display_text);
            }
        }
    }

    struct EmptyObserver;
    impl LoopObserver for EmptyObserver {
        fn observe<'a>(
            &'a self,
            turn: usize,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            Box::pin(async move {
                Ok(TurnSnapshot {
                    observation: DesktopObservation {
                        active_window: None,
                        target_window: None,
                        windows: Vec::new(),
                        focused_element: None,
                        tree: Vec::new(),
                        uia_error: None,
                        capture: None,
                        timestamp_ms: turn as u64,
                    },
                    browser: None,
                    screenshot: None,
                    frame_origin: ScreenPoint { x: 0, y: 0 },
                })
            })
        }
    }

    let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = CaptureSink(Arc::clone(&captured));
    let provider = MockProvider::with_turn_plans(vec![TurnPlan {
        done: true,
        summary: "Saved notes.txt in Documents".to_string(),
        display_text: Some("All set! Saved your notes.".to_string()),
        question: None,
        needs_vision: false,
        blocked: false,
        steps: Vec::new(),
    }]);
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: true,
        step_delay: Duration::ZERO,
    };

    let report = Orchestrator::default()
        .execute_interactive_task_with_overlay(
            TaskId(999),
            "Save my notes",
            &[],
            &AgentLoopConfig::default(),
            &EmptyObserver,
            &provider,
            &exec,
            Some(&ApproveAll),
            Some(&sink),
            &TaskControl::default(),
            None,
        )
        .await;
    assert_eq!(report.final_state, TaskState::Completed);
    assert_eq!(
        *captured.lock().unwrap(),
        vec![Some("All set! Saved your notes.".to_string())]
    );
}

#[tokio::test]
async fn close_shortcut_auto_verifies_tab_closure_and_unverified_close_waits_for_confirmation() {
    struct CloseObserver {
        calls: Arc<AtomicU32>,
        browser: Option<BrowserDomSnapshot>,
        foreground: Option<WindowInfo>,
        clear_after_first: bool,
    }
    impl LoopObserver for CloseObserver {
        fn observe<'a>(
            &'a self,
            turn: usize,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            Box::pin(async move {
                let call = self.calls.fetch_add(1, Ordering::SeqCst);
                let cleared = self.clear_after_first && call >= 1;
                let foreground = (!cleared).then(|| self.foreground.clone()).flatten();
                let browser = (!cleared).then(|| self.browser.clone()).flatten();
                Ok(TurnSnapshot {
                    observation: DesktopObservation {
                        active_window: foreground.clone(),
                        target_window: foreground.clone(),
                        windows: foreground.into_iter().collect(),
                        focused_element: None,
                        tree: Vec::new(),
                        uia_error: None,
                        capture: None,
                        timestamp_ms: turn as u64,
                    },
                    browser,
                    screenshot: None,
                    frame_origin: ScreenPoint { x: 0, y: 0 },
                })
            })
        }
    }

    struct RecordingExecutor {
        checks: std::sync::Mutex<Vec<VerificationSpec>>,
    }
    impl ActionExecutor for RecordingExecutor {
        fn execute<'a>(
            &'a self,
            _action: &'a ActionKind,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<ActionOutput, AgentError>> + Send + 'a>> {
            Box::pin(async { Ok(ActionOutput::None) })
        }
        fn verify<'a>(
            &'a self,
            spec: &'a VerificationSpec,
            _timeout: Duration,
        ) -> Pin<Box<dyn Future<Output = Result<(), AgentError>> + Send + 'a>> {
            self.checks.lock().unwrap().push(spec.clone());
            Box::pin(async { Ok(()) })
        }
    }

    let chrome = WindowInfo {
        id: WindowId(55),
        pid: 7,
        process_name: Some("chrome.exe".to_string()),
        title: "Example Domain - Google Chrome".to_string(),
        class_name: "Chrome_WidgetWin_1".to_string(),
        rect: Rect::default(),
        client_rect: Rect::default(),
        dpi: 96,
        is_visible: true,
        is_minimized: false,
        is_foreground: true,
    };
    let browser = BrowserDomSnapshot {
        port: 9222,
        target_id: "tab-active".to_string(),
        title: "Example Domain".to_string(),
        url: "https://example.com/".to_string(),
        page_state: None,
        elements: Vec::new(),
    };
    let tab_close_plan = TurnPlan {
        done: true,
        summary: "Closed active tab".to_string(),
        display_text: None,
        question: None,
        needs_vision: false,
        blocked: false,
        steps: vec![ActionStep {
            id: ActionId(1),
            action: ActionKind::PressKey {
                keys: vec!["ctrl".to_string(), "w".to_string()],
            },
            timeout_ms: 1000,
            verification: VerificationSpec::None,
        }],
    };

    // 1. Ctrl+W on a foreground Chromium window gets verified via the observed CDP target.
    let checks = std::sync::Mutex::new(Vec::new());
    let report = Orchestrator::default()
        .execute_interactive_task(
            TaskId(1),
            "Close the active tab",
            &[],
            &AgentLoopConfig::default(),
            &CloseObserver {
                calls: Arc::new(AtomicU32::new(0)),
                browser: Some(browser),
                foreground: Some(chrome.clone()),
                clear_after_first: false,
            },
            &MockProvider::with_turn_plans(vec![tab_close_plan.clone()]),
            &RecordingExecutor { checks },
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;
    assert_eq!(report.final_state, TaskState::Completed);
    assert_eq!(report.turns_executed, 1);
    assert_eq!(report.audit[0].outcome, "ok");
    // Re-read through a fresh recording run to assert the exact verification spec passed.
    let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
    struct CaptureExecutor(Arc<std::sync::Mutex<Vec<VerificationSpec>>>);
    impl ActionExecutor for CaptureExecutor {
        fn execute<'a>(
            &'a self,
            _action: &'a ActionKind,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<ActionOutput, AgentError>> + Send + 'a>> {
            Box::pin(async { Ok(ActionOutput::None) })
        }
        fn verify<'a>(
            &'a self,
            spec: &'a VerificationSpec,
            _timeout: Duration,
        ) -> Pin<Box<dyn Future<Output = Result<(), AgentError>> + Send + 'a>> {
            self.0.lock().unwrap().push(spec.clone());
            Box::pin(async { Ok(()) })
        }
    }
    let _ = Orchestrator::default()
        .execute_interactive_task(
            TaskId(2),
            "Close the active tab",
            &[],
            &AgentLoopConfig::default(),
            &CloseObserver {
                calls: Arc::new(AtomicU32::new(0)),
                browser: Some(BrowserDomSnapshot {
                    port: 9222,
                    target_id: "tab-active".to_string(),
                    title: "Example Domain".to_string(),
                    url: "https://example.com/".to_string(),
                    page_state: None,
                    elements: Vec::new(),
                }),
                foreground: Some(chrome.clone()),
                clear_after_first: false,
            },
            &MockProvider::with_turn_plans(vec![tab_close_plan.clone()]),
            &CaptureExecutor(Arc::clone(&captured)),
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;
    assert_eq!(
        *captured.lock().unwrap(),
        vec![VerificationSpec::BrowserTabClosed {
            endpoint_port: 9222,
            target_id: "tab-active".to_string(),
        }]
    );

    // 2. Without CDP/window verification, done:true on an unverified close shortcut is rejected
    //    and forces a fresh observation turn instead of falsely completing.
    let observed = Arc::new(AtomicU32::new(0));
    let provider = MockProvider::with_turn_plans(vec![
        tab_close_plan.clone(),
        TurnPlan {
            done: true,
            summary: "Confirmed tab closed".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: Vec::new(),
        },
    ]);
    let report = Orchestrator::default()
        .execute_interactive_task(
            TaskId(3),
            "Close the active tab",
            &[],
            &AgentLoopConfig::default(),
            &CloseObserver {
                calls: Arc::clone(&observed),
                browser: None,
                foreground: Some(chrome),
                clear_after_first: true,
            },
            &provider,
            &RecordingExecutor {
                checks: std::sync::Mutex::new(Vec::new()),
            },
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;
    assert_eq!(report.final_state, TaskState::Completed);
    assert_eq!(observed.load(Ordering::SeqCst), 2);
    assert_eq!(report.turns_executed, 2);
    assert_eq!(report.audit.len(), 1);

    // 3. Repeatedly unverified close hallucinations fail honestly instead of completing.
    let observed = Arc::new(AtomicU32::new(0));
    let provider = MockProvider::with_turn_plans(vec![
        tab_close_plan.clone(),
        tab_close_plan.clone(),
        tab_close_plan.clone(),
        tab_close_plan.clone(),
    ]);
    let report = Orchestrator::default()
        .execute_interactive_task(
            TaskId(4),
            "Close the active tab",
            &[],
            &AgentLoopConfig::default(),
            &CloseObserver {
                calls: Arc::clone(&observed),
                browser: None,
                foreground: None,
                clear_after_first: false,
            },
            &provider,
            &RecordingExecutor {
                checks: std::sync::Mutex::new(Vec::new()),
            },
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;
    assert_eq!(report.final_state, TaskState::Failed);
    assert!(
        report
            .error
            .as_deref()
            .is_some_and(|err| err.contains("could not be confirmed"))
    );
    assert_eq!(observed.load(Ordering::SeqCst), 3);

    // 4. Claiming closed with steps:[] while desktop/browser state is unchanged is also rejected.
    let observed = Arc::new(AtomicU32::new(0));
    let empty_done_plan = TurnPlan {
        done: true,
        summary: "Claimed closed".to_string(),
        display_text: None,
        question: None,
        needs_vision: false,
        blocked: false,
        steps: Vec::new(),
    };
    let provider = MockProvider::with_turn_plans(vec![
        tab_close_plan,
        empty_done_plan.clone(),
        empty_done_plan.clone(),
        empty_done_plan,
    ]);
    let report = Orchestrator::default()
        .execute_interactive_task(
            TaskId(5),
            "Close the active tab",
            &[],
            &AgentLoopConfig::default(),
            &CloseObserver {
                calls: Arc::clone(&observed),
                browser: None,
                foreground: None,
                clear_after_first: false,
            },
            &provider,
            &RecordingExecutor {
                checks: std::sync::Mutex::new(Vec::new()),
            },
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;
    assert_eq!(report.final_state, TaskState::Failed);
    assert!(
        report
            .error
            .as_deref()
            .is_some_and(|err| err.contains("desktop/browser state unchanged"))
    );
    assert_eq!(observed.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn browser_tab_closed_verification_polls_loopback_cdp_target_list() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;

    let body = Arc::new(std::sync::Mutex::new(
        r#"[{"id":"tab-1","type":"page","title":"Example","url":"https://example.com/","webSocketDebuggerUrl":"ws://127.0.0.1:1/devtools/page/tab-1"}]"#
            .to_string(),
    ));
    let stop = Arc::new(AtomicBool::new(false));
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback test server");
    let port = listener.local_addr().expect("local addr").port();
    listener
        .set_nonblocking(true)
        .expect("nonblocking listener");
    let body_srv = Arc::clone(&body);
    let stop_srv = Arc::clone(&stop);
    let server = std::thread::spawn(move || {
        while !stop_srv.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                    let mut request = [0u8; 1024];
                    let _ = stream.read(&mut request);
                    let payload = body_srv.lock().unwrap().clone();
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        payload.len(),
                        payload
                    );
                    let _ = stream.write_all(response.as_bytes());
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let executor = DesktopExecutor::connect().expect("desktop executor connects");
    let spec = VerificationSpec::BrowserTabClosed {
        endpoint_port: port,
        target_id: "tab-1".to_string(),
    };
    let err = executor
        .verify(&spec, Duration::from_millis(120))
        .await
        .expect_err("still-open tab must fail verification");
    assert_eq!(err.failure_class(), FailureClass::Timeout);
    *body.lock().unwrap() = "[]".to_string();
    executor
        .verify(&spec, Duration::from_millis(500))
        .await
        .expect("closed tab passes verification");

    stop.store(true, Ordering::SeqCst);
    let _ = server.join();
}

#[tokio::test]
async fn steering_during_observe_skips_stale_plan_and_pins_steering_note() {
    use std::sync::Mutex;

    struct SteerDuringObserve {
        calls: AtomicU32,
        control: TaskControl,
    }
    impl LoopObserver for SteerDuringObserve {
        fn observe<'a>(
            &'a self,
            turn: usize,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            let control = self.control.clone();
            Box::pin(async move {
                if n == 0 {
                    control.steer("Switch to Edge instead");
                }
                Ok(TurnSnapshot {
                    observation: DesktopObservation {
                        active_window: None,
                        target_window: None,
                        windows: Vec::new(),
                        focused_element: None,
                        tree: Vec::new(),
                        uia_error: None,
                        capture: None,
                        timestamp_ms: turn as u64,
                    },
                    browser: None,
                    screenshot: None,
                    frame_origin: ScreenPoint { x: 0, y: 0 },
                })
            })
        }
    }

    struct CaptureContextProvider {
        seen: Arc<Mutex<Vec<Vec<String>>>>,
    }
    impl IntelligenceProvider for CaptureContextProvider {
        fn plan<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::AgentPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { Err(IntelligenceError::Cancelled) })
        }
        fn plan_turn<'a>(
            &'a self,
            ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnPlan, IntelligenceError>> + Send + 'a>>
        {
            let seen = Arc::clone(&self.seen);
            let recent = ctx.recent_results.clone();
            Box::pin(async move {
                seen.lock().unwrap().push(recent);
                Ok(TurnPlan {
                    done: true,
                    summary: "Switched to Edge".to_string(),
                    display_text: Some("Switching to Edge.".to_string()),
                    question: None,
                    needs_vision: false,
                    blocked: false,
                    steps: Vec::new(),
                })
            })
        }
        fn interpret<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::Interpretation, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { Err(IntelligenceError::Cancelled) })
        }
        fn recover<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _failure: &'a seadive_intelligence::RecoveryContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::RecoveryPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async { Err(IntelligenceError::Cancelled) })
        }
        fn transcribe_wav<'a>(
            &'a self,
            _wav: &'a [u8],
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<String, IntelligenceError>> + Send + 'a>> {
            Box::pin(async { Err(IntelligenceError::Cancelled) })
        }
    }

    let control = TaskControl::default();
    let observer = SteerDuringObserve {
        calls: AtomicU32::new(0),
        control: control.clone(),
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let provider = CaptureContextProvider {
        seen: Arc::clone(&seen),
    };
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };

    // Push 14 noisy history lines after a user_steering note to verify pinning survives truncation.
    let mut history = vec!["user_steering: Original steer".to_string()];
    for i in 0..14 {
        history.push(format!("turn_noise_{i}"));
    }

    let report = Orchestrator::default()
        .execute_interactive_task_with_control(
            TaskId(991),
            "Open Chrome",
            &history,
            &AgentLoopConfig::default(),
            &observer,
            &provider,
            &exec,
            Some(&ApproveAll),
            None,
            &control,
        )
        .await;
    assert_eq!(report.final_state, TaskState::Completed);
    let contexts = seen.lock().unwrap();
    assert_eq!(
        contexts.len(),
        1,
        "stale observe turn must not call plan_turn"
    );
    assert!(
        contexts[0]
            .iter()
            .any(|n| n.contains("user_steering: Switch to Edge instead")),
        "expected live steering note in plan_turn context, got {:?}",
        contexts[0]
    );
    assert!(
        contexts[0]
            .iter()
            .any(|n| n.contains("user_steering: Original steer")),
        "expected pinned steering note to survive 12-item window, got {:?}",
        contexts[0]
    );
}

#[tokio::test]
async fn close_guard_blocks_stray_alt_f4_on_unrelated_window_after_target_closes() {
    struct TwoWindowObserver {
        calls: AtomicU32,
        chrome: WindowInfo,
        notepad: WindowInfo,
    }
    impl LoopObserver for TwoWindowObserver {
        fn observe<'a>(
            &'a self,
            turn: usize,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            let chrome = self.chrome.clone();
            let notepad = self.notepad.clone();
            Box::pin(async move {
                let (active, windows) = if n == 0 {
                    (Some(notepad.clone()), vec![notepad, chrome])
                } else {
                    (Some(chrome.clone()), vec![chrome])
                };
                Ok(TurnSnapshot {
                    observation: DesktopObservation {
                        active_window: active.clone(),
                        target_window: active,
                        windows,
                        focused_element: None,
                        tree: Vec::new(),
                        uia_error: None,
                        capture: None,
                        timestamp_ms: turn as u64,
                    },
                    browser: None,
                    screenshot: None,
                    frame_origin: ScreenPoint { x: 0, y: 0 },
                })
            })
        }
    }

    let chrome = WindowInfo {
        id: WindowId(20),
        pid: 2,
        process_name: Some("chrome.exe".to_string()),
        title: "Work - Chrome".to_string(),
        class_name: "Chrome_WidgetWin_1".to_string(),
        rect: Rect {
            left: 0,
            top: 0,
            right: 1200,
            bottom: 800,
        },
        client_rect: Rect::default(),
        dpi: 96,
        is_visible: true,
        is_minimized: false,
        is_foreground: true,
    };
    let notepad = WindowInfo {
        id: WindowId(10),
        pid: 1,
        process_name: Some("notepad.exe".to_string()),
        title: "Untitled - Notepad".to_string(),
        class_name: "Notepad".to_string(),
        rect: Rect {
            left: 100,
            top: 100,
            right: 700,
            bottom: 500,
        },
        client_rect: Rect::default(),
        dpi: 96,
        is_visible: true,
        is_minimized: false,
        is_foreground: true,
    };

    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let alt_f4_plan = TurnPlan {
        done: false,
        summary: "Close window with Alt+F4".to_string(),
        display_text: None,
        question: None,
        needs_vision: false,
        blocked: false,
        steps: vec![ActionStep {
            id: ActionId(1),
            action: ActionKind::PressKey {
                keys: vec!["alt".to_string(), "f4".to_string()],
            },
            timeout_ms: 1000,
            verification: VerificationSpec::None,
        }],
    };
    let provider = MockProvider::with_turn_plans(vec![
        alt_f4_plan.clone(),
        alt_f4_plan,
        TurnPlan {
            done: true,
            summary: "Notepad is closed".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: Vec::new(),
        },
    ]);

    let report = Orchestrator::default()
        .execute_interactive_task(
            TaskId(992),
            "Close notepad",
            &[],
            &AgentLoopConfig::default(),
            &TwoWindowObserver {
                calls: AtomicU32::new(0),
                chrome,
                notepad,
            },
            &provider,
            &exec,
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;

    assert_eq!(report.final_state, TaskState::Completed);
    assert_eq!(
        exec.calls.load(Ordering::SeqCst),
        1,
        "stray alt+f4 onto chrome.exe after notepad.exe closed must be blocked before execution"
    );
}

#[tokio::test]
async fn sequential_batch_captures_baseline_and_stops_immediately_on_assertion_mismatch() {
    use seadive_agent::AssertionBaseline;

    struct BaselineExec {
        executed: AtomicU32,
        baselines: AtomicU32,
        verify_called_with_baseline: AtomicU32,
        should_pass_assertion: bool,
    }
    impl ActionExecutor for BaselineExec {
        fn execute<'a>(
            &'a self,
            _action: &'a ActionKind,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<ActionOutput, AgentError>> + Send + 'a>> {
            Box::pin(async move {
                self.executed.fetch_add(1, Ordering::SeqCst);
                Ok(ActionOutput::None)
            })
        }
        fn verify<'a>(
            &'a self,
            _spec: &'a VerificationSpec,
            _timeout: Duration,
        ) -> Pin<Box<dyn Future<Output = Result<(), AgentError>> + Send + 'a>> {
            Box::pin(async { Ok(()) })
        }
        fn capture_baseline<'a>(
            &'a self,
            _spec: &'a VerificationSpec,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<AssertionBaseline, AgentError>> + Send + 'a>>
        {
            Box::pin(async move {
                self.baselines.fetch_add(1, Ordering::SeqCst);
                Ok(AssertionBaseline {
                    focused_window: Some(WindowId(100)),
                    ..AssertionBaseline::default()
                })
            })
        }
        fn verify_with_baseline<'a>(
            &'a self,
            spec: &'a VerificationSpec,
            baseline: &'a AssertionBaseline,
            _timeout: Duration,
        ) -> Pin<Box<dyn Future<Output = Result<(), AgentError>> + Send + 'a>> {
            Box::pin(async move {
                if matches!(spec, VerificationSpec::AssertFocusChanged) {
                    assert_eq!(baseline.focused_window, Some(WindowId(100)));
                    self.verify_called_with_baseline
                        .fetch_add(1, Ordering::SeqCst);
                    if !self.should_pass_assertion {
                        return Err(AgentError::Failure {
                            class: FailureClass::Timeout,
                            detail: "focus did not change".to_string(),
                        });
                    }
                }
                Ok(())
            })
        }
    }

    let steps = vec![
        ActionStep {
            id: ActionId(1),
            action: ActionKind::Click {
                target: seadive_core::ActionTarget::ScreenPoint(ScreenPoint { x: 10, y: 20 }),
                button: seadive_core::MouseButtonKind::Left,
            },
            timeout_ms: 500,
            verification: VerificationSpec::AssertFocusChanged,
        },
        ActionStep {
            id: ActionId(2),
            action: ActionKind::TypeText {
                target: None,
                text: "must not run".to_string(),
            },
            timeout_ms: 500,
            verification: VerificationSpec::None,
        },
    ];

    let fail_exec = BaselineExec {
        executed: AtomicU32::new(0),
        baselines: AtomicU32::new(0),
        verify_called_with_baseline: AtomicU32::new(0),
        should_pass_assertion: false,
    };
    let report = Orchestrator::default()
        .execute_plan(
            TaskId(1101),
            steps.clone(),
            &fail_exec,
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;
    assert_eq!(report.final_state, TaskState::Failed);
    assert_eq!(fail_exec.baselines.load(Ordering::SeqCst), 1);
    assert_eq!(
        fail_exec.verify_called_with_baseline.load(Ordering::SeqCst),
        1
    );
    assert_eq!(
        fail_exec.executed.load(Ordering::SeqCst),
        1,
        "step 2 must not execute after assertion mismatch"
    );

    let ok_exec = BaselineExec {
        executed: AtomicU32::new(0),
        baselines: AtomicU32::new(0),
        verify_called_with_baseline: AtomicU32::new(0),
        should_pass_assertion: true,
    };
    let report = Orchestrator::default()
        .execute_plan(
            TaskId(1102),
            steps,
            &ok_exec,
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;
    assert_eq!(report.final_state, TaskState::Completed);
    assert_eq!(ok_exec.executed.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn skips_unchanged_screenshot_on_repeat_turn_and_crops_for_look_at_region() {
    use std::sync::Mutex;

    struct StaticVisionObserver {
        frame: seadive_core::CapturedFrame,
    }
    impl LoopObserver for StaticVisionObserver {
        fn observe<'a>(
            &'a self,
            _turn: usize,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
            let frame = self.frame.clone();
            Box::pin(async move {
                let win = WindowInfo {
                    id: WindowId(555),
                    title: "Test Canvas".to_string(),
                    class_name: "TestClass".to_string(),
                    pid: 42,
                    process_name: Some("canvas.exe".to_string()),
                    rect: Rect {
                        left: 0,
                        top: 0,
                        right: 200,
                        bottom: 200,
                    },
                    client_rect: Rect {
                        left: 0,
                        top: 0,
                        right: 200,
                        bottom: 200,
                    },
                    dpi: 96,
                    is_visible: true,
                    is_minimized: false,
                    is_foreground: true,
                };
                Ok(TurnSnapshot {
                    observation: DesktopObservation {
                        active_window: Some(win.clone()),
                        target_window: Some(win.clone()),
                        windows: vec![win],
                        focused_element: None,
                        tree: Vec::new(),
                        uia_error: None,
                        capture: Some(seadive_perception::CaptureSummary {
                            width: 200,
                            height: 200,
                            byte_len: frame.bgra_pixels.len(),
                        }),
                        timestamp_ms: 1,
                    },
                    browser: None,
                    screenshot: Some(frame),
                    frame_origin: ScreenPoint { x: 0, y: 0 },
                })
            })
        }
    }

    type SeenFrameDims = Arc<Mutex<Vec<Option<(u32, u32)>>>>;
    struct CaptureSpyProvider {
        seen: SeenFrameDims,
    }
    impl IntelligenceProvider for CaptureSpyProvider {
        fn plan<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::AgentPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            unreachable!()
        }
        fn plan_turn<'a>(
            &'a self,
            ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<TurnPlan, IntelligenceError>> + Send + 'a>>
        {
            let dims = ctx.screenshot.as_ref().map(|f| (f.width, f.height));
            let mut seen = self.seen.lock().unwrap();
            let turn_idx = seen.len();
            seen.push(dims);
            drop(seen);
            Box::pin(async move {
                match turn_idx {
                    0 => Ok(TurnPlan {
                        done: false,
                        summary: "Wait without changing screen".to_string(),
                        display_text: None,
                        question: None,
                        needs_vision: false,
                        blocked: false,
                        steps: vec![ActionStep {
                            id: ActionId(1),
                            action: ActionKind::Wait { duration_ms: 10 },
                            timeout_ms: 500,
                            verification: VerificationSpec::None,
                        }],
                    }),
                    1 => Ok(TurnPlan {
                        done: false,
                        summary: "Inspect bottom-right quadrant".to_string(),
                        display_text: None,
                        question: None,
                        needs_vision: true,
                        blocked: false,
                        steps: vec![ActionStep {
                            id: ActionId(2),
                            action: ActionKind::LookAtRegion {
                                rect: Rect {
                                    left: 100,
                                    top: 80,
                                    right: 180,
                                    bottom: 160,
                                },
                            },
                            timeout_ms: 500,
                            verification: VerificationSpec::None,
                        }],
                    }),
                    _ => Ok(TurnPlan {
                        done: true,
                        summary: "Done after zoomed crop".to_string(),
                        display_text: None,
                        question: None,
                        needs_vision: false,
                        blocked: false,
                        steps: Vec::new(),
                    }),
                }
            })
        }
        fn interpret<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::Interpretation, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            unreachable!()
        }
        fn recover<'a>(
            &'a self,
            _ctx: &'a CompactContext,
            _failure: &'a seadive_intelligence::RecoveryContext,
            _cancel: &'a CancelToken,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<seadive_intelligence::RecoveryPlan, IntelligenceError>>
                    + Send
                    + 'a,
            >,
        > {
            unreachable!()
        }
        fn transcribe_wav<'a>(
            &'a self,
            _wav: &'a [u8],
            _cancel: &'a CancelToken,
        ) -> Pin<Box<dyn Future<Output = Result<String, IntelligenceError>> + Send + 'a>> {
            unreachable!()
        }
    }

    let mut px = vec![40u8; 200 * 200 * 4];
    for y in 80..160usize {
        for x in 100..180usize {
            let idx = (y * 200 + x) * 4;
            px[idx] = 10;
            px[idx + 1] = 200;
            px[idx + 2] = 250;
            px[idx + 3] = 255;
        }
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    let provider = CaptureSpyProvider {
        seen: Arc::clone(&seen),
    };
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let report = Orchestrator::default()
        .execute_interactive_task(
            TaskId(1103),
            "Inspect the canvas region",
            &[],
            &AgentLoopConfig {
                som_enabled: false,
                ..AgentLoopConfig::default()
            },
            &StaticVisionObserver {
                frame: seadive_core::CapturedFrame {
                    width: 200,
                    height: 200,
                    bgra_pixels: px,
                },
            },
            &provider,
            &exec,
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;

    assert_eq!(report.final_state, TaskState::Completed);
    let recorded = seen.lock().unwrap().clone();
    assert_eq!(
        recorded,
        vec![Some((200, 200)), None, Some((80, 80))],
        "turn 1 sends full frame, turn 2 skips unchanged frame, turn 3 sends exact 80x80 ROI crop"
    );
}

#[tokio::test]
async fn consecutive_jittered_observe_and_look_at_region_turns_stop_boundedly() {
    let plans: Vec<TurnPlan> = (0..8)
        .map(|i| TurnPlan {
            done: false,
            summary: format!("Zooming again {i}"),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: vec![
                ActionStep {
                    id: ActionId(1),
                    action: ActionKind::LookAtRegion {
                        rect: Rect {
                            left: 100 + i * 5,
                            top: 100 + i * 5,
                            right: 300 + i * 5,
                            bottom: 300 + i * 5,
                        },
                    },
                    timeout_ms: 1000,
                    verification: VerificationSpec::None,
                },
                ActionStep {
                    id: ActionId(2),
                    action: ActionKind::Observe {
                        window: None,
                        capture: true,
                    },
                    timeout_ms: 1000,
                    verification: VerificationSpec::None,
                },
            ],
        })
        .collect();
    let provider = MockProvider::with_turn_plans(plans);
    let exec = ScriptedExecutor {
        calls: AtomicU32::new(0),
        fail_first_attempts: 0,
        verify_already_true: false,
        step_delay: Duration::ZERO,
    };
    let report = Orchestrator::default()
        .execute_interactive_task(
            TaskId(1104),
            "Inspect repeatedly",
            &[],
            &AgentLoopConfig {
                som_enabled: false,
                ..AgentLoopConfig::default()
            },
            &ForcedVisionObserver {
                flags: Arc::new(std::sync::Mutex::new(Vec::new())),
            },
            &provider,
            &exec,
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;
    assert_eq!(report.final_state, TaskState::Failed);
    assert!(
        report.turns_executed <= 5,
        "observe-only loop must stop at <=5 turns, got {}",
        report.turns_executed
    );
    assert!(
        report
            .error
            .as_deref()
            .is_some_and(|e| e.contains("observe/look_at_region")),
        "unexpected error: {:?}",
        report.error
    );
}
