#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use seadive_agent::{
    ActionOutput, AgentError, DesktopExecutor, FilesystemScope, Orchestrator, launch_application,
    run_controlled_process,
};
use seadive_core::{
    ActionId, ActionKind, ActionStep, FailureClass, TaskId, TaskState, VerificationSpec,
};
use seadive_runtime::CancelToken;
use seadive_safety::{ApprovalDecision, ApprovalHandler};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

struct ApproveAll;
impl ApprovalHandler for ApproveAll {
    fn decide(&self, _step: &ActionStep, _fingerprint: &str) -> ApprovalDecision {
        ApprovalDecision::Approve
    }
}

fn temp_root(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seadive_m4_{name}_{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn filesystem_scope_allows_scoped_operations_and_blocks_traversal() {
    let root = temp_root("fs_scope");
    let scope = FilesystemScope::new(vec![root.clone()]).expect("scope initializes");

    let sub = root.join("nested").join("hello.txt");
    scope
        .write_file(&sub, "hello m4", true)
        .expect("scoped write succeeds");
    assert_eq!(scope.read_file(&sub, 1024).unwrap(), "hello m4");

    let entries = scope.list_dir(&root, 16).unwrap();
    assert_eq!(entries.len(), 1);
    let matches = scope.search_files(&root, "hello", 16).unwrap();
    assert_eq!(matches.len(), 1);

    let moved = root.join("nested").join("renamed.txt");
    scope.move_file(&sub, &moved).unwrap();
    assert_eq!(scope.read_file(&moved, 1024).unwrap(), "hello m4");

    // Path traversal outside root must be rejected!
    let escape = root.join("..").join("..").join("Windows").join("win.ini");
    let err = scope
        .read_file(&escape, 1024)
        .expect_err("path traversal must fail");
    assert!(matches!(
        err.failure_class(),
        FailureClass::PermissionDenied
    ));

    // Existing file outside root must also be rejected with PermissionDenied.
    let outside_file = root
        .parent()
        .expect("temp root has parent")
        .join(format!("seadive_m4_outside_{}.txt", std::process::id()));
    std::fs::write(&outside_file, "outside").unwrap();
    let err_existing = scope
        .read_file(&outside_file, 1024)
        .expect_err("existing outside file must fail");
    let _ = std::fs::remove_file(&outside_file);
    assert!(matches!(
        err_existing.failure_class(),
        FailureClass::PermissionDenied
    ));

    let write_escape = root.join("..").join("evil.txt");
    assert!(scope.write_file(&write_escape, "nope", false).is_err());

    scope.delete_file(&moved).unwrap();
    assert!(scope.read_file(&moved, 1024).is_err());

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn user_default_scope_allows_home_and_temp_while_blocking_protected_os_paths() {
    let default_scope = FilesystemScope::with_user_defaults(&[]).unwrap();
    assert!(!default_scope.summary_hint().is_empty());

    let hosts = std::path::Path::new(r"C:\Windows\System32\drivers\etc\hosts");
    let err_hosts = default_scope
        .write_file(hosts, "bad", false)
        .expect_err("System32 write must be blocked");
    assert!(matches!(
        err_hosts.failure_class(),
        FailureClass::PermissionDenied
    ));

    let ssh_key = std::path::Path::new(r"C:\Users\demo\.ssh\id_rsa");
    let err_ssh = default_scope
        .delete_file(ssh_key)
        .expect_err(".ssh access must be blocked");
    assert!(matches!(
        err_ssh.failure_class(),
        FailureClass::PermissionDenied
    ));
}

#[test]
fn filesystem_scope_blocks_reading_or_listing_protected_credential_paths() {
    let root = temp_root("protected_read");
    let scope = FilesystemScope::new(vec![root.clone()]).unwrap();

    let ssh_dir = root.join(".ssh");
    std::fs::create_dir_all(&ssh_dir).unwrap();
    let key_path = ssh_dir.join("id_rsa");
    std::fs::write(&key_path, "PRIVATE KEY MATERIAL").unwrap();

    let read_err = scope
        .read_file(&key_path, 1024)
        .expect_err("protected credential file must not be readable");
    assert!(matches!(
        read_err.failure_class(),
        FailureClass::PermissionDenied
    ));

    let list_err = scope
        .list_dir(&ssh_dir, 16)
        .expect_err("protected credential dir must not be listable");
    assert!(matches!(
        list_err.failure_class(),
        FailureClass::PermissionDenied
    ));

    let hits = scope.search_files(&root, "id_rsa", 16).unwrap();
    assert!(hits.is_empty(), "protected dirs must not appear in search");

    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn controlled_process_captures_output_verifies_exit_code_and_cancels() {
    let root = temp_root("proc");
    let scope = FilesystemScope::new(vec![root.clone()]).unwrap();

    // Run `cmd.exe /C echo seadive_ok` with explicit executable + argument array.
    let res = run_controlled_process(
        "cmd.exe",
        &[
            "/C".to_string(),
            "echo".to_string(),
            "seadive_ok".to_string(),
        ],
        Some(&root),
        Some(&scope),
        16_384,
        Duration::from_secs(3),
        &CancelToken::new(),
    )
    .await
    .expect("process runs cleanly");
    assert_eq!(res.exit_code, Some(0));
    assert!(res.stdout.contains("seadive_ok"));

    // Cancellation terminates long-running process immediately (`ping -n 10 127.0.0.1`).
    let cancel = CancelToken::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        trigger.cancel();
    });
    let err = run_controlled_process(
        "ping.exe",
        &["-n".to_string(), "10".to_string(), "127.0.0.1".to_string()],
        Some(&root),
        Some(&scope),
        16_384,
        Duration::from_secs(10),
        &cancel,
    )
    .await
    .expect_err("cancelled process must error");
    assert!(matches!(err.failure_class(), FailureClass::Cancelled));

    // Reject working dir outside allowed scope.
    let outside = PathBuf::from(r"C:\Windows");
    let err2: AgentError = run_controlled_process(
        "cmd.exe",
        &["/C".to_string(), "echo".to_string(), "no".to_string()],
        Some(&outside),
        Some(&scope),
        1024,
        Duration::from_secs(1),
        &CancelToken::new(),
    )
    .await
    .expect_err("outside working_dir must be rejected");
    assert!(matches!(
        err2.failure_class(),
        FailureClass::PermissionDenied
    ));

    // Launch explicit short-lived executable without shell wrapper.
    let launched = launch_application(
        "cmd.exe",
        &["/C".to_string(), "exit".to_string(), "0".to_string()],
        Some(&root),
        Some(&scope),
    )
    .expect("launch_application returns PID");
    assert!(launched.pid > 0);

    // Guessed `explorer.exe shell:AppsFolder\...`, unregistered `ms-...:` schemes, and missing
    // app names must fail cleanly in-process rather than spawning Explorer error dialogs.
    let bad_aumid = launch_application(
        "explorer.exe",
        &["shell:AppsFolder\\ZzzNoSuchPkg.NonExistent_0000!App".to_string()],
        None,
        None,
    )
    .expect_err("nonexistent AppsFolder guess must fail before spawning explorer");
    assert_eq!(bad_aumid.failure_class(), FailureClass::Fatal);

    let bad_scheme = launch_application(
        "explorer.exe",
        &["zzznosuchscheme-xyz:".to_string()],
        None,
        None,
    )
    .expect_err("unregistered protocol guess must fail before spawning explorer");
    assert_eq!(bad_scheme.failure_class(), FailureClass::Fatal);

    let missing_app = launch_application("zzz_nonexistent_store_app_xyz", &[], None, None)
        .expect_err("unknown app name must return fatal error");
    assert_eq!(missing_app.failure_class(), FailureClass::Fatal);

    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn cross_application_workflow_spans_filesystem_terminal_and_cdp_browser() {
    let root = temp_root("cross_app");
    let scope = FilesystemScope::new(vec![root.clone()]).unwrap();

    // Start local loopback CDP mock server for the browser leg.
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_port = ws_listener.local_addr().unwrap().port();
    let http_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_port = http_listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((mut sock, _)) = http_listener.accept().await else {
                break;
            };
            let mut req = [0u8; 4096];
            let _ = sock.read(&mut req).await;
            let body = serde_json::json!([{
                "id": "tab-1",
                "type": "page",
                "title": "CrossApp",
                "url": "https://example.org",
                "webSocketDebuggerUrl": format!("ws://127.0.0.1:{ws_port}/devtools/page/tab-1")
            }])
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((stream, _)) = ws_listener.accept().await else {
                break;
            };
            let mut ws = accept_async(stream).await.expect("ws accept");
            while let Some(Ok(msg)) = ws.next().await {
                let Message::Text(txt) = msg else { continue };
                let req: serde_json::Value = serde_json::from_str(&txt).unwrap();
                let id = req["id"].as_u64().unwrap();
                let method = req["method"].as_str().unwrap();
                let result = match method {
                    "Page.navigate" => serde_json::json!({ "frameId": "main" }),
                    "Runtime.evaluate" => {
                        let expr = req["params"]["expression"].as_str().unwrap_or("");
                        if expr.contains("readyState") {
                            serde_json::json!({ "result": { "value": "complete" } })
                        } else {
                            serde_json::json!({ "result": { "value": "Dashboard Ready" } })
                        }
                    }
                    _ => serde_json::json!({}),
                };
                let reply = serde_json::json!({ "id": id, "result": result }).to_string();
                let _ = ws.send(Message::Text(reply.into())).await;
            }
        }
    });

    let file_path = root.join("artifact.txt");
    let executor = DesktopExecutor::connect()
        .expect("desktop executor connects")
        .with_filesystem_scope(scope);
    let orchestrator = Orchestrator::default();

    let steps = vec![
        ActionStep {
            id: ActionId(1),
            action: ActionKind::FsWrite {
                path: file_path.clone(),
                content: "cross-app-payload".to_string(),
                create_dirs: false,
            },
            timeout_ms: 2000,
            verification: VerificationSpec::FileExists {
                path: file_path.clone(),
            },
        },
        ActionStep {
            id: ActionId(2),
            action: ActionKind::RunProcess {
                executable: "cmd.exe".to_string(),
                args: vec![
                    "/C".to_string(),
                    "type".to_string(),
                    file_path.to_string_lossy().into_owned(),
                ],
                working_dir: Some(root.clone()),
            },
            timeout_ms: 3000,
            verification: VerificationSpec::None,
        },
        ActionStep {
            id: ActionId(3),
            action: ActionKind::BrowserNavigate {
                endpoint_port: http_port,
                target_id: Some("tab-1".to_string()),
                url: "https://example.org/status".to_string(),
            },
            timeout_ms: 3000,
            verification: VerificationSpec::None,
        },
        ActionStep {
            id: ActionId(4),
            action: ActionKind::BrowserExtract {
                endpoint_port: http_port,
                target_id: Some("tab-1".to_string()),
                selector: "h1".to_string(),
            },
            timeout_ms: 3000,
            verification: VerificationSpec::None,
        },
        ActionStep {
            id: ActionId(5),
            action: ActionKind::FsDelete {
                path: file_path.clone(),
            },
            timeout_ms: 2000,
            verification: VerificationSpec::None,
        },
    ];

    let report = orchestrator
        .execute_plan(
            TaskId(400),
            steps,
            &executor,
            Some(&ApproveAll),
            &CancelToken::new(),
        )
        .await;

    assert_eq!(report.final_state, TaskState::Completed);
    assert_eq!(report.audit.len(), 5);
    assert!(
        matches!(&report.outputs[1], ActionOutput::Process(p) if p.stdout.contains("cross-app-payload"))
    );
    assert!(matches!(&report.outputs[3], ActionOutput::Text(t) if t == "Dashboard Ready"));
    assert!(!file_path.exists());

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn filesystem_scope_edit_file_patches_safely_and_rejects_ambiguous_match() {
    let root = std::env::temp_dir().join(format!("seadive_edit_file_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let scope = FilesystemScope::new(vec![root.clone()]).unwrap();
    let target = root.join("sample.txt");
    scope
        .write_file(&target, "alpha beta alpha gamma", false)
        .unwrap();

    // Ambiguous match without replace_all must fail without modifying the file.
    assert!(scope.edit_file(&target, "alpha", "omega", false).is_err());
    assert_eq!(
        scope.read_file(&target, 1024).unwrap(),
        "alpha beta alpha gamma"
    );

    // NotFound error must suggest existing sibling filenames inside the allowed parent dir.
    let missing_err = scope
        .read_file(&root.join("smple.txt"), 1024)
        .expect_err("missing file must fail");
    let msg = missing_err.to_string();
    assert!(
        msg.contains("sample.txt"),
        "NotFound error should list available sibling files, got: {msg}"
    );

    // copy_file creates destination parent dirs and rejects copying onto itself.
    let copied = root.join("archive").join("copy.txt");
    scope.copy_file(&target, &copied, true).unwrap();
    assert_eq!(
        scope.read_file(&copied, 1024).unwrap(),
        "alpha beta alpha gamma"
    );
    assert!(scope.copy_file(&target, &target, false).is_err());

    // move_file creates destination parent dirs and moves cleanly.
    let moved = root.join("moved").join("final.txt");
    scope.move_file_with_dirs(&copied, &moved, true).unwrap();
    assert!(!copied.exists());
    assert_eq!(
        scope.read_file(&moved, 1024).unwrap(),
        "alpha beta alpha gamma"
    );

    // replace_all patches both occurrences cleanly.
    let count = scope.edit_file(&target, "alpha", "omega", true).unwrap();
    assert_eq!(count, 2);
    assert_eq!(
        scope.read_file(&target, 1024).unwrap(),
        "omega beta omega gamma"
    );

    // Single unique match succeeds.
    assert_eq!(scope.edit_file(&target, "beta", "delta", false).unwrap(), 1);
    assert_eq!(
        scope.read_file(&target, 1024).unwrap(),
        "omega delta omega gamma"
    );

    let _ = std::fs::remove_dir_all(root);
}
