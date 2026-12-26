#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use seadive_core::{
    ActionId, ActionKind, CapturedFrame, IntelligenceConfig, Rect, UiElementInfo, UiTreeNode,
    WindowId, WindowInfo,
};
use seadive_intelligence::{
    AgentPlan, CompactBrowserContext, CompactBrowserElement, CredentialSource, IntelligenceError,
    IntelligenceProvider, LocalMoonshineStt, MockProvider, OpenAiProvider, TurnPlan,
    build_compact_context, decode_pcm16_wav_to_f32, downscale_frame_for_vlm,
    encode_frame_png_data_url, missing_moonshine_model_files, parse_and_validate_plan,
    parse_and_validate_transcript, parse_and_validate_turn_plan, resolve_moonshine_model_dir,
    score_element_relevance,
};
use seadive_perception::DesktopObservation;
use seadive_runtime::CancelToken;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct StaticKey(String);
impl CredentialSource for StaticKey {
    fn resolve_api_key(&self, _target: &str) -> Result<String, IntelligenceError> {
        Ok(self.0.clone())
    }
}

async fn spawn_http_mock(responses: Vec<(u16, String)>) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind local");
    let addr = listener.local_addr().expect("local addr");
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = Arc::clone(&hits);

    tokio::spawn(async move {
        for (status, body) in responses {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            hits_clone.fetch_add(1, Ordering::SeqCst);
            let mut buf = vec![0u8; 65536];
            let _ = socket.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(resp.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    (format!("http://{addr}/v1"), hits)
}

#[test]
fn context_minimization_redacts_secrets_and_caps_elements() {
    let obs = DesktopObservation {
        active_window: Some(WindowInfo {
            id: WindowId(1),
            pid: 42,
            process_name: Some("notepad.exe".to_string()),
            title: "Notes api_key=sk-1234567890abcdef".to_string(),
            class_name: "Notepad".to_string(),
            rect: Rect {
                left: 0,
                top: 0,
                right: 400,
                bottom: 300,
            },
            client_rect: Rect::default(),
            dpi: 96,
            is_visible: true,
            is_minimized: false,
            is_foreground: true,
        }),
        target_window: None,
        windows: vec![WindowInfo {
            id: WindowId(2),
            pid: 99,
            process_name: Some("viewer.exe".to_string()),
            title: "Workspace token=secret_bg".to_string(),
            class_name: "WorkerWindow".to_string(),
            rect: Rect {
                left: 100,
                top: 100,
                right: 900,
                bottom: 700,
            },
            client_rect: Rect::default(),
            dpi: 96,
            is_visible: true,
            is_minimized: false,
            is_foreground: false,
        }],
        focused_element: None,
        tree: (0..10)
            .map(|i| UiTreeNode {
                element: UiElementInfo {
                    runtime_id: vec![i],
                    name: format!("Item {i}"),
                    automation_id: format!("id_{i}"),
                    class_name: "Button".to_string(),
                    control_type: 50000,
                    control_type_name: "button".to_string(),
                    bounding_rect: Rect::default(),
                    is_enabled: i % 2 == 0,
                    is_offscreen: false,
                    has_keyboard_focus: false,
                    pid: 42,
                    ..Default::default()
                },
                depth: 1,
            })
            .collect(),
        uia_error: None,
        capture: None,
        timestamp_ms: 1,
    };

    let ctx = build_compact_context(
        "Use token=secret123",
        &obs,
        &["Bearer abcdefghij".to_string()],
        3,
        None,
    );
    assert!(!ctx.instruction.contains("secret123"));
    assert!(
        ctx.active_window
            .as_ref()
            .unwrap()
            .title
            .contains("[REDACTED]")
    );
    assert_eq!(ctx.elements.len(), 3);
    assert_eq!(ctx.windows.len(), 1);
    assert!(ctx.windows[0].title.contains("[REDACTED]"));
    assert!(!ctx.recent_results[0].contains("abcdefghij"));
}

#[test]
fn context_caps_oversized_untrusted_strings_to_protect_prompt_budget() {
    let huge = "x".repeat(20_000);
    let obs = DesktopObservation {
        active_window: Some(WindowInfo {
            id: WindowId(1),
            pid: 42,
            process_name: Some("viewer.exe".to_string()),
            title: format!("Title {huge}"),
            class_name: "Viewer".to_string(),
            rect: Rect {
                left: 0,
                top: 0,
                right: 400,
                bottom: 300,
            },
            client_rect: Rect::default(),
            dpi: 96,
            is_visible: true,
            is_minimized: false,
            is_foreground: true,
        }),
        target_window: None,
        windows: Vec::new(),
        focused_element: None,
        tree: vec![UiTreeNode {
            depth: 1,
            element: UiElementInfo {
                runtime_id: vec![1],
                name: format!("Name {huge}"),
                automation_id: format!("id_{huge}"),
                class_name: "Button".to_string(),
                control_type: 50000,
                control_type_name: format!("button {huge}"),
                bounding_rect: Rect {
                    left: 0,
                    top: 0,
                    right: 100,
                    bottom: 30,
                },
                is_enabled: true,
                is_offscreen: false,
                has_keyboard_focus: false,
                pid: 42,
                ..Default::default()
            },
        }],
        uia_error: None,
        capture: None,
        timestamp_ms: 1,
    };

    let ctx = build_compact_context(&huge, &obs, std::slice::from_ref(&huge), 4, None);
    assert!(ctx.instruction.chars().count() <= 2_048);
    assert!(
        ctx.active_window
            .as_ref()
            .is_some_and(|w| w.title.chars().count() <= 180)
    );
    assert_eq!(ctx.elements.len(), 1);
    assert!(ctx.elements[0].name.chars().count() <= 160);
    assert!(ctx.elements[0].automation_id.chars().count() <= 96);
    assert!(ctx.elements[0].control_type_name.chars().count() <= 32);
    assert!(ctx.recent_results[0].chars().count() <= 1_200);
}

#[test]
fn parser_rejects_malformed_empty_or_invalid_action_plans() {
    assert!(matches!(
        parse_and_validate_plan("{bad json"),
        Err(IntelligenceError::InvalidModelResponse { .. })
    ));

    let empty = r#"{"summary":"empty","steps":[]}"#;
    assert!(matches!(
        parse_and_validate_plan(empty),
        Err(IntelligenceError::InvalidModelResponse { .. })
    ));

    let bad_wait = r#"{"summary":"bad","steps":[{"id":1,"action":{"action":"wait","duration_ms":0},"timeout_ms":500}]}"#;
    assert!(matches!(
        parse_and_validate_plan(bad_wait),
        Err(IntelligenceError::InvalidModelResponse { .. })
    ));

    let valid = r#"{"summary":"drag and scroll","steps":[{"id":1,"action":{"action":"drag","button":"left","points":[{"x":10,"y":10},{"x":100,"y":120},{"x":200,"y":90}]},"timeout_ms":2000},{"id":2,"action":{"action":"scroll","target":null,"delta_x":0,"delta_y":-4},"timeout_ms":1000}]}"#;
    let plan = parse_and_validate_plan(valid).expect("valid drag/scroll plan parses");
    assert_eq!(plan.steps.len(), 2);
    assert_eq!(plan.steps[0].id, ActionId(1));
}

#[test]
fn parser_normalizes_aliases_numeric_strings_and_missing_verification() {
    let raw = r#"{
        "done": false,
        "summary": "Create and observe",
        "steps": [
            {"action": "Type", "text": "hello", "timeout_ms": "1500", "verification": null},
            {"action": "write_file", "path": "C:/tmp/a.txt", "content": "hi"},
            {"action": "observe"}
        ]
    }"#;
    let plan = parse_and_validate_turn_plan(raw).expect("normalized turn plan parses");
    assert!(!plan.done);
    assert_eq!(plan.steps.len(), 3);
    assert_eq!(plan.steps[0].id, ActionId(1));
    assert_eq!(plan.steps[0].timeout_ms, 1500);
    assert_eq!(
        plan.steps[0].verification,
        seadive_core::VerificationSpec::None
    );
    assert!(matches!(
        plan.steps[0].action,
        ActionKind::TypeText { ref text, .. } if text == "hello"
    ));
    assert_eq!(plan.steps[1].timeout_ms, 5000);
    assert!(matches!(
        plan.steps[1].action,
        ActionKind::FsWrite { ref path, ref content, .. }
            if path == &std::path::PathBuf::from("C:/tmp/a.txt") && content == "hi"
    ));
    assert!(matches!(
        plan.steps[2].action,
        ActionKind::Observe {
            window: None,
            capture: false
        }
    ));
}

#[test]
fn turn_plan_accepts_model_declared_blocked_state() {
    let blocked = parse_and_validate_turn_plan(
        r#"{"done":true,"blocked":true,"summary":"Blocked by sign-in page","steps":[]}"#,
    )
    .expect("blocked turn plan with empty steps must validate");
    assert!(blocked.blocked);
    assert!(blocked.done);
    assert!(blocked.steps.is_empty());

    let unblocked =
        parse_and_validate_turn_plan(r#"{"done":true,"summary":"Finished","steps":[]}"#)
            .expect("legacy turn plan without blocked field must validate");
    assert!(!unblocked.blocked);
}

#[test]
fn vision_fallback_encodes_bgra_frame_as_png_data_url() {
    let frame = CapturedFrame {
        width: 2,
        height: 2,
        bgra_pixels: vec![
            0, 0, 255, 255, // red
            0, 255, 0, 255, // green
            255, 0, 0, 255, // blue
            255, 255, 255, 255, // white
        ],
    };
    let url = encode_frame_png_data_url(&frame).expect("png data url");
    assert!(url.starts_with("data:image/png;base64,"));

    use base64::Engine;
    let b64 = url.strip_prefix("data:image/png;base64,").unwrap();
    let png_bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .expect("valid base64");
    let decoder = png::Decoder::new(std::io::Cursor::new(&png_bytes));
    let mut reader = decoder.read_info().expect("valid PNG header");
    let mut buf = vec![0u8; reader.output_buffer_size().expect("buf size")];
    let info = reader.next_frame(&mut buf).expect("decode PNG frame");
    assert_eq!(info.color_type, png::ColorType::Rgb);
    assert_eq!(
        &buf[..info.buffer_size()],
        &[
            255, 0, 0, // red
            0, 255, 0, // green
            0, 0, 255, // blue
            255, 255, 255, // white
        ]
    );
}

#[tokio::test]
async fn openai_provider_retries_503_once_and_never_retries_401() {
    let plan_json = serde_json::to_string(&AgentPlan {
        summary: "observe desktop".to_string(),
        steps: vec![seadive_core::ActionStep {
            id: ActionId(1),
            action: ActionKind::Observe {
                window: None,
                capture: false,
            },
            timeout_ms: 1500,
            verification: Default::default(),
        }],
    })
    .unwrap();
    let ok_envelope = serde_json::json!({
        "choices": [{ "message": { "content": plan_json } }]
    })
    .to_string();

    let (base_url, hits) = spawn_http_mock(vec![
        (503, r#"{"error":{"message":"busy"}}"#.to_string()),
        (200, ok_envelope),
    ])
    .await;

    let cfg = IntelligenceConfig {
        base_url,
        timeout_ms: 2000,
        max_retries: 2,
        ..Default::default()
    };
    let provider = OpenAiProvider::new(cfg, Arc::new(StaticKey("sk-test-key".to_string())))
        .expect("provider builds");

    let obs = DesktopObservation {
        active_window: None,
        target_window: None,
        windows: Vec::new(),
        focused_element: None,
        tree: Vec::new(),
        uia_error: None,
        capture: None,
        timestamp_ms: 1,
    };
    let ctx = build_compact_context("inspect desktop", &obs, &[], 8, None);
    let plan = provider
        .plan(&ctx, &CancelToken::new())
        .await
        .expect("retry after 503 succeeds");
    assert_eq!(plan.steps.len(), 1);
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    // 401 must fail immediately without retries.
    let (auth_url, auth_hits) = spawn_http_mock(vec![
        (401, r#"{"error":{"message":"bad key"}}"#.to_string()),
        (200, "{}".to_string()),
    ])
    .await;
    let auth_cfg = IntelligenceConfig {
        base_url: auth_url,
        timeout_ms: 2000,
        max_retries: 3,
        ..Default::default()
    };
    let auth_provider =
        OpenAiProvider::new(auth_cfg, Arc::new(StaticKey("bad".to_string()))).unwrap();
    let err = auth_provider
        .plan(&ctx, &CancelToken::new())
        .await
        .expect_err("401 must fail");
    assert!(matches!(
        err,
        IntelligenceError::AuthenticationFailed { .. }
    ));
    assert_eq!(auth_hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn mock_provider_returns_scripted_plan() {
    let mock = MockProvider::with_plan(AgentPlan {
        summary: "mock".to_string(),
        steps: vec![seadive_core::ActionStep {
            id: ActionId(7),
            action: ActionKind::Wait { duration_ms: 10 },
            timeout_ms: 500,
            verification: Default::default(),
        }],
    });
    let obs = DesktopObservation {
        active_window: None,
        target_window: None,
        windows: Vec::new(),
        focused_element: None,
        tree: Vec::new(),
        uia_error: None,
        capture: None,
        timestamp_ms: 1,
    };
    let ctx = build_compact_context("wait", &obs, &[], 4, None);
    let plan = mock.plan(&ctx, &CancelToken::new()).await.unwrap();
    assert_eq!(plan.steps[0].id, ActionId(7));
}

#[tokio::test]
async fn openai_provider_attaches_vision_image_url_and_rejects_malformed_content_without_retry() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let captured_req = Arc::new(tokio::sync::Mutex::new(String::new()));
    let captured_ref = Arc::clone(&captured_req);

    let plan_json = serde_json::to_string(&AgentPlan {
        summary: "vision plan".to_string(),
        steps: vec![seadive_core::ActionStep {
            id: ActionId(2),
            action: ActionKind::Observe {
                window: None,
                capture: false,
            },
            timeout_ms: 1000,
            verification: Default::default(),
        }],
    })
    .unwrap();
    let ok_envelope = serde_json::json!({
        "choices": [{ "message": { "content": plan_json } }]
    })
    .to_string();

    tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = vec![0u8; 65536];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            *captured_ref.lock().await = String::from_utf8_lossy(&buf[..n]).into_owned();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ok_envelope}",
                ok_envelope.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = vec![0u8; 65536];
            let _ = sock.read(&mut buf).await;
            let bad_body = serde_json::json!({
                "choices": [{ "message": { "content": "{not_valid_json" } }]
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{bad_body}",
                bad_body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = vec![0u8; 65536];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            *captured_ref.lock().await = String::from_utf8_lossy(&buf[..n]).into_owned();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ok_envelope}",
                ok_envelope.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });

    let cfg = IntelligenceConfig {
        base_url: format!("http://{addr}/v1"),
        timeout_ms: 2000,
        max_retries: 2,
        vision_enabled: true,
        ..Default::default()
    };
    let provider =
        OpenAiProvider::new(cfg, Arc::new(StaticKey("sk-vision-test".to_string()))).unwrap();

    let obs = DesktopObservation {
        active_window: None,
        target_window: None,
        windows: Vec::new(),
        focused_element: None,
        tree: Vec::new(),
        uia_error: None,
        capture: None,
        timestamp_ms: 1,
    };
    let frame = CapturedFrame {
        width: 1,
        height: 1,
        bgra_pixels: vec![0, 0, 255, 255],
    };
    let ctx = build_compact_context("click visible button", &obs, &[], 4, Some(frame));
    let plan = provider.plan(&ctx, &CancelToken::new()).await.unwrap();
    assert_eq!(plan.steps[0].id, ActionId(2));

    let sent_http = captured_req.lock().await;
    assert!(sent_http.contains("data:image/png;base64,"));
    assert!(sent_http.contains("image_url"));
    assert!(sent_http.contains("\"detail\":\"low\""));
    drop(sent_http);

    let err = provider
        .plan(&ctx, &CancelToken::new())
        .await
        .expect_err("malformed model content must fail without retry");
    assert!(matches!(
        err,
        IntelligenceError::InvalidModelResponse { .. }
    ));

    // Escalating `high_detail_vision` switches back to `"detail":"high"`.
    let mut hi_ctx = ctx.clone();
    hi_ctx.high_detail_vision = true;
    let _ = provider.plan(&hi_ctx, &CancelToken::new()).await;
    let hi_http = captured_req.lock().await;
    assert!(hi_http.contains("\"detail\":\"high\""));
}

#[tokio::test]
async fn turn_plan_validation_redacts_browser_context_and_steps_through_turns() {
    // Reject incomplete turn (`done: false`) with empty steps.
    assert!(parse_and_validate_turn_plan(r#"{"done":false,"summary":"wait","steps":[]}"#).is_err());

    // Legacy payloads omitting `done` default to `done: true`.
    let legacy = parse_and_validate_turn_plan(
        r#"{"summary":"done","steps":[{"id":1,"action":{"action":"wait","duration_ms":100},"timeout_ms":1000}]}"#,
    )
    .unwrap();
    assert!(legacy.done);
    assert_eq!(legacy.steps.len(), 1);

    // Completed turn (`done: true`) may omit steps.
    let finished = parse_and_validate_turn_plan(r#"{"done":true,"summary":"all set"}"#).unwrap();
    assert!(finished.done);
    assert!(finished.steps.is_empty());

    let obs = DesktopObservation {
        active_window: None,
        target_window: None,
        windows: Vec::new(),
        focused_element: None,
        tree: Vec::new(),
        uia_error: None,
        capture: None,
        timestamp_ms: 1,
    };
    let ctx = build_compact_context("compose email", &obs, &[], 8, None).with_browser(
        CompactBrowserContext {
            port: 9222,
            target_id: "tab-1".to_string(),
            title: "Gmail token=secret999".to_string(),
            url: "https://mail.google.com/?bearer=abc".to_string(),
            page_state: Some("media: playing sk-1234567890abcdef".to_string()),
            elements: vec![CompactBrowserElement {
                id: None,
                selector: "[aria-label=\"Compose\"]".to_string(),
                tag: "div".to_string(),
                role: "button".to_string(),
                label: "Compose sk-secret12345".to_string(),
                text: "Compose".to_string(),
                input_type: String::new(),
            }],
        },
    );
    let br = ctx.browser.as_ref().unwrap();
    assert!(!br.title.contains("secret999"));
    assert!(!br.elements[0].label.contains("sk-secret12345"));
    assert!(
        br.page_state
            .as_deref()
            .is_some_and(|s| s.contains("[REDACTED]"))
    );

    let mock = MockProvider::with_turn_plans(vec![
        TurnPlan {
            done: false,
            summary: "step 1".to_string(),
            display_text: None,
            question: None,
            needs_vision: false,
            blocked: false,
            steps: legacy.steps,
        },
        finished,
    ]);
    let t1 = mock.plan_turn(&ctx, &CancelToken::new()).await.unwrap();
    assert!(!t1.done);
    let t2 = mock.plan_turn(&ctx, &CancelToken::new()).await.unwrap();
    assert!(t2.done);

    // Optional clarifying question permits done=false with empty steps for user interaction.
    let q_plan = parse_and_validate_turn_plan(
        r#"{"done":false,"summary":"Ask destination drive","question":"Save to C or D drive?","steps":[]}"#,
    )
    .expect("turn plan with non-empty question and empty steps must validate");
    assert_eq!(q_plan.question.as_deref(), Some("Save to C or D drive?"));

    // needs_vision=true permits done=false with empty steps so orchestrator fetches a screenshot next turn.
    let v_plan = parse_and_validate_turn_plan(
        r#"{"done":false,"needs_vision":true,"summary":"Inspect canvas visually","steps":[]}"#,
    )
    .expect("turn plan requesting vision with empty steps must validate");
    assert!(v_plan.needs_vision);
    assert!(!v_plan.done);

    // Tolerate omitted `id` / `timeout_ms` / markdown fences from lightweight models while keeping validation strict.
    let no_id_plan = parse_and_validate_turn_plan(
        "```json\n{\"done\":false,\"summary\":\"Click result\",\"steps\":[{\"action\":{\"action\":\"browser_click\",\"endpoint_port\":9222,\"selector\":\"a#video-title\"}}]}\n```",
    )
    .expect("step omitting id and timeout_ms must normalize cleanly");
    assert_eq!(no_id_plan.steps[0].id, ActionId(1));
    assert_eq!(no_id_plan.steps[0].timeout_ms, 5000);

    let flat_step = parse_and_validate_turn_plan(
        r#"{"done":true,"summary":"Wait briefly","steps":[{"action":"wait","duration_ms":200}]}"#,
    )
    .expect("flat action object omitting id must normalize cleanly");
    assert_eq!(flat_step.steps[0].id, ActionId(1));
    assert_eq!(flat_step.steps[0].timeout_ms, 5000);

    // AnnotateScreen parses boxes/circles/arrows/text and clear flags cleanly.
    let ann_plan = parse_and_validate_turn_plan(
        r#"{"done":true,"summary":"Pointed out text input field","steps":[{"action":{"action":"annotate_screen","title":"Copilot Input","message":"Type here","annotations":[{"shape":"box","rect":{"left":100,"top":800,"right":700,"bottom":860},"color":"cyan","label":"Input","step":1},{"shape":"arrow","from":{"x":120,"y":700},"to":{"x":180,"y":798},"color":"amber"}]}}]}"#,
    )
    .expect("annotate_screen plan must parse cleanly");
    assert_eq!(ann_plan.steps.len(), 1);
    assert!(matches!(
        ann_plan.steps[0].action,
        ActionKind::AnnotateScreen { clear: false, .. }
    ));

    // plan_turn system prompt exposes annotate_screen capability to the LLM.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen_req = Arc::new(tokio::sync::Mutex::new(String::new()));
    let seen_req_bg = Arc::clone(&seen_req);
    let reply_json = serde_json::json!({
        "choices": [{ "message": { "content": r#"{"done":true,"summary":"Annotated","steps":[{"action":"annotate_screen","title":"Here","annotations":[{"shape":"circle","point":{"x":200,"y":200},"radius":20}]}]}"# } }]
    })
    .to_string();
    tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = vec![0u8; 65536];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            *seen_req_bg.lock().await = String::from_utf8_lossy(&buf[..n]).into_owned();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply_json}",
                reply_json.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });
    let prov = OpenAiProvider::new(
        IntelligenceConfig {
            base_url: format!("http://{addr}/v1"),
            ..Default::default()
        },
        Arc::new(StaticKey("sk-ann".to_string())),
    )
    .unwrap();
    let turn_res = prov
        .plan_turn(&ctx, &CancelToken::new())
        .await
        .expect("plan_turn parses annotate_screen response");
    assert!(turn_res.done);
    let captured_body = seen_req.lock().await;
    assert!(captured_body.contains("annotate_screen"));
    assert!(captured_body.contains("shell:AppsFolder"));
}

#[tokio::test]
async fn transcribe_wav_encodes_input_audio_and_validates_transcript() {
    assert!(parse_and_validate_transcript(r#"{"transcript":"  "}"#).is_err());

    let reply = serde_json::json!({
        "choices": [{ "message": { "content": r#"{"transcript":"Open Chrome and say Hello?"}"# } }]
    })
    .to_string();
    let (base_url, hits) = spawn_http_mock(vec![(200, reply)]).await;
    let cfg = IntelligenceConfig {
        base_url,
        ..Default::default()
    };
    let provider = OpenAiProvider::new(cfg, Arc::new(StaticKey("sk-audio".to_string()))).unwrap();

    // Reject non-WAV payloads locally without hitting network.
    assert!(
        provider
            .transcribe_wav(b"not-wav", &CancelToken::new())
            .await
            .is_err()
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // Valid RIFF WAV reaches endpoint and parses clean transcript.
    let mut wav = Vec::from(*b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x80\x3e\x00\x00\x00\x7d\x00\x00\x02\x00\x10\x00data\x04\x00\x00\x00");
    wav.extend_from_slice(&[0u8; 4]);
    let text = provider
        .transcribe_wav(&wav, &CancelToken::new())
        .await
        .unwrap();
    assert_eq!(text, "Open Chrome and say Hello?");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
#[ignore = "requires live API key (OPENAI_API_KEY env or SEADIVE_LIVE_LLM_TEST=1)"]
async fn live_openai_provider_smoke_test() {
    if std::env::var("SEADIVE_LIVE_LLM_TEST").ok().as_deref() != Some("1") {
        return;
    }
    let key = std::env::var("OPENAI_API_KEY").expect("OPENAI_API_KEY set for live test");
    let mut cfg = IntelligenceConfig::default();
    if let Ok(base) = std::env::var("SEADIVE_BASE_URL")
        && !base.trim().is_empty()
    {
        cfg.base_url = base;
    }
    if let Ok(model) = std::env::var("SEADIVE_MODEL")
        && !model.trim().is_empty()
    {
        cfg.model = model;
    }
    let provider = OpenAiProvider::new(cfg, Arc::new(StaticKey(key))).expect("provider builds");
    let obs = DesktopObservation {
        active_window: None,
        target_window: None,
        windows: Vec::new(),
        focused_element: None,
        tree: Vec::new(),
        uia_error: None,
        capture: None,
        timestamp_ms: 1,
    };
    let ctx = build_compact_context(
        "Observe the active window without modifying anything.",
        &obs,
        &[],
        8,
        None,
    );
    let plan = provider
        .plan(&ctx, &CancelToken::new())
        .await
        .expect("live plan succeeds");
    assert!(!plan.steps.is_empty());
}

fn build_pcm16_wav_with_extra_chunk(
    sample_rate_hz: u32,
    channels: u16,
    samples: &[i16],
    extra_junk: bool,
) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let byte_rate = sample_rate_hz * u32::from(channels) * 2;
    let block_align = channels * 2;
    let junk_len: u32 = if extra_junk { 12 } else { 0 };
    let riff_size = 4 + (8 + 16) + junk_len + (8 + data_bytes);
    let mut out = Vec::with_capacity((riff_size + 8) as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate_hz.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    if extra_junk {
        out.extend_from_slice(b"JUNK");
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(b"ABCD");
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

#[test]
fn wav_pcm16_decoder_handles_mono_stereo_extra_chunks_and_errors() {
    assert!(decode_pcm16_wav_to_f32(b"not-a-wav").is_err());

    let wrong_rate = build_pcm16_wav_with_extra_chunk(44_100, 1, &[0, 1000], false);
    let err = decode_pcm16_wav_to_f32(&wrong_rate).expect_err("must reject 44.1 kHz");
    assert!(err.to_string().contains("16000"));

    let mono_wav = build_pcm16_wav_with_extra_chunk(16_000, 1, &[0, 16_384, -16_384], true);
    let decoded = decode_pcm16_wav_to_f32(&mono_wav).expect("mono 16k wav decodes");
    assert_eq!(decoded.sample_rate_hz, 16_000);
    assert_eq!(decoded.channels, 1);
    assert_eq!(decoded.samples_f32.len(), 3);
    assert!((decoded.samples_f32[0] - 0.0).abs() < 1e-6);
    assert!((decoded.samples_f32[1] - 0.5).abs() < 1e-4);
    assert!((decoded.samples_f32[2] + 0.5).abs() < 1e-4);

    // Stereo [16384, -16384] averages cleanly to 0.0 mono frame.
    let stereo_wav = build_pcm16_wav_with_extra_chunk(16_000, 2, &[16_384, -16_384], false);
    let stereo = decode_pcm16_wav_to_f32(&stereo_wav).expect("stereo 16k downmixes");
    assert_eq!(stereo.channels, 2);
    assert_eq!(stereo.samples_f32.len(), 1);
    assert!(stereo.samples_f32[0].abs() < 1e-6);
}

#[test]
fn moonshine_model_dir_validation_detects_missing_files_and_accepts_onnx_or_ort() {
    let dir = std::env::temp_dir().join(format!(
        "seadive-moonshine-check-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let missing = missing_moonshine_model_files(&dir);
    assert_eq!(missing.len(), 8);
    let err = match LocalMoonshineStt::load_cpu(&dir, 2) {
        Ok(_) => panic!("missing model files must fail cleanly"),
        Err(err) => err,
    };
    assert!(matches!(err, IntelligenceError::ProviderUnavailable { .. }));

    std::fs::write(dir.join("streaming_config.json"), vec![b'{'; 64]).unwrap();
    std::fs::write(dir.join("tokenizer.bin"), vec![0x00; 1_024]).unwrap();
    std::fs::write(dir.join("frontend.ort"), vec![0x00; 100_000]).unwrap();
    std::fs::write(dir.join("encoder.onnx"), vec![0x00; 1_000_000]).unwrap();
    std::fs::write(dir.join("adapter.ort"), vec![0x00; 100_000]).unwrap();
    std::fs::write(dir.join("cross_kv.ort"), vec![0x00; 100_000]).unwrap();
    std::fs::write(dir.join("decoder_kv.ort"), vec![0x00; 1_000_000]).unwrap();
    assert!(missing_moonshine_model_files(&dir).is_empty());

    let resolved = resolve_moonshine_model_dir(Some(dir.parent().unwrap()));
    assert!(!resolved.as_os_str().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "requires local Moonshine medium model under %LOCALAPPDATA%\\Seadive\\models"]
fn live_local_moonshine_cpu_silence_and_load_test() {
    let model_dir = resolve_moonshine_model_dir(None);
    assert!(
        missing_moonshine_model_files(&model_dir).is_empty(),
        "expected Moonshine medium files under {}",
        model_dir.display()
    );
    let stt = LocalMoonshineStt::load_cpu(&model_dir, 4).expect("Moonshine loads on CPU");
    let silent_samples = vec![0i16; 16_000];
    let silent_wav = build_pcm16_wav_with_extra_chunk(16_000, 1, &silent_samples, false);
    let transcript = stt.transcribe_wav(&silent_wav).expect("silence succeeds");
    assert!(transcript.is_empty());
}

fn verify_strict_schema_node(val: &serde_json::Value, path: &str) {
    if let Some(obj) = val.as_object() {
        if obj.get("type").and_then(|v| v.as_str()) == Some("object") {
            assert_eq!(
                obj.get("additionalProperties").and_then(|v| v.as_bool()),
                Some(false),
                "object at {path} must enforce additionalProperties: false"
            );
            let props = obj
                .get("properties")
                .and_then(|v| v.as_object())
                .expect("object must define properties");
            let req = obj
                .get("required")
                .and_then(|v| v.as_array())
                .expect("object must define required array");
            for key in props.keys() {
                assert!(
                    req.iter().any(|r| r.as_str() == Some(key.as_str())),
                    "property `{key}` at {path} missing from required list"
                );
            }
        }
        for (k, child) in obj {
            verify_strict_schema_node(child, &format!("{path}.{k}"));
        }
    } else if let Some(arr) = val.as_array() {
        for (i, item) in arr.iter().enumerate() {
            verify_strict_schema_node(item, &format!("{path}[{i}]"));
        }
    }
}

#[test]
fn strict_json_schemas_enforce_closed_objects_and_complete_required_fields() {
    use seadive_intelligence::StructuredSchemaKind;
    for kind in [
        StructuredSchemaKind::TurnPlan,
        StructuredSchemaKind::AgentPlan,
        StructuredSchemaKind::Interpretation,
        StructuredSchemaKind::RecoveryPlan,
        StructuredSchemaKind::Transcript,
    ] {
        let rf = kind.response_format_value();
        assert_eq!(rf["type"], "json_schema");
        assert_eq!(rf["json_schema"]["strict"], true);
        verify_strict_schema_node(&rf["json_schema"]["schema"], kind.schema_name());
    }
}

struct CountingKey {
    key: String,
    calls: Arc<AtomicUsize>,
}
impl CredentialSource for CountingKey {
    fn resolve_api_key(&self, _target: &str) -> Result<String, IntelligenceError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.key.clone())
    }
}

#[tokio::test]
async fn openai_provider_streams_sse_caches_api_key_and_downgrades_schema_on_400() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let captured_bodies = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
    let captured_ref = Arc::clone(&captured_bodies);

    let interp_json =
        r#"{"summary":"Notepad visible","needs_vision":false,"target_candidates":["Edit"]}"#;
    let part1 = serde_json::json!({
        "choices": [{ "delta": { "content": &interp_json[..25] } }]
    })
    .to_string();
    let part2 = serde_json::json!({
        "choices": [{ "delta": { "content": &interp_json[25..] } }]
    })
    .to_string();
    let usage_tail = serde_json::json!({ "choices": [] }).to_string();
    let sse_body =
        format!("data: {part1}\n\ndata: {part2}\n\ndata: {usage_tail}\n\ndata: [DONE]\n\n");

    tokio::spawn(async move {
        // 1st request: reject strict json_schema with 400
        if let Ok((mut s, _)) = listener.accept().await {
            let mut buf = vec![0u8; 65536];
            let n = s.read(&mut buf).await.unwrap_or(0);
            captured_ref
                .lock()
                .await
                .push(String::from_utf8_lossy(&buf[..n]).into_owned());
            let err_body = r#"{"error":{"message":"json_schema response_format unsupported"}}"#;
            let resp = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{err_body}",
                err_body.len()
            );
            let _ = s.write_all(resp.as_bytes()).await;
        }
        // 2nd & 3rd requests: return chunked SSE response
        for _ in 0..2 {
            if let Ok((mut s, _)) = listener.accept().await {
                let mut buf = vec![0u8; 65536];
                let n = s.read(&mut buf).await.unwrap_or(0);
                captured_ref
                    .lock()
                    .await
                    .push(String::from_utf8_lossy(&buf[..n]).into_owned());
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse_body}",
                    sse_body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        }
    });

    let key_calls = Arc::new(AtomicUsize::new(0));
    let cfg = IntelligenceConfig {
        base_url: format!("http://{addr}/v1"),
        model: "gemini-3.5-flash-lite".to_string(),
        timeout_ms: 2000,
        max_retries: 0,
        ..Default::default()
    };
    let provider = OpenAiProvider::new(
        cfg,
        Arc::new(CountingKey {
            key: "sk-cached-test".to_string(),
            calls: Arc::clone(&key_calls),
        }),
    )
    .expect("provider");

    let obs = DesktopObservation {
        active_window: None,
        target_window: None,
        windows: Vec::new(),
        focused_element: None,
        tree: Vec::new(),
        uia_error: None,
        capture: None,
        timestamp_ms: 1,
    };
    let ctx = build_compact_context("inspect", &obs, &[], 4, None);

    // Call 1 triggers 400 strict schema rejection -> immediate auto-fallback to json_object + SSE
    let r1 = provider
        .interpret(&ctx, &CancelToken::new())
        .await
        .expect("fallback SSE call succeeds");
    assert_eq!(r1.summary, "Notepad visible");

    // Call 2 skips strict json_schema and reuses cached API key
    let r2 = provider
        .interpret(&ctx, &CancelToken::new())
        .await
        .expect("second SSE call succeeds");
    assert_eq!(r2.summary, "Notepad visible");
    assert_eq!(
        key_calls.load(Ordering::SeqCst),
        1,
        "API key must be cached"
    );

    let bodies = captured_bodies.lock().await;
    assert_eq!(bodies.len(), 3);
    assert!(bodies[0].contains("\"json_schema\""));
    assert!(bodies[0].contains("\"reasoning_effort\":\"minimal\""));
    assert!(bodies[1].contains("\"json_object\""));
    assert!(bodies[2].contains("\"json_object\""));
}

#[tokio::test]
async fn openai_provider_recovers_truncated_sse_and_reassembles_split_utf8() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let valid_json =
        r#"{"summary":"Cafe — ready ✓","needs_vision":false,"target_candidates":["Btn"]}"#;
    let truncated_sse_chunk = serde_json::json!({
        "choices": [{ "delta": { "content": "{\"summary\":\"Trun" }, "finish_reason": "length" }]
    })
    .to_string();
    let sse_truncated_body = format!("data: {truncated_sse_chunk}\n\ndata: [DONE]\n\n");

    // Split a 3-byte UTF-8 checkmark `✓` (E2 9C 93) right across HTTP/2 / TCP writes in SSE mode!
    let full_sse_line = format!(
        "data: {}\n\ndata: [DONE]\n\n",
        serde_json::json!({
            "choices": [{ "delta": { "content": valid_json } }]
        })
    );
    let check_pos = full_sse_line.find('✓').expect("utf8 checkmark present") + 1;

    let non_stream_ok = serde_json::json!({
        "choices": [{ "message": { "content": valid_json } }]
    })
    .to_string();

    tokio::spawn(async move {
        // Call 1 attempt 1 (SSE): truncated output with finish_reason="length"
        if let Ok((mut s, _)) = listener.accept().await {
            let mut buf = vec![0u8; 65536];
            let _ = s.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse_truncated_body}",
                sse_truncated_body.len()
            );
            let _ = s.write_all(resp.as_bytes()).await;
        }
        // Call 1 transparent retry: provider automatically sends non-streaming request
        if let Ok((mut s, _)) = listener.accept().await {
            let mut buf = vec![0u8; 65536];
            let n = s.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(!req.contains("\"stream\":true"));
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{non_stream_ok}",
                non_stream_ok.len()
            );
            let _ = s.write_all(resp.as_bytes()).await;
        }
        // Call 2: SSE chunked write splitting multi-byte UTF-8 sequence across TCP writes
        if let Ok((mut s, _)) = listener.accept().await {
            let mut buf = vec![0u8; 65536];
            let _ = s.read(&mut buf).await;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                full_sse_line.len()
            );
            let bytes = full_sse_line.as_bytes();
            let _ = s.write_all(header.as_bytes()).await;
            let _ = s.write_all(&bytes[..check_pos]).await;
            let _ = s.flush().await;
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            let _ = s.write_all(&bytes[check_pos..]).await;
        }
    });

    let cfg = IntelligenceConfig {
        base_url: format!("http://{addr}/v1"),
        model: "gpt-4o-mini".to_string(),
        timeout_ms: 2000,
        max_retries: 0,
        ..Default::default()
    };
    let provider =
        OpenAiProvider::new(cfg, Arc::new(StaticKey("sk-sse-test".to_string()))).expect("provider");
    let obs = DesktopObservation {
        active_window: None,
        target_window: None,
        windows: Vec::new(),
        focused_element: None,
        tree: Vec::new(),
        uia_error: None,
        capture: None,
        timestamp_ms: 1,
    };
    let ctx = build_compact_context("inspect", &obs, &[], 4, None);

    let r1 = provider
        .interpret(&ctx, &CancelToken::new())
        .await
        .expect("truncated SSE automatically recovers via non-streaming retry");
    assert_eq!(r1.summary, "Cafe — ready ✓");

    let r2 = provider
        .interpret(&ctx, &CancelToken::new())
        .await
        .expect("split multi-byte UTF-8 SSE stream decodes cleanly");
    assert_eq!(r2.summary, "Cafe — ready ✓");
}

#[tokio::test]
async fn provider_catalog_and_model_listing_support_openai_together_google_and_anthropic_formats() {
    use seadive_intelligence::{
        POPULAR_PROVIDERS, custom_credential_target, fetch_compatible_models, find_provider_preset,
        parse_compatible_models_response, preset_for_base_url,
    };

    assert_eq!(POPULAR_PROVIDERS.len(), 10);
    assert!(find_provider_preset("gemini").is_some_and(|p| p.id == "google"));
    assert!(find_provider_preset("claude").is_some_and(|p| p.id == "anthropic"));
    assert!(find_provider_preset("ollama").is_some_and(|p| p.auth_optional));
    assert!(
        preset_for_base_url("https://generativelanguage.googleapis.com/v1beta/openai/")
            .is_some_and(|p| p.id == "google")
    );
    assert_eq!(
        custom_credential_target("My Local LM Studio!"),
        "Seadive/Custom/my-local-lm-studio/api_key"
    );

    // 1. Standard OpenAI list + non-chat filtering + OpenRouter modalities.
    let openai_json = serde_json::json!({
        "object": "list",
        "data": [
            { "id": "gpt-4o", "owned_by": "openai", "context_length": 128000, "architecture": { "input_modalities": ["text", "image"], "output_modalities": ["text"] } },
            { "id": "text-embedding-3-small", "owned_by": "openai" },
            { "id": "whisper-1", "owned_by": "openai" },
            { "id": "dall-e-3", "owned_by": "openai" },
            { "id": "inactive-model", "active": false },
            { "id": "image-only-model", "architecture": { "input_modalities": ["text"], "output_modalities": ["image"] } }
        ]
    })
    .to_string();
    let parsed_openai = parse_compatible_models_response("https://api.openai.com/v1", &openai_json)
        .expect("standard OpenAI list parses");
    assert_eq!(parsed_openai.len(), 1);
    assert_eq!(parsed_openai[0].id, "gpt-4o");
    assert_eq!(parsed_openai[0].supports_vision, Some(true));
    assert_eq!(parsed_openai[0].context_length, Some(128_000));

    // 2. Together AI bare top-level JSON array + non-chat type filtering.
    let together_json = serde_json::json!([
        { "id": "meta-llama/Llama-3.3-70B-Instruct-Turbo", "type": "chat", "context_length": 131072 },
        { "id": "black-forest-labs/FLUX.1-schnell", "type": "image" },
        { "id": "BAAI/bge-large-en-v1.5", "type": "embedding" }
    ])
    .to_string();
    let parsed_together =
        parse_compatible_models_response("https://api.together.xyz/v1", &together_json)
            .expect("Together bare array parses");
    assert_eq!(parsed_together.len(), 1);
    assert_eq!(
        parsed_together[0].id,
        "meta-llama/Llama-3.3-70B-Instruct-Turbo"
    );

    // 3. Google Gemini `models/` prefix normalization.
    let google_json = serde_json::json!({
        "object": "list",
        "data": [
            { "id": "models/gemini-2.5-flash", "owned_by": "google" },
            { "id": "models/text-embedding-004", "owned_by": "google" }
        ]
    })
    .to_string();
    let parsed_google = parse_compatible_models_response(
        "https://generativelanguage.googleapis.com/v1beta/openai",
        &google_json,
    )
    .expect("Google list parses");
    assert_eq!(parsed_google.len(), 1);
    assert_eq!(parsed_google[0].id, "gemini-2.5-flash");

    // 4. Live loopback HTTP fetch without API key (local Ollama / LM Studio style).
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let req_capture = Arc::new(tokio::sync::Mutex::new(String::new()));
    let req_capture_bg = Arc::clone(&req_capture);
    let local_models = serde_json::json!({
        "object": "list",
        "data": [
            { "id": "qwen2.5:7b", "owned_by": "library" },
            { "id": "nomic-embed-text:latest", "owned_by": "library" }
        ]
    })
    .to_string();
    tokio::spawn(async move {
        if let Ok((mut s, _)) = listener.accept().await {
            let mut buf = vec![0u8; 8192];
            let n = s.read(&mut buf).await.unwrap_or(0);
            *req_capture_bg.lock().await = String::from_utf8_lossy(&buf[..n]).into_owned();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{local_models}",
                local_models.len()
            );
            let _ = s.write_all(resp.as_bytes()).await;
        }
    });
    let fetched = fetch_compatible_models(
        &format!("http://{addr}/v1"),
        None,
        std::time::Duration::from_secs(2),
        &CancelToken::new(),
    )
    .await
    .expect("local /models fetch succeeds without API key");
    assert_eq!(fetched.len(), 1);
    assert_eq!(fetched[0].id, "qwen2.5:7b");
    let raw_req = req_capture.lock().await;
    assert!(raw_req.starts_with("GET /v1/models "));
    assert!(
        !raw_req.to_ascii_lowercase().contains("authorization:"),
        "optional auth without key must not send Authorization header"
    );
}

#[tokio::test]
async fn openai_provider_allows_no_key_on_loopback_downgrades_json_object_and_strips_think() {
    struct MissingKey;
    impl CredentialSource for MissingKey {
        fn resolve_api_key(&self, target: &str) -> Result<String, IntelligenceError> {
            Err(IntelligenceError::ProviderUnavailable {
                detail: format!("missing {target}"),
            })
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let seen = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
    let seen_bg = Arc::clone(&seen);

    tokio::spawn(async move {
        // 1st: reject json_schema
        // 2nd: reject json_object
        // 3rd: succeed with <think>...</think> prefix when response_format is omitted
        for step in 0..3 {
            if let Ok((mut s, _)) = listener.accept().await {
                let mut buf = vec![0u8; 65536];
                let n = s.read(&mut buf).await.unwrap_or(0);
                seen_bg
                    .lock()
                    .await
                    .push(String::from_utf8_lossy(&buf[..n]).into_owned());
                let (status, body) = match step {
                    0 => (
                        400,
                        r#"{"error":{"message":"json_schema unsupported"}}"#.to_string(),
                    ),
                    1 => (
                        400,
                        r#"{"error":{"message":"response_format json_object is not supported"}}"#
                            .to_string(),
                    ),
                    _ => (
                        200,
                        serde_json::json!({
                            "choices": [{
                                "message": {
                                    "content": "<think>checking window</think>\n{\"summary\":\"Local ok\",\"needs_vision\":false,\"target_candidates\":[]}"
                                }
                            }]
                        })
                        .to_string(),
                    ),
                };
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        }
    });

    let cfg = IntelligenceConfig {
        base_url: format!("http://{addr}/v1"),
        model: "qwen3:8b".to_string(),
        auth_optional: true,
        timeout_ms: 2000,
        max_retries: 0,
        ..Default::default()
    };
    let provider = OpenAiProvider::new(cfg, Arc::new(MissingKey)).expect("provider");
    let obs = DesktopObservation {
        active_window: None,
        target_window: None,
        windows: Vec::new(),
        focused_element: None,
        tree: Vec::new(),
        uia_error: None,
        capture: None,
        timestamp_ms: 1,
    };
    let ctx = build_compact_context("inspect", &obs, &[], 4, None);
    let interp = provider
        .interpret(&ctx, &CancelToken::new())
        .await
        .expect("provider degrades past json_schema and json_object and strips <think>");
    assert_eq!(interp.summary, "Local ok");

    let reqs = seen.lock().await;
    assert_eq!(reqs.len(), 3);
    assert!(!reqs[0].to_ascii_lowercase().contains("authorization:"));
    assert!(reqs[0].contains("\"json_schema\""));
    assert!(reqs[1].contains("\"json_object\""));
    assert!(!reqs[2].contains("response_format"));
}

#[tokio::test]
async fn openai_provider_fails_over_across_ordered_keys_on_quota_and_remembers_winner() {
    struct MultiKeys;
    impl CredentialSource for MultiKeys {
        fn resolve_api_key(&self, _target: &str) -> Result<String, IntelligenceError> {
            Ok("sk-exhausted-1".to_string())
        }
        fn resolve_api_keys(&self, _target: &str) -> Result<Vec<String>, IntelligenceError> {
            Ok(vec![
                "sk-exhausted-1".to_string(),
                "sk-healthy-2".to_string(),
            ])
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let auth_headers = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
    let auth_bg = Arc::clone(&auth_headers);

    tokio::spawn(async move {
        for _ in 0..3 {
            if let Ok((mut s, _)) = listener.accept().await {
                let mut buf = vec![0u8; 65536];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let auth = req
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
                    .unwrap_or("")
                    .to_string();
                let is_first = auth.contains("sk-exhausted-1");
                auth_bg.lock().await.push(auth);
                let (status, body) = if is_first {
                    (
                        429,
                        r#"{"error":{"message":"insufficient_quota"}}"#.to_string(),
                    )
                } else {
                    (
                        200,
                        serde_json::json!({
                            "choices": [{
                                "message": {
                                    "content": "{\"summary\":\"Key 2 ok\",\"needs_vision\":false,\"target_candidates\":[]}"
                                }
                            }]
                        })
                        .to_string(),
                    )
                };
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        }
    });

    let cfg = IntelligenceConfig {
        base_url: format!("http://{addr}/v1"),
        model: "gpt-4o-mini".to_string(),
        timeout_ms: 2000,
        max_retries: 0,
        ..Default::default()
    };
    let provider = OpenAiProvider::new(cfg, Arc::new(MultiKeys)).expect("provider");
    let obs = DesktopObservation {
        active_window: None,
        target_window: None,
        windows: Vec::new(),
        focused_element: None,
        tree: Vec::new(),
        uia_error: None,
        capture: None,
        timestamp_ms: 1,
    };
    let ctx = build_compact_context("inspect", &obs, &[], 4, None);

    // Call 1 tries key 1 (429), immediately fails over to key 2 (200).
    let first = provider
        .interpret(&ctx, &CancelToken::new())
        .await
        .expect("should fail over to key 2");
    assert_eq!(first.summary, "Key 2 ok");

    // Call 2 should start directly on remembered working key 2.
    let second = provider
        .interpret(&ctx, &CancelToken::new())
        .await
        .expect("should reuse winning key 2");
    assert_eq!(second.summary, "Key 2 ok");

    let seen = auth_headers.lock().await;
    assert_eq!(seen.len(), 3);
    assert!(seen[0].contains("sk-exhausted-1"));
    assert!(seen[1].contains("sk-healthy-2"));
    assert!(seen[2].contains("sk-healthy-2"));
}

#[test]
fn downscales_large_frames_preserving_aspect_and_leaves_compact_frames_untouched() {
    let small = CapturedFrame {
        width: 800,
        height: 600,
        bgra_pixels: vec![0xFF; CapturedFrame::expected_len(800, 600)],
    };
    let (same, sx, sy) = downscale_frame_for_vlm(&small, 1568);
    assert_eq!(same.width, 800);
    assert_eq!(same.height, 600);
    assert!((sx - 1.0).abs() < f64::EPSILON);
    assert!((sy - 1.0).abs() < f64::EPSILON);

    let big_w = 3840u32;
    let big_h = 2160u32;
    let mut big_bgra = vec![0xEA; CapturedFrame::expected_len(big_w, big_h)];
    for px in big_bgra.chunks_exact_mut(4) {
        px[3] = 0xFF;
    }
    let big = CapturedFrame {
        width: big_w,
        height: big_h,
        bgra_pixels: big_bgra,
    };
    let (scaled, scale_x, scale_y) = downscale_frame_for_vlm(&big, 1568);
    assert_eq!(scaled.width, 1568);
    assert!(scaled.height <= 900 && scaled.height >= 870);
    assert!(scale_x > 2.4 && scale_y > 2.4);
}

#[test]
fn benchmark_vlm_downscale_and_png_encoding_realistic_ui() {
    use std::time::Instant;

    // 1. Verify fixed-point LUT downscaling matches exact integer box averaging on an odd ratio.
    let ref_w = 19usize;
    let ref_h = 13usize;
    let mut ref_bgra = Vec::with_capacity(ref_w * ref_h * 4);
    for y in 0..ref_h {
        for x in 0..ref_w {
            ref_bgra.push(((x * 17 + y * 31) & 0xFF) as u8);
            ref_bgra.push(((x * 29 + y * 11) & 0xFF) as u8);
            ref_bgra.push(((x * 7 + y * 53) & 0xFF) as u8);
            ref_bgra.push(0xFF);
        }
    }
    let ref_frame = CapturedFrame {
        width: ref_w as u32,
        height: ref_h as u32,
        bgra_pixels: ref_bgra,
    };
    let (ref_scaled, _, _) = downscale_frame_for_vlm(&ref_frame, 7);
    assert_eq!(ref_scaled.width, 7);
    assert_eq!(ref_scaled.height, 5);
    for dy in 0..5usize {
        let sy0 = (dy * ref_h) / 5;
        let sy1 = ((dy + 1) * ref_h).div_ceil(5).max(sy0 + 1).min(ref_h);
        for dx in 0..7usize {
            let sx0 = (dx * ref_w) / 7;
            let sx1 = ((dx + 1) * ref_w).div_ceil(7).max(sx0 + 1).min(ref_w);
            let mut sums = [0u64; 4];
            let mut cnt = 0u64;
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let p = (sy * ref_w + sx) * 4;
                    for c in 0..4 {
                        sums[c] += u64::from(ref_frame.bgra_pixels[p + c]);
                    }
                    cnt += 1;
                }
            }
            let out_p = (dy * 7 + dx) * 4;
            for c in 0..4 {
                assert_eq!(ref_scaled.bgra_pixels[out_p + c], (sums[c] / cnt) as u8);
            }
        }
    }

    // 2. Benchmark 1920x1200 UI downscale + streaming lossless PNG encoding & verify valid RGB output.
    let w = 1920usize;
    let h = 1200usize;
    let mut bgra = vec![0xFFu8; w * h * 4];
    for y in 0..h {
        let row = &mut bgra[y * w * 4..(y + 1) * w * 4];
        for (x, px) in row.chunks_exact_mut(4).enumerate() {
            if y < 64 {
                px[0] = 48;
                px[1] = 42;
                px[2] = 38;
            } else if x < 240 {
                px[0] = if (y / 32) % 2 == 0 { 242 } else { 232 };
                px[1] = 242;
                px[2] = 245;
            } else if y % 48 > 14 && y % 48 < 30 && x % 120 > 12 && x % 120 < 96 {
                px[0] = ((x + y) & 0x1F) as u8;
                px[1] = 80;
                px[2] = 200;
            } else {
                px[0] = 250;
                px[1] = 250;
                px[2] = 250;
            }
            px[3] = 0xFF;
        }
    }
    let raw = CapturedFrame {
        width: w as u32,
        height: h as u32,
        bgra_pixels: bgra,
    };

    let t_down = Instant::now();
    let (scaled, _, _) = downscale_frame_for_vlm(&raw, 1568);
    let down_ms = t_down.elapsed().as_secs_f64() * 1000.0;

    let t_enc = Instant::now();
    let url = encode_frame_png_data_url(&scaled).expect("encode_frame_png_data_url succeeds");
    let png_ms = t_enc.elapsed().as_secs_f64() * 1000.0;
    assert!(url.starts_with("data:image/png;base64,"));
    assert!(url.len() < 220 * 1024);
    eprintln!(
        "vlm_pipeline fast: downscale_1920x1200={down_ms:.2}ms png_b64={png_ms:.2}ms url_kb={:.1}",
        url.len() as f64 / 1024.0
    );

    // 3. Verify compact JSON omits empty default fields while round-tripping losslessly.
    let el = seadive_intelligence::CompactElement {
        id: None,
        name: "Submit".to_string(),
        automation_id: String::new(),
        control_type: 50000,
        control_type_name: "Button".to_string(),
        rect: seadive_core::Rect {
            left: 1,
            top: 2,
            right: 50,
            bottom: 30,
        },
        is_enabled: true,
        has_focus: false,
        ..Default::default()
    };
    let el_json = serde_json::to_string(&el).unwrap();
    assert!(!el_json.contains("automation_id"));
    assert!(!el_json.contains("is_enabled"));
    assert!(!el_json.contains("has_focus"));
    let restored: seadive_intelligence::CompactElement = serde_json::from_str(&el_json).unwrap();
    assert_eq!(restored, el);
}

#[test]
fn strip_think_block_handles_mixed_case_unicode_and_element_scoring_scales() {
    let raw = "<THINK>Reasoning with 日本語 & café — ignore me</ThInK>\n{\"done\":true,\"summary\":\"完成 ✅\",\"steps\":[]}";
    let parsed =
        parse_and_validate_turn_plan(raw).expect("mixed-case unicode think block stripped");
    assert!(parsed.done);
    assert_eq!(parsed.summary, "完成 ✅");
    assert!(parsed.steps.is_empty());

    // Long (>128 chars) labels test stack->heap fallback cleanly while keeping interactive base bias.
    let long_a = "Save ".repeat(40);
    let long_b = "Save ".repeat(38) + "Document";
    let score = score_element_relevance("Click the Save Document button", &[long_a], &long_b, true);
    assert!(score >= 60);
    assert_eq!(score_element_relevance("click", &[], "   ", true), 10);
}

#[test]
fn turn_plan_display_text_parses_normalizes_and_appears_in_strict_schema() {
    use seadive_intelligence::StructuredSchemaKind;

    let with_text = parse_and_validate_turn_plan(
        r#"{"done":false,"summary":"Launching browser","display_text":"  Opening\nChrome   now!  ","needs_vision":false,"steps":[{"action":"wait","duration_ms":100}]}"#,
    );
    let err_or_ok = with_text.expect("turn plan with display_text must parse");
    assert_eq!(
        err_or_ok.display_text.as_deref(),
        Some("Opening Chrome now!")
    );

    let omitted = parse_and_validate_turn_plan(r#"{"done":true,"summary":"Done","steps":[]}"#)
        .expect("omitted display_text defaults to None");
    assert_eq!(omitted.display_text, None);

    let blank = parse_and_validate_turn_plan(
        r#"{"done":true,"summary":"Done","display_text":"   \n\t ","steps":[]}"#,
    )
    .expect("blank display_text normalizes to None");
    assert_eq!(blank.display_text, None);

    let null_val = parse_and_validate_turn_plan(
        r#"{"done":true,"summary":"Done","display_text":null,"steps":[]}"#,
    )
    .expect("null display_text normalizes to None");
    assert_eq!(null_val.display_text, None);

    let long_utf8 = "café ".repeat(60);
    let long_json = serde_json::json!({
        "done": true,
        "summary": "Finished",
        "display_text": long_utf8,
        "steps": []
    })
    .to_string();
    let long_plan = parse_and_validate_turn_plan(&long_json)
        .expect("overly long display_text truncates cleanly without rejecting turn plan");
    let clamped = long_plan.display_text.as_deref().expect("present");
    assert!(clamped.chars().count() <= 200);
    assert!(clamped.ends_with("..."));

    let schema = StructuredSchemaKind::TurnPlan.response_format_value();
    let required = schema["json_schema"]["schema"]["required"]
        .as_array()
        .expect("required array");
    assert!(required.iter().any(|v| v == "display_text"));
    assert!(schema["json_schema"]["schema"]["properties"]["display_text"].is_object());
}

#[test]
fn provider_and_model_specific_thinking_modes_map_accurately() {
    use seadive_core::ThinkingMode::*;
    use seadive_intelligence::{apply_thinking_params, supported_thinking_modes};

    let check = |url: &str, model: &str, mode: seadive_core::ThinkingMode, json_mode: bool| {
        let mut map = serde_json::Map::new();
        let added = apply_thinking_params(&mut map, url, model, mode, json_mode);
        (added, serde_json::Value::Object(map))
    };

    // 1. OpenAI
    assert_eq!(
        supported_thinking_modes("https://api.openai.com/v1", "gpt-4o"),
        &[Auto]
    );
    let (_, b) = check("https://api.openai.com/v1", "gpt-5", High, true);
    assert_eq!(b["reasoning_effort"], "high");

    // 2. Google Gemini (Gemini 3 cannot disable thinking)
    assert!(
        !supported_thinking_modes(
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "gemini-3-flash-preview"
        )
        .contains(&Off)
    );
    let (added, _) = check(
        "https://generativelanguage.googleapis.com/v1beta/openai",
        "gemini-3-flash-preview",
        Off,
        true,
    );
    assert!(!added);

    // 3. Anthropic Claude (adaptive + output_config for 4.6/5+, budget_tokens for 3.7/4.5)
    let (_, b) = check(
        "https://api.anthropic.com/v1",
        "claude-sonnet-5-5",
        High,
        true,
    );
    assert_eq!(b["thinking"]["type"], "adaptive");
    assert_eq!(b["output_config"]["effort"], "high");
    let (_, b) = check(
        "https://api.anthropic.com/v1",
        "claude-3-7-sonnet-20250219",
        Medium,
        true,
    );
    assert_eq!(b["thinking"]["type"], "enabled");
    assert_eq!(b["thinking"]["budget_tokens"], 4096);

    // 4. OpenRouter
    let (_, b) = check("https://openrouter.ai/api/v1", "openai/o3", Off, true);
    assert_eq!(b["reasoning"]["enabled"], false);
    let (_, b) = check("https://openrouter.ai/api/v1", "openai/o3", High, true);
    assert_eq!(b["reasoning"]["effort"], "high");

    // 5. Groq (parsed reasoning_format when JSON mode active)
    let (_, b) = check(
        "https://api.groq.com/openai/v1",
        "qwen/qwen3-32b",
        Medium,
        true,
    );
    assert_eq!(b["reasoning_effort"], "medium");
    assert_eq!(b["reasoning_format"], "parsed");

    // 6. DeepSeek
    let (_, b) = check("https://api.deepseek.com/v1", "deepseek-chat", High, true);
    assert_eq!(b["thinking"]["type"], "enabled");
    assert_eq!(b["reasoning_effort"], "high");

    // 7. Mistral
    let (_, b) = check(
        "https://api.mistral.ai/v1",
        "mistral-large-latest",
        Low,
        true,
    );
    assert_eq!(b["reasoning_effort"], "low");

    // 8. xAI
    let (_, b) = check("https://api.x.ai/v1", "grok-4.7", XHigh, true);
    assert_eq!(b["reasoning_effort"], "xhigh");

    // 9. Together AI
    let (_, b) = check("https://api.together.xyz/v1", "Qwen/Qwen3-235B", Off, true);
    assert_eq!(b["reasoning"]["enabled"], false);

    // 10. Ollama (Local)
    let (_, b) = check("http://localhost:11434/v1", "qwen3:8b", Off, true);
    assert_eq!(b["reasoning_effort"], "none");
}

#[test]
fn parser_accepts_dumb_model_shorthands_and_extra_turn_commentary() {
    let raw = r##"{
        "thought": "Need to click and copy",
        "done": false,
        "summary": "Click and copy",
        "steps": [
            {"action": "left_click", "x": 120, "y": 240},
            {"action": "click", "target": {"x": 300, "y": 400}},
            {"action": "hotkey", "keys": "ctrl+c"},
            {"action": "dom_click", "endpoint_port": 9222, "selector": "#save"},
            {"action": "click", "element_id": 7}
        ]
    }"##;
    let plan = parse_and_validate_turn_plan(raw).expect("shorthand turn plan must parse");
    assert_eq!(plan.steps.len(), 5);
    assert!(matches!(
        &plan.steps[0].action,
        ActionKind::Click {
            target: seadive_core::ActionTarget::ScreenPoint(p),
            ..
        } if p.x == 120 && p.y == 240
    ));
    assert!(matches!(
        &plan.steps[1].action,
        ActionKind::Click {
            target: seadive_core::ActionTarget::ScreenPoint(p),
            ..
        } if p.x == 300 && p.y == 400
    ));
    assert!(matches!(
        &plan.steps[2].action,
        ActionKind::PressKey { keys } if keys == &["ctrl", "c"]
    ));
    assert!(matches!(
        &plan.steps[3].action,
        ActionKind::BrowserClick { selector, .. } if selector == "#save"
    ));
    assert!(matches!(
        &plan.steps[4].action,
        ActionKind::Click {
            target: seadive_core::ActionTarget::ElementId(7),
            ..
        }
    ));

    // Unified ID assignment continues cleanly past existing SoM mark IDs.
    let mut ctx = build_compact_context(
        "click save",
        &DesktopObservation {
            active_window: None,
            target_window: None,
            windows: Vec::new(),
            focused_element: None,
            tree: Vec::new(),
            uia_error: None,
            capture: None,
            timestamp_ms: 0,
        },
        &[],
        4,
        None,
    );
    ctx.som_marks.push(seadive_intelligence::CompactSomMark {
        id: 5,
        source: "icon".to_string(),
        label: "Icon".to_string(),
        rect: seadive_core::Rect {
            left: 1,
            top: 1,
            right: 20,
            bottom: 20,
        },
        center: seadive_core::ScreenPoint { x: 10, y: 10 },
    });
    ctx.elements.push(seadive_intelligence::CompactElement {
        id: None,
        name: "Save".to_string(),
        automation_id: "save".to_string(),
        control_type: 50000,
        control_type_name: "Button".to_string(),
        rect: seadive_core::Rect {
            left: 10,
            top: 10,
            right: 50,
            bottom: 30,
        },
        is_enabled: true,
        has_focus: false,
        ..Default::default()
    });
    ctx.browser = Some(CompactBrowserContext {
        port: 9222,
        target_id: "tab-1".to_string(),
        title: "Test".to_string(),
        url: "https://example.com".to_string(),
        page_state: None,
        elements: vec![CompactBrowserElement {
            id: None,
            selector: "#go".to_string(),
            tag: "button".to_string(),
            role: "button".to_string(),
            label: "Go".to_string(),
            text: "Go".to_string(),
            input_type: String::new(),
        }],
    });
    seadive_intelligence::assign_unified_element_ids(&mut ctx);
    assert_eq!(ctx.elements[0].id, Some(6));
    assert_eq!(ctx.browser.as_ref().unwrap().elements[0].id, Some(7));
}

#[test]
fn parses_and_validates_local_assertion_verification_specs() {
    let ok_json = r##"{
        "done": false,
        "summary": "Click search and verify DOM updated",
        "display_text": "Searching",
        "question": null,
        "needs_vision": false,
        "blocked": false,
        "steps": [
            {
                "id": 1,
                "action": { "action": "browser_click", "endpoint_port": 9222, "target_id": null, "selector": "#go" },
                "timeout_ms": 2000,
                "verification": { "type": "assert_dom_change", "endpoint_port": 9222, "target_id": null }
            },
            {
                "id": 2,
                "action": { "action": "press_key", "keys": ["enter"] },
                "timeout_ms": 2000,
                "verification": { "type": "assert_screen_change", "rect": { "left": 0, "top": 0, "right": 100, "bottom": 100 }, "min_change_ratio_bps": 10 }
            },
            {
                "id": 3,
                "action": { "action": "press_key", "keys": ["tab"] },
                "timeout_ms": 1500,
                "verification": { "type": "assert_focus_changed" }
            }
        ]
    }"##;
    let parsed = parse_and_validate_turn_plan(ok_json).expect("valid assertions parse");
    assert_eq!(parsed.steps.len(), 3);
    assert!(parsed.steps[0].verification.needs_baseline());
    assert!(parsed.steps[1].verification.needs_baseline());
    assert!(parsed.steps[2].verification.needs_baseline());

    let bad_port = r#"{
        "done": false,
        "summary": "Invalid port",
        "steps": [
            {
                "id": 1,
                "action": { "action": "press_key", "keys": ["enter"] },
                "timeout_ms": 1000,
                "verification": { "type": "assert_dom_change", "endpoint_port": 0 }
            }
        ]
    }"#;
    assert!(parse_and_validate_turn_plan(bad_port).is_err());

    let bad_bps = r#"{
        "done": false,
        "summary": "Invalid bps",
        "steps": [
            {
                "id": 1,
                "action": { "action": "press_key", "keys": ["enter"] },
                "timeout_ms": 1000,
                "verification": { "type": "assert_screen_change", "min_change_ratio_bps": 20000 }
            }
        ]
    }"#;
    assert!(parse_and_validate_turn_plan(bad_bps).is_err());
}

#[test]
fn parses_and_validates_look_at_region_action() {
    let ok_json = r#"{
        "done": false,
        "summary": "Zoom into toolbar icon",
        "steps": [
            {
                "id": 1,
                "action": { "action": "look_at_region", "rect": { "left": 20, "top": 40, "right": 140, "bottom": 120 } },
                "timeout_ms": 2000,
                "verification": { "type": "none" }
            }
        ]
    }"#;
    let plan = parse_and_validate_turn_plan(ok_json).expect("look_at_region parses");
    assert_eq!(
        plan.steps[0].action.permission_class(),
        seadive_core::PermissionClass::Read
    );
    assert!(plan.steps[0].action.is_safe_to_retry());

    let bad_tiny = r#"{
        "done": false,
        "summary": "Too small",
        "steps": [
            {
                "id": 1,
                "action": { "action": "look_at_region", "rect": { "left": 10, "top": 10, "right": 14, "bottom": 14 } },
                "timeout_ms": 2000,
                "verification": { "type": "none" }
            }
        ]
    }"#;
    assert!(parse_and_validate_turn_plan(bad_tiny).is_err());
}

#[test]
fn element_anchor_emits_diffs_keeps_stable_ids_and_reanchors_periodically_and_on_error() {
    use seadive_core::{Rect, WindowId};
    use seadive_intelligence::{CompactElement, ElementAnchorState};
    use seadive_perception::DesktopObservation;

    let make_ctx = |win_id: u64, url: &str, names: &[&str]| {
        let obs = DesktopObservation {
            active_window: Some(seadive_core::WindowInfo {
                id: WindowId(win_id as isize),
                title: "App".to_string(),
                class_name: "C".to_string(),
                pid: 1,
                process_name: Some("app.exe".to_string()),
                rect: Rect {
                    left: 0,
                    top: 0,
                    right: 800,
                    bottom: 600,
                },
                client_rect: Rect {
                    left: 0,
                    top: 0,
                    right: 800,
                    bottom: 600,
                },
                dpi: 96,
                is_visible: true,
                is_minimized: false,
                is_foreground: true,
            }),
            target_window: None,
            windows: Vec::new(),
            focused_element: None,
            tree: Vec::new(),
            uia_error: None,
            capture: None,
            timestamp_ms: 1,
        };
        let mut ctx = build_compact_context("test", &obs, &[], 32, None);
        ctx.elements = names
            .iter()
            .enumerate()
            .map(|(i, n)| CompactElement {
                id: None,
                name: (*n).to_string(),
                automation_id: format!("id-{n}"),
                control_type: 50000,
                control_type_name: "Button".to_string(),
                rect: Rect {
                    left: 10,
                    top: (i as i32) * 30,
                    right: 120,
                    bottom: (i as i32) * 30 + 24,
                },
                is_enabled: true,
                has_focus: false,
                ..Default::default()
            })
            .collect();
        ctx.browser = Some(CompactBrowserContext {
            port: 9222,
            target_id: "tab-1".to_string(),
            title: "Page".to_string(),
            url: url.to_string(),
            page_state: None,
            elements: Vec::new(),
        });
        ctx
    };

    let mut anchor = ElementAnchorState::new();
    let base_names = ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"];

    // Turn 1: always full snapshot.
    let mut c1 = make_ctx(1, "https://example.com/1", &base_names);
    let w1 = anchor.assign_ids_and_build_wire_context(&mut c1, true);
    assert!(!w1.is_diff);
    assert_eq!(w1.elements.len(), 10);
    let id_a = c1.elements[0].id.unwrap();
    let id_j = c1.elements[9].id.unwrap();

    // Turn 2: 1 added + 1 removed out of 10 (20% < 30%) -> diff mode, existing IDs unchanged!
    let mut names_t2 = vec!["A", "B", "C", "D", "E", "F", "G", "H", "I", "K"];
    let mut c2 = make_ctx(1, "https://example.com/1", &names_t2);
    let w2 = anchor.assign_ids_and_build_wire_context(&mut c2, true);
    assert!(w2.is_diff, "expected compact diff on <30% delta");
    assert_eq!(c2.elements[0].id, Some(id_a), "element A keeps stable ID");
    assert_eq!(w2.elements.len(), 1);
    assert_eq!(w2.elements[0].name, "K");
    assert_eq!(w2.removed_element_ids, vec![id_j]);
    // Full ctx still keeps all 10 elements for ID resolution!
    assert_eq!(c2.elements.len(), 10);

    // Turns 3, 4, 5: diffs until periodic anchor refresh (interval = 4).
    for _ in 0..3 {
        let mut cx = make_ctx(1, "https://example.com/1", &names_t2);
        let wx = anchor.assign_ids_and_build_wire_context(&mut cx, true);
        assert!(wx.is_diff);
        assert!(wx.elements.is_empty());
    }
    let mut c_reanchor = make_ctx(1, "https://example.com/1", &names_t2);
    let w_reanchor = anchor.assign_ids_and_build_wire_context(&mut c_reanchor, true);
    assert!(
        !w_reanchor.is_diff,
        "periodic re-anchor must send full snapshot"
    );
    assert_eq!(w_reanchor.elements.len(), 10);

    // Error forces full snapshot immediately.
    let mut c_err = make_ctx(1, "https://example.com/1", &names_t2);
    let w_err = anchor.assign_ids_and_build_wire_context(&mut c_err, false);
    assert!(!w_err.is_diff, "failure must force full snapshot");

    // URL switch forces full snapshot and resets scope IDs.
    names_t2.push("L");
    let mut c_url = make_ctx(1, "https://example.com/2", &names_t2);
    let w_url = anchor.assign_ids_and_build_wire_context(&mut c_url, true);
    assert!(!w_url.is_diff, "URL switch must force full snapshot");
    assert_eq!(w_url.elements.len(), 11);

    // Window switch forces full snapshot.
    let mut c_win = make_ctx(2, "https://example.com/2", &names_t2);
    let w_win = anchor.assign_ids_and_build_wire_context(&mut c_win, true);
    assert!(!w_win.is_diff, "window switch must force full snapshot");
}

#[test]
fn prefix_cache_key_targets_openai_statically_without_dynamic_tokens() {
    let mut openai_body = serde_json::Map::new();
    assert!(seadive_intelligence::apply_prefix_cache_key(
        &mut openai_body,
        "https://api.openai.com/v1",
        "turn_plan"
    ));
    assert_eq!(
        openai_body.get("prompt_cache_key"),
        Some(&serde_json::json!("seadive-turn_plan-v1"))
    );

    let mut ollama_body = serde_json::Map::new();
    assert!(!seadive_intelligence::apply_prefix_cache_key(
        &mut ollama_body,
        "http://127.0.0.1:11434/v1",
        "turn_plan"
    ));
    assert!(ollama_body.is_empty());
}

#[test]
fn compact_prompt_context_shrinks_payload_deduplicates_som_and_keeps_full_elements() {
    use seadive_core::{Rect, ScreenPoint, UiElementInfo, UiTreeNode, WindowId, WindowInfo};
    use seadive_intelligence::{
        CompactSomMark, ElementAnchorState, build_compact_context, format_compact_prompt_context,
    };
    use seadive_perception::DesktopObservation;

    let mut tree = Vec::new();
    for i in 0..40 {
        tree.push(UiTreeNode {
            depth: 1,
            element: UiElementInfo {
                runtime_id: vec![i],
                name: format!("Control Button {i}"),
                automation_id: format!("btn_{i}"),
                class_name: "Button".to_string(),
                control_type: 50000,
                control_type_name: "Button".to_string(),
                bounding_rect: Rect {
                    left: 10 + i * 20,
                    top: 50,
                    right: 28 + i * 20,
                    bottom: 80,
                },
                is_enabled: true,
                is_offscreen: false,
                has_keyboard_focus: i == 0,
                pid: 100,
                ..Default::default()
            },
        });
    }
    let obs = DesktopObservation {
        active_window: Some(WindowInfo {
            id: WindowId(0x1234),
            pid: 100,
            process_name: Some("app.exe".to_string()),
            title: "Main Window".to_string(),
            class_name: "WinClass".to_string(),
            rect: Rect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            client_rect: Rect::default(),
            dpi: 96,
            is_visible: true,
            is_minimized: false,
            is_foreground: true,
        }),
        target_window: None,
        windows: Vec::new(),
        focused_element: None,
        tree,
        uia_error: None,
        capture: None,
        timestamp_ms: 0,
    };
    let mut ctx = build_compact_context("Click Control Button 5", &obs, &[], 40, None)
        .with_som_marks(vec![CompactSomMark {
            id: 1,
            source: "ocr".to_string(),
            label: "Control Button 0".to_string(),
            rect: Rect {
                left: 10,
                top: 50,
                right: 28,
                bottom: 80,
            },
            center: ScreenPoint { x: 19, y: 65 },
        }]);

    let mut anchor = ElementAnchorState::new();
    anchor.assign_persistent_ids(&mut ctx);
    assert!(!ctx.is_diff);
    let first_id = ctx.elements[0].id;
    anchor.assign_persistent_ids(&mut ctx);
    assert!(!ctx.is_diff);
    assert_eq!(
        ctx.elements.len(),
        40,
        "stateless turn must retain all elements"
    );
    assert_eq!(
        ctx.elements[0].id, first_id,
        "IDs remain stable across turns"
    );

    let json_bytes = serde_json::to_vec(&ctx).expect("serialize json").len();
    let compact = format_compact_prompt_context("plan_turn", &ctx);
    assert!(
        compact.len() * 2 < json_bytes,
        "compact format ({} B) should be <50% of verbose JSON ({json_bytes} B)",
        compact.len()
    );
    assert!(compact.contains("Control Button 5"));
    assert!(
        !compact.contains("SOM (id src label"),
        "duplicate overlapping SoM mark should be omitted"
    );
}

#[test]
fn streaming_steps_scanner_emits_first_step_before_turn_closes() {
    let mut scanner = seadive_intelligence::StreamingStepsScanner::new();
    assert!(
        scanner
            .push_delta(r#"{"steps":[{"id":1,"action":{"action":"cli"#)
            .is_empty()
    );
    let first = scanner.push_delta(r#"ck","target":{"kind":"element_id","value":7}}},{"id":2,"#);
    assert_eq!(first.len(), 1);
    assert!(first[0].contains(r#""value":7"#));
    let second =
        scanner.push_delta(r#""action":{"action":"wait","duration_ms":100}}],"done":true}"#);
    assert_eq!(second.len(), 1);
    assert!(second[0].contains("duration_ms"));
    assert_eq!(scanner.emitted_count(), 2);
}

#[test]
fn terse_tuple_shorthand_and_tool_gating_work_cleanly() {
    let raw = r#"{"s":[["c",14],["t",14,"hello world",1,1],["d"]]}"#;
    let plan = parse_and_validate_turn_plan(raw).expect("terse tuple plan parses");
    assert!(plan.done);
    assert_eq!(plan.steps.len(), 5);
    assert!(matches!(
        plan.steps[0].action,
        ActionKind::Click {
            target: seadive_core::ActionTarget::ElementId(14),
            ..
        }
    ));
    assert!(matches!(plan.steps[4].action, ActionKind::PressKey { .. }));

    let full_schema = serde_json::to_vec(&seadive_intelligence::turn_plan_response_format_gated(
        seadive_intelligence::ToolGateFlags::ALL,
    ))
    .expect("full gated schema serializes");
    let slim_schema = serde_json::to_vec(&seadive_intelligence::turn_plan_response_format_gated(
        seadive_intelligence::ToolGateFlags(0),
    ))
    .expect("slim gated schema serializes");
    assert!(
        slim_schema.len() * 10 < full_schema.len() * 7,
        "slim schema ({} B) should be >30% smaller than full ({} B)",
        slim_schema.len(),
        full_schema.len()
    );
    let slim_str = String::from_utf8_lossy(&slim_schema);
    assert!(!slim_str.contains("draw_canvas"));
    assert!(!slim_str.contains("annotate_screen"));
    assert!(!slim_str.contains("browser_click"));
}

#[test]
fn compact_prompt_emits_diff_removed_and_extended_uia_states() {
    let mut ctx = seadive_intelligence::CompactContext {
        instruction: "Toggle dark mode".to_string(),
        active_window: None,
        windows: Vec::new(),
        is_diff: true,
        elements: vec![seadive_intelligence::CompactElement {
            id: Some(3),
            name: "Dark Mode".to_string(),
            control_type: 50002,
            control_type_name: "CheckBox".to_string(),
            rect: Rect {
                left: 10,
                top: 20,
                right: 120,
                bottom: 50,
            },
            is_enabled: true,
            has_focus: false,
            value: Some("enabled".to_string()),
            toggle_state: Some(1),
            is_selected: Some(true),
            expand_collapse_state: Some(0),
            help_text: "Switches theme".to_string(),
            accelerator_key: "Ctrl+D".to_string(),
            ..Default::default()
        }],
        som_marks: Vec::new(),
        sections: Vec::new(),
        browser: None,
        preprocess: None,
        removed_element_ids: vec![1, 2],
        recent_results: Vec::new(),
        screenshot: None,
        encoded_image: None,
        high_detail_vision: false,
        prior_turn_messages: Vec::new(),
        escalate_thinking: false,
    };
    let text = seadive_intelligence::format_compact_prompt_context("plan_turn", &ctx);
    assert!(text.contains("DIFF: true"));
    assert!(text.contains("REMOVED: #1,#2"));
    assert!(text.contains("val=\"enabled\""));
    assert!(text.contains("chk=on"));
    assert!(text.contains("sel"));
    assert!(text.contains("col"));
    assert!(text.contains("tip=\"Switches theme\""));
    assert!(text.contains("key=\"Ctrl+D\""));

    // Verify 50/50 relevance+landmark budget retains bottom viewport Submit button.
    let tree: Vec<UiTreeNode> = (0..100)
        .map(|i| UiTreeNode {
            depth: 1,
            element: UiElementInfo {
                runtime_id: vec![i],
                name: if i == 99 {
                    "Submit".to_string()
                } else {
                    format!("Ribbon {i}")
                },
                control_type: 50000,
                control_type_name: "Button".to_string(),
                bounding_rect: Rect {
                    left: 10,
                    top: i * 10,
                    right: 100,
                    bottom: i * 10 + 9,
                },
                is_enabled: true,
                ..Default::default()
            },
        })
        .collect();
    let obs = DesktopObservation {
        active_window: None,
        target_window: None,
        windows: Vec::new(),
        focused_element: None,
        tree,
        uia_error: None,
        capture: None,
        timestamp_ms: 0,
    };
    ctx = build_compact_context("Click somewhere", &obs, &[], 20, None);
    assert!(
        ctx.elements.iter().any(|e| e.name == "Submit"),
        "bottom Submit control must not starve behind top ribbon buttons"
    );
}

#[test]
fn gemini_native_request_preserves_prior_turns_schema_and_thinking() {
    let prior = vec!["BASELINE DOM: #1 btn #submit".to_string()];
    let schema = serde_json::json!({
        "type": "object",
        "properties": { "done": { "type": "boolean" } },
        "required": ["done"]
    });
    let body = seadive_intelligence::build_gemini_native_request_body(
        "system rules",
        &prior,
        "DIFF: true",
        None,
        false,
        "gemini-3.5-flash-lite",
        seadive_core::ThinkingMode::High,
        Some(&schema),
    );
    let contents = body["contents"].as_array().expect("contents array");
    assert_eq!(contents.len(), 2, "prior baseline turn must not be dropped");
    assert_eq!(
        contents[0]["parts"][0]["text"].as_str(),
        Some("BASELINE DOM: #1 btn #submit")
    );
    assert_eq!(contents[1]["parts"][0]["text"].as_str(), Some("DIFF: true"));
    assert_eq!(
        body["generationConfig"]["responseJsonSchema"], schema,
        "strict responseJsonSchema must be forwarded to Gemini native"
    );
    assert_eq!(
        body["generationConfig"]["thinkingConfig"]["thinkingLevel"].as_str(),
        Some("HIGH"),
        "ThinkingMode::High must set thinkingLevel on gemini-3+"
    );

    let mut content = String::new();
    let (mut pt, mut ct, mut out_t, mut rt) = (0u64, 0u64, 0u64, 0u64);
    seadive_intelligence::apply_gemini_sse_data_line(
        r#"{"candidates":[{"content":{"parts":[{"thought":true,"text":"internal reasoning"},{"text":"{\"done\":true}"}]}}],"usageMetadata":{"promptTokenCount":500,"cachedContentTokenCount":350,"candidatesTokenCount":12,"thoughtsTokenCount":40}}"#,
        &mut content,
        &mut pt,
        &mut ct,
        &mut out_t,
        &mut rt,
    )
    .expect("valid SSE line");
    assert_eq!(content, "{\"done\":true}", "thought parts must be excluded");
    assert_eq!((pt, ct, out_t, rt), (500, 350, 12, 40));
}

#[test]
fn adaptive_thinking_only_applies_to_auto_mode_and_circuit_breaker_classifies_statuses() {
    use seadive_core::ThinkingMode;
    use seadive_intelligence::{
        gemini_native_cooldown_for_status, resolve_effective_thinking_mode,
    };

    for fixed in [
        ThinkingMode::Off,
        ThinkingMode::Minimal,
        ThinkingMode::Low,
        ThinkingMode::Medium,
        ThinkingMode::High,
        ThinkingMode::XHigh,
    ] {
        assert_eq!(resolve_effective_thinking_mode(fixed, false), fixed);
        assert_eq!(
            resolve_effective_thinking_mode(fixed, true),
            fixed,
            "fixed thinking mode {fixed:?} must never be overridden dynamically"
        );
    }
    assert_eq!(
        resolve_effective_thinking_mode(ThinkingMode::Auto, false),
        ThinkingMode::Minimal
    );
    assert_eq!(
        resolve_effective_thinking_mode(ThinkingMode::Auto, true),
        ThinkingMode::High
    );

    assert!(gemini_native_cooldown_for_status(400) >= std::time::Duration::from_secs(300));
    assert!(gemini_native_cooldown_for_status(404) >= std::time::Duration::from_secs(300));
    assert!(gemini_native_cooldown_for_status(422) >= std::time::Duration::from_secs(300));
    assert_eq!(
        gemini_native_cooldown_for_status(503),
        std::time::Duration::from_secs(60)
    );
    assert_eq!(
        gemini_native_cooldown_for_status(429),
        std::time::Duration::from_secs(60)
    );
}

#[tokio::test]
async fn strict_schema_timeout_auto_downgrades_to_json_object_and_succeeds() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
    let seen_bg = Arc::clone(&seen);

    tokio::spawn(async move {
        for idx in 0..2 {
            if let Ok((mut sock, _)) = listener.accept().await {
                let seen_conn = Arc::clone(&seen_bg);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 65536];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let body = String::from_utf8_lossy(&buf[..n]).into_owned();
                    seen_conn.lock().await.push(body);
                    if idx == 0 {
                        // Simulate provider stalling while compiling huge strict json_schema grammar.
                        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                    } else {
                        let reply = serde_json::json!({
                            "choices": [{
                                "message": {
                                    "content": r#"{"summary":"ok","needs_vision":false,"target_candidates":[]}"#
                                }
                            }]
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                            reply.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                        let _ = sock.shutdown().await;
                    }
                });
            }
        }
    });

    let cfg = IntelligenceConfig {
        provider: seadive_core::ProviderKind::OpenAi,
        base_url: format!("http://{addr}/v1"),
        model: "test-model".to_string(),
        timeout_ms: 250,
        max_retries: 0,
        ..IntelligenceConfig::default()
    };
    let prov = OpenAiProvider::new(cfg, Arc::new(StaticKey("test-key".to_string()))).unwrap();
    let obs = DesktopObservation {
        active_window: None,
        target_window: None,
        windows: Vec::new(),
        focused_element: None,
        tree: Vec::new(),
        uia_error: None,
        capture: None,
        timestamp_ms: 1,
    };
    let ctx = build_compact_context("inspect", &obs, &[], 4, None);
    let res = prov.interpret(&ctx, &CancelToken::new()).await;
    assert!(
        res.is_ok(),
        "timeout on strict json_schema must auto-downgrade to json_object: {res:?}"
    );
    let reqs = seen.lock().await;
    assert_eq!(reqs.len(), 2);
    assert!(reqs[0].contains("\"json_schema\""));
    assert!(reqs[1].contains("\"json_object\""));
}

#[test]
fn screen_annotation_accepts_center_alias_for_point_and_arc_fields() {
    use seadive_core::{ScreenAnnotation, ScreenPoint};

    let ann: ScreenAnnotation = serde_json::from_str(
        r#"{"shape":"arc","center":{"x":300,"y":240},"rx":60,"ry":40,"start_deg":0,"end_deg":180}"#,
    )
    .expect("center alias should deserialize into point");
    assert_eq!(ann.point, Some(ScreenPoint { x: 300, y: 240 }));
    assert_eq!(ann.rx, Some(60));
    assert_eq!(ann.ry, Some(40));
    assert_eq!(ann.start_deg, Some(0));
    assert_eq!(ann.end_deg, Some(180));
    let action = ActionKind::AnnotateScreen {
        title: None,
        message: None,
        annotations: vec![ann.clone()],
        clear: false,
        mode: seadive_core::AnnotationMode::Replace,
        layer: None,
        ids: Vec::new(),
        ttl_ms: None,
        anchor: seadive_core::OverlayAnchor::Screen,
        spotlight: None,
        verify_overlay: false,
    };
    assert!(action.validate().is_ok());

    let roundtrip = serde_json::to_value(&ann).expect("serialize annotation");
    assert_eq!(roundtrip["point"]["x"], 300);
    assert_eq!(roundtrip["point"]["y"], 240);
    assert!(roundtrip.get("center").is_none());

    let by_point: ScreenAnnotation =
        serde_json::from_str(r#"{"shape":"circle","point":{"x":120,"y":90},"radius":25}"#)
            .expect("canonical point field still works");
    assert_eq!(by_point.point, Some(ScreenPoint { x: 120, y: 90 }));
    assert_eq!(by_point.radius, Some(25));
}
