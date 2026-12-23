#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Parser;
use seadive_cli::{
    AskReport, BenchmarkReport, Cli, DoctorReport, ProviderSummary, VisionStatusReport,
    VoiceStatusReport, parse_window_id, run_cli,
};
use seadive_core::{ActionId, ActionKind, ActionStep, TaskState, WindowId};
use seadive_memory::{
    MemoryStore, TaskDetail, TaskRecord, WorkflowDefinition, WorkflowRecord, WorkflowStepSpec,
};
use seadive_perception::DesktopObservation;

fn read_full_http_request(sock: &mut TcpStream) {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        match sock.read(&mut tmp) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
            }
        }
    };

    let headers = String::from_utf8_lossy(&buf[..header_end]);
    let content_len = headers
        .lines()
        .find_map(|line| {
            let (name, val) = line.split_once(':')?;
            if name.trim().eq_ignore_ascii_case("content-length") {
                val.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    let total_needed = header_end + content_len;
    while buf.len() < total_needed {
        match sock.read(&mut tmp) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
    }
}

fn spawn_mock_chat_server(contents: Vec<String>) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind local");
    let addr = listener.local_addr().expect("local addr");
    std::thread::spawn(move || {
        for content in contents {
            if let Ok((mut sock, _)) = listener.accept() {
                read_full_http_request(&mut sock);
                let envelope = serde_json::json!({
                    "choices": [{ "message": { "content": content } }]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{envelope}",
                    envelope.len()
                );
                let _ = sock.write_all(resp.as_bytes());
                let _ = sock.flush();
                let _ = sock.shutdown(Shutdown::Write);
            }
        }
    });
    addr
}

#[test]
fn doctor_json_outputs_valid_report_with_cli_overrides() {
    let cli = Cli::try_parse_from([
        "seadive",
        "--log-level",
        "debug",
        "--log-format",
        "json",
        "doctor",
        "--json",
    ])
    .expect("cli args should parse");

    let mut buf = Vec::new();
    run_cli(cli, |_| None, &mut buf, false).expect("doctor should succeed");

    let report: DoctorReport =
        serde_json::from_slice(&buf).expect("doctor --json must emit valid JSON");
    assert_eq!(report.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(report.config.logging.level.as_str(), "debug");
    assert_eq!(report.config.logging.format.as_str(), "json");
}

#[test]
fn doctor_fails_when_explicit_config_missing() {
    let cli = Cli::try_parse_from([
        "seadive",
        "--config",
        r"Z:\missing_seadive_config_test\config.toml",
        "doctor",
    ])
    .expect("cli args should parse");

    let mut buf = Vec::new();
    let err =
        run_cli(cli, |_| None, &mut buf, false).expect_err("explicit missing config must fail");
    let rendered = format!("{err:#}");
    assert!(
        rendered.contains("configuration file not found"),
        "{rendered}"
    );
}

#[test]
fn doctor_human_readable_outputs_resolved_fields() {
    let cli = Cli::try_parse_from(["seadive", "doctor"]).expect("cli args should parse");
    let mut buf = Vec::new();
    run_cli(cli, |_| None, &mut buf, false).expect("doctor should succeed");

    let out = String::from_utf8(buf).expect("utf8 output");
    assert!(out.contains("Seadive Doctor"));
    assert!(out.contains("logging.level: info"));
    assert!(out.contains("logging.format: compact"));
}

#[test]
fn default_command_prints_foundation_status() {
    let cli = Cli::try_parse_from(["seadive"]).expect("bare command should parse");
    let mut buf = Vec::new();
    run_cli(cli, |_| None, &mut buf, false).expect("bare command should succeed");

    let out = String::from_utf8(buf).expect("utf8 output");
    assert!(out.contains("Seadive"));
    assert!(out.contains("doctor"));
}

#[test]
fn parse_window_id_supports_hex_and_decimal_and_rejects_invalid() {
    assert_eq!(parse_window_id("0x1A2B").unwrap(), WindowId(0x1A2B));
    assert_eq!(parse_window_id("12345").unwrap(), WindowId(12345));
    assert!(parse_window_id("not_a_hwnd").is_err());
}

#[test]
fn windows_and_observe_and_benchmark_json_commands_succeed() {
    let cli = Cli::try_parse_from(["seadive", "windows", "--json"]).expect("parse windows");
    let mut buf = Vec::new();
    run_cli(cli, |_| None, &mut buf, false).expect("windows succeeds");
    let list: Vec<seadive_core::WindowInfo> =
        serde_json::from_slice(&buf).expect("valid window list JSON");
    assert!(!list.is_empty());

    let obs_cli = Cli::try_parse_from([
        "seadive",
        "observe",
        "--depth",
        "1",
        "--max-nodes",
        "4",
        "--json",
    ])
    .expect("parse observe");
    let mut obs_buf = Vec::new();
    run_cli(obs_cli, |_| None, &mut obs_buf, false).expect("observe succeeds");
    let obs: DesktopObservation = serde_json::from_slice(&obs_buf).expect("valid observation JSON");
    assert!(obs.timestamp_ms > 0);

    let bench_cli = Cli::try_parse_from(["seadive", "benchmark", "--iterations", "3", "--json"])
        .expect("parse benchmark");
    let mut bench_buf = Vec::new();
    run_cli(bench_cli, |_| None, &mut bench_buf, false).expect("benchmark succeeds");
    let report: BenchmarkReport = serde_json::from_slice(&bench_buf).expect("valid benchmark JSON");
    assert_eq!(report.window_enumeration.samples, 3);
}

#[test]
fn ask_executes_validated_plan_from_provider_through_local_runtime() {
    let plan_json = serde_json::to_string(&serde_json::json!({
        "summary": "Wait briefly then finish",
        "steps": [
            ActionStep {
                id: ActionId(1),
                action: ActionKind::Wait { duration_ms: 15 },
                timeout_ms: 1000,
                verification: Default::default(),
            }
        ]
    }))
    .unwrap();
    let addr = spawn_mock_chat_server(vec![plan_json]);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let data_dir = std::env::temp_dir().join(format!("seadive_cli_m5_{nanos}"));
    std::fs::create_dir_all(&data_dir).expect("create temp data dir");
    let data_dir_str = data_dir.to_string_lossy().into_owned();
    let cfg_path = data_dir.join("config.toml");
    let cfg_str = cfg_path.to_string_lossy().into_owned();
    seadive_core::save_config(&cfg_path, &seadive_core::AppConfig::default()).expect("write cfg");
    seadive_session::store_credential_at(
        Some(&cfg_path),
        "Seadive/OpenAI/api_key",
        "sk-cli-test-key",
    )
    .expect("seed keys.dpapi");

    let env = HashMap::from([("SEADIVE_BASE_URL", format!("http://{addr}/v1"))]);
    let cli = Cli::try_parse_from([
        "seadive",
        "--config",
        &cfg_str,
        "--data-dir",
        &data_dir_str,
        "ask",
        "Wait 15ms",
        "--json",
    ])
    .expect("parse ask");
    let mut out = Vec::new();
    run_cli(cli, |k| env.get(k).cloned(), &mut out, false).expect("ask executes cleanly");

    let report: AskReport = serde_json::from_slice(&out).expect("valid AskReport JSON");
    assert_eq!(
        report.final_state,
        Some(TaskState::Completed),
        "unexpected ask failure: error={:?} summary={:?}",
        report.error,
        report.summary
    );
    assert_eq!(report.audit.len(), 1);
    assert!(report.audit[0].verified);

    // Persisted task and action must appear via `seadive history --json`.
    let hist_cli =
        Cli::try_parse_from(["seadive", "--data-dir", &data_dir_str, "history", "--json"])
            .expect("parse history");
    let mut hist_out = Vec::new();
    run_cli(hist_cli, |_| None, &mut hist_out, false).expect("history succeeds");
    let tasks: Vec<TaskRecord> =
        serde_json::from_slice(&hist_out).expect("valid task history JSON");
    assert_eq!(tasks.len(), 1);

    let detail_cli = Cli::try_parse_from([
        "seadive",
        "--data-dir",
        &data_dir_str,
        "history",
        "--task-id",
        &tasks[0].id.to_string(),
        "--json",
    ])
    .expect("parse history detail");
    let mut detail_out = Vec::new();
    run_cli(detail_cli, |_| None, &mut detail_out, false).expect("history detail succeeds");
    let detail: TaskDetail = serde_json::from_slice(&detail_out).expect("valid detail JSON");
    assert_eq!(detail.actions.len(), 1);

    // Save a reusable workflow and inspect + replay it through `seadive workflow`.
    let store = MemoryStore::open(&data_dir.join("seadive.db")).unwrap();
    store
        .record_workflow(
            &WorkflowDefinition {
                name: "cli-wait".to_string(),
                description: "Wait 10ms".to_string(),
                steps: vec![WorkflowStepSpec {
                    step: ActionStep {
                        id: ActionId(1),
                        action: ActionKind::Wait { duration_ms: 10 },
                        timeout_ms: 500,
                        verification: Default::default(),
                    },
                    expected_window_title: None,
                    required_process: None,
                    required_path: None,
                }],
            },
            false,
        )
        .unwrap();
    drop(store);

    let wf_list_cli = Cli::try_parse_from([
        "seadive",
        "--data-dir",
        &data_dir_str,
        "workflow",
        "list",
        "--json",
    ])
    .expect("parse workflow list");
    let mut wf_list_out = Vec::new();
    run_cli(wf_list_cli, |_| None, &mut wf_list_out, false).expect("workflow list succeeds");
    let workflows: Vec<WorkflowRecord> =
        serde_json::from_slice(&wf_list_out).expect("valid workflows JSON");
    assert_eq!(workflows.len(), 1);
    assert_eq!(workflows[0].name, "cli-wait");

    let wf_replay_cli = Cli::try_parse_from([
        "seadive",
        "--data-dir",
        &data_dir_str,
        "workflow",
        "replay",
        "cli-wait",
        "--json",
    ])
    .expect("parse workflow replay");
    let mut wf_replay_out = Vec::new();
    run_cli(wf_replay_cli, |_| None, &mut wf_replay_out, false).expect("workflow replay succeeds");
    let replay_report: AskReport =
        serde_json::from_slice(&wf_replay_out).expect("valid replay AskReport JSON");
    assert_eq!(replay_report.final_state, Some(TaskState::Completed));

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn ask_executes_iterative_multi_turn_loop_via_http_provider() {
    let turn1 = serde_json::json!({
        "done": false,
        "summary": "Turn 1 brief wait",
        "steps": [
            ActionStep {
                id: ActionId(1),
                action: ActionKind::Wait { duration_ms: 10 },
                timeout_ms: 1000,
                verification: Default::default(),
            }
        ]
    })
    .to_string();
    let turn2 = serde_json::json!({
        "done": true,
        "summary": "Turn 2 complete",
        "steps": [
            ActionStep {
                id: ActionId(2),
                action: ActionKind::Wait { duration_ms: 10 },
                timeout_ms: 1000,
                verification: Default::default(),
            }
        ]
    })
    .to_string();

    let addr = spawn_mock_chat_server(vec![turn1, turn2]);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let data_dir = std::env::temp_dir().join(format!("seadive_cli_loop_{nanos}"));
    std::fs::create_dir_all(&data_dir).expect("create temp data dir");
    let data_dir_str = data_dir.to_string_lossy().into_owned();
    let cfg_path = data_dir.join("config.toml");
    let cfg_str = cfg_path.to_string_lossy().into_owned();
    seadive_core::save_config(&cfg_path, &seadive_core::AppConfig::default()).expect("write cfg");
    seadive_session::store_credential_at(
        Some(&cfg_path),
        "Seadive/OpenAI/api_key",
        "sk-cli-loop-key",
    )
    .expect("seed keys.dpapi");
    let env = HashMap::from([("SEADIVE_BASE_URL", format!("http://{addr}/v1"))]);

    let cli = Cli::try_parse_from([
        "seadive",
        "--config",
        &cfg_str,
        "--data-dir",
        &data_dir_str,
        "ask",
        "Perform two iterative steps",
        "--cdp-port",
        "0",
        "--max-turns",
        "4",
        "--json",
    ])
    .expect("parse multi-turn ask");
    let mut out = Vec::new();
    run_cli(cli, |k| env.get(k).cloned(), &mut out, false).expect("multi-turn ask completes");

    let report: AskReport = serde_json::from_slice(&out).expect("valid AskReport JSON");
    assert_eq!(
        report.final_state,
        Some(TaskState::Completed),
        "unexpected multi-turn ask failure: error={:?} summary={:?}",
        report.error,
        report.summary
    );
    assert_eq!(report.turns_executed, 2);
    assert_eq!(report.steps.len(), 2);
    assert_eq!(report.audit.len(), 2);
    assert!(report.audit.iter().all(|a| a.verified));

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
#[ignore = "requires live Google AI Studio / OpenAI key in Windows Credential Manager"]
fn live_audio_transcription_smoke_test() {
    use std::sync::Arc;

    use seadive_core::IntelligenceConfig;
    use seadive_intelligence::{
        CredentialSource, IntelligenceError, IntelligenceProvider, OpenAiProvider,
    };
    use seadive_runtime::CancelToken;
    use seadive_windows::{credentials, encode_pcm16_wav};

    struct WinCredResolver;
    impl CredentialSource for WinCredResolver {
        fn resolve_api_key(&self, target: &str) -> Result<String, IntelligenceError> {
            credentials::read_secret(target)
                .map_err(|e| IntelligenceError::ProviderUnavailable {
                    detail: e.to_string(),
                })?
                .ok_or_else(|| IntelligenceError::ProviderUnavailable {
                    detail: format!("credential `{target}` not found"),
                })
        }
    }

    let cfg = IntelligenceConfig {
        base_url: std::env::var("SEADIVE_BASE_URL").unwrap_or_else(|_| {
            "https://generativelanguage.googleapis.com/v1beta/openai".to_string()
        }),
        model: std::env::var("SEADIVE_MODEL")
            .unwrap_or_else(|_| "gemini-3.5-flash-lite".to_string()),
        ..Default::default()
    };
    let provider = OpenAiProvider::new(cfg, Arc::new(WinCredResolver)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    // Build a valid 0.5-second silent 16kHz mono PCM16 WAV clip.
    let pcm = vec![0u8; 16_000];
    let wav = encode_pcm16_wav(16_000, 1, &pcm);
    let res = rt.block_on(provider.transcribe_wav(&wav, &CancelToken::new()));
    println!("live transcribe_wav result: {res:?}");
    assert!(
        matches!(
            res,
            Ok(_) | Err(IntelligenceError::InvalidModelResponse { .. })
        ),
        "expected HTTP 200 Transcript JSON (or empty-speech notice on silent WAV), got: {res:?}"
    );
}

#[test]
fn voice_status_json_reports_engine_and_missing_files() {
    let data_dir = std::env::temp_dir().join(format!(
        "seadive-cli-voice-test-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&data_dir).unwrap();
    let mut env = HashMap::new();
    env.insert(
        "SEADIVE_MOONSHINE_MODEL_DIR".to_string(),
        data_dir.to_string_lossy().into_owned(),
    );
    let cli =
        Cli::try_parse_from(["seadive", "voice", "status", "--json"]).expect("parse voice status");
    let mut out = Vec::new();
    run_cli(cli, |k| env.get(k).cloned(), &mut out, false).expect("voice status succeeds");

    let report: VoiceStatusReport =
        serde_json::from_slice(&out).expect("valid VoiceStatusReport JSON");
    assert!(report.engine.contains("moonshine-medium-streaming-en"));
    assert!(!report.installed);
    assert_eq!(report.missing_files.len(), 8);
    assert!(report.recommended_cpu_threads >= 1);

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn ask_and_ui_mode_flags_enforce_approval_policies() {
    assert!(Cli::try_parse_from(["seadive", "ui", "--mode", "confirm"]).is_ok());
    assert!(Cli::try_parse_from(["seadive", "ui", "--mode", "auto-ui"]).is_ok());
    assert!(Cli::try_parse_from(["seadive", "ui", "--mode", "full-auto"]).is_ok());

    let plan = serde_json::json!({
        "done": true,
        "summary": "Attempt delete inside safe test",
        "steps": [
            ActionStep {
                id: ActionId(1),
                action: ActionKind::FsDelete {
                    path: std::path::PathBuf::from(r"C:\Windows\System32\drivers\etc\hosts"),
                },
                timeout_ms: 1000,
                verification: Default::default(),
            }
        ]
    })
    .to_string();
    let addr = spawn_mock_chat_server(vec![plan.clone(), plan]);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let data_dir = std::env::temp_dir().join(format!("seadive_cli_mode_{nanos}"));
    std::fs::create_dir_all(&data_dir).expect("create temp data dir");
    let data_dir_str = data_dir.to_string_lossy().into_owned();
    let cfg_path = data_dir.join("config.toml");
    let cfg_str = cfg_path.to_string_lossy().into_owned();
    seadive_core::save_config(&cfg_path, &seadive_core::AppConfig::default()).expect("write cfg");
    seadive_session::store_credential_at(
        Some(&cfg_path),
        "Seadive/OpenAI/api_key",
        "sk-cli-mode-key",
    )
    .expect("seed keys.dpapi");
    let env = HashMap::from([("SEADIVE_BASE_URL", format!("http://{addr}/v1"))]);

    // Auto-UI still requires interactive confirmation for FsDelete and fails at authorization non-interactively.
    let cli_auto_ui = Cli::try_parse_from([
        "seadive",
        "--config",
        &cfg_str,
        "--data-dir",
        &data_dir_str,
        "ask",
        "Delete test file",
        "--cdp-port",
        "0",
        "--mode",
        "auto-ui",
        "--json",
    ])
    .expect("parse auto-ui ask");
    let mut out_auto_ui = Vec::new();
    let _ = run_cli(
        cli_auto_ui,
        |k| env.get(k).cloned(),
        &mut out_auto_ui,
        false,
    );
    let rep_auto_ui: AskReport =
        serde_json::from_slice(&out_auto_ui).expect("valid AskReport for auto-ui");
    assert_eq!(rep_auto_ui.final_state, Some(TaskState::Failed));
    assert!(
        !rep_auto_ui.audit.is_empty(),
        "expected audit entry, got empty audit (error={:?} summary={:?})",
        rep_auto_ui.error,
        rep_auto_ui.summary
    );
    assert!(rep_auto_ui.audit[0].authorization_result.contains("denied"));

    // Full-Auto approves at authorization without prompting, while DesktopExecutor scope still guards FsDelete safely.
    let cli_full = Cli::try_parse_from([
        "seadive",
        "--config",
        &cfg_str,
        "--data-dir",
        &data_dir_str,
        "ask",
        "Delete test file",
        "--cdp-port",
        "0",
        "--mode",
        "full-auto",
        "--json",
    ])
    .expect("parse full-auto ask");
    let mut out_full = Vec::new();
    let _ = run_cli(cli_full, |k| env.get(k).cloned(), &mut out_full, false);
    let rep_full: AskReport =
        serde_json::from_slice(&out_full).expect("valid AskReport for full-auto");
    assert_eq!(rep_full.final_state, Some(TaskState::Failed));
    assert_eq!(rep_full.audit[0].authorization_result, "approved");

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn vision_status_json_reports_built_in_ocr_and_optional_icon_detect() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let data_dir = std::env::temp_dir().join(format!("seadive_vision_cli_{nanos}"));
    let data_dir_str = data_dir.to_string_lossy().into_owned();

    let cli = Cli::try_parse_from([
        "seadive",
        "--data-dir",
        &data_dir_str,
        "vision",
        "status",
        "--json",
    ])
    .expect("vision status should parse");
    let mut out = Vec::new();
    run_cli(cli, |_| None, &mut out, false).expect("vision status must succeed");
    let report: VisionStatusReport =
        serde_json::from_slice(&out).expect("vision status must emit valid JSON");
    assert!(report.windows_ocr_builtin);
    assert!(
        report
            .icon_detect_download_url
            .contains("OmniParser-icon_detect")
    );
    let expected_installed = seadive_intelligence::is_valid_model_file(
        &report.icon_detect_path,
        seadive_intelligence::ICON_DETECT_MIN_BYTES,
    );
    assert_eq!(report.icon_detect_installed, expected_installed);

    let ask_no_som = Cli::try_parse_from(["seadive", "ask", "Inspect", "--no-som"])
        .expect("--no-som flag should parse on ask");
    assert!(ask_no_som.command.is_some());

    let ui_no_som = Cli::try_parse_from(["seadive", "ui", "--no-som"])
        .expect("--no-som flag should parse on ui");
    assert!(ui_no_som.command.is_some());

    let ui_hands_free = Cli::try_parse_from(["seadive", "ui", "--hands-free"])
        .expect("--hands-free flag should parse on ui");
    assert!(ui_hands_free.command.is_some());

    let ask_guide = Cli::try_parse_from(["seadive", "ask", "Show me", "--mode", "guide"])
        .expect("--mode guide should parse on ask");
    assert!(ask_guide.command.is_some());

    let ui_guide = Cli::try_parse_from(["seadive", "ui", "--mode", "guide"])
        .expect("--mode guide should parse on ui");
    assert!(ui_guide.command.is_some());

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
#[ignore = "live endpoint probe verifying OpenAiProvider warm_connection + strict json_schema + SSE streaming"]
fn live_endpoint_probe() {
    use std::sync::Arc;
    use std::time::Instant;

    use seadive_intelligence::{
        CredentialSource, IntelligenceError, IntelligenceProvider, OpenAiProvider,
        build_compact_context,
    };
    use seadive_runtime::CancelToken;
    use seadive_windows::credentials;

    struct WinCredResolver;
    impl CredentialSource for WinCredResolver {
        fn resolve_api_key(&self, target: &str) -> Result<String, IntelligenceError> {
            credentials::read_secret(target)
                .map_err(|e| IntelligenceError::ProviderUnavailable {
                    detail: e.to_string(),
                })?
                .ok_or_else(|| IntelligenceError::ProviderUnavailable {
                    detail: format!("credential `{target}` not found"),
                })
        }
    }

    let default_cfg = seadive_core::default_config_path().expect("default config path");
    let loaded = seadive_core::load_config(
        Some(&default_cfg),
        false,
        |k| std::env::var(k).ok(),
        &seadive_core::CliOverrides::default(),
    )
    .expect("config loads");
    let provider = OpenAiProvider::new(
        loaded.config.intelligence.clone(),
        Arc::new(WinCredResolver),
    )
    .expect("provider constructs");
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
    let ctx = build_compact_context("Just observe the desktop once cleanly.", &obs, &[], 4, None);

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async move {
        let t_warm = Instant::now();
        provider.warm_connection().await;
        let warm_ms = t_warm.elapsed().as_millis();

        let t_interp = Instant::now();
        let interp = provider
            .interpret(&ctx, &CancelToken::new())
            .await
            .expect("live interpret succeeds");
        let interp_ms = t_interp.elapsed().as_millis();

        let t_turn = Instant::now();
        let turn = provider
            .plan_turn(&ctx, &CancelToken::new())
            .await
            .expect("live plan_turn succeeds");
        let turn_ms = t_turn.elapsed().as_millis();

        let t_turn2 = Instant::now();
        let turn2 = provider
            .plan_turn(&ctx, &CancelToken::new())
            .await
            .expect("live warm plan_turn succeeds");
        let turn2_ms = t_turn2.elapsed().as_millis();

        println!(
            "LIVE_PROVIDER: warm_ms={warm_ms} interp_ms={interp_ms} ({}) plan_turn_ms={turn_ms} plan_turn_warm_ms={turn2_ms} (done={} steps={} summary={}) (warm_done={})",
            interp.summary,
            turn.done,
            turn.steps.len(),
            turn.summary,
            turn2.done
        );
    });
}

#[test]
#[ignore = "live visual E2E drawing (easy/medium/complex) and screen annotation accuracy test"]
fn live_visual_drawing_and_annotation_e2e() {
    seadive_windows::enable_per_monitor_v2_dpi();
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use seadive_agent::{
        AgentEvent, AgentEventSink, AgentLoopConfig, DesktopExecutor, DesktopLoopObserver,
        Orchestrator, UiOverlaySink, WindowsUiOverlaySink,
    };
    use seadive_core::TaskId;
    use seadive_intelligence::{
        CredentialSource, IntelligenceError, OpenAiProvider, encode_frame_png_bytes,
    };
    use seadive_runtime::TaskControl;
    use seadive_safety::{
        ApprovalDecision, ApprovalHandler, ApprovalMode, AuditEntry, PolicyApprovalHandler,
    };
    use seadive_windows::credentials;

    struct WinCredResolver;
    impl CredentialSource for WinCredResolver {
        fn resolve_api_key(&self, target: &str) -> Result<String, IntelligenceError> {
            credentials::read_secret(target)
                .map_err(|e| IntelligenceError::ProviderUnavailable {
                    detail: e.to_string(),
                })?
                .ok_or_else(|| IntelligenceError::ProviderUnavailable {
                    detail: format!("credential `{target}` not found"),
                })
        }
    }

    struct DenyFallback;
    impl ApprovalHandler for DenyFallback {
        fn decide(&self, _step: &seadive_core::ActionStep, _fingerprint: &str) -> ApprovalDecision {
            ApprovalDecision::Deny {
                reason: "unexpected fallback".to_string(),
            }
        }
    }

    struct StderrSink(&'static str);
    impl AgentEventSink for StderrSink {
        fn on_event(&self, event: AgentEvent) {
            match event {
                AgentEvent::Planned {
                    turn,
                    done,
                    summary,
                    display_text: _,
                    step_count,
                    model_latency_ms,
                } => eprintln!(
                    "[{} T{turn}] planned({model_latency_ms}ms done={done} steps={step_count}): {summary}",
                    self.0
                ),
                AgentEvent::TurnExecuted {
                    turn,
                    final_state,
                    audit,
                    error,
                } => {
                    for entry in &audit {
                        eprintln!(
                            "[{} T{turn}]   step {} ({}) verified={} out={}",
                            self.0,
                            entry.target,
                            entry.authorization_result,
                            entry.verified,
                            entry.outcome
                        );
                    }
                    if let Some(err) = error {
                        eprintln!("[{} T{turn}]   err({final_state:?}): {err}", self.0);
                    }
                }
                AgentEvent::Retrying { turn, reason } => {
                    eprintln!("[{} T{turn}] retrying: {reason}", self.0);
                }
                _ => {}
            }
        }
    }

    fn save_shot(dir: &Path, name: &str, primary_only: bool) {
        let _ = std::fs::create_dir_all(dir);
        let frame_res = if primary_only {
            seadive_capture::capture_primary_monitor(Duration::from_secs(3))
        } else if let Ok(fg) = seadive_windows::active_window() {
            seadive_capture::capture_window(fg.id, Duration::from_secs(3))
        } else {
            seadive_capture::capture_primary_monitor(Duration::from_secs(3))
        };
        if let Ok(frame) = frame_res
            && let Ok(png) = encode_frame_png_bytes(&frame)
        {
            let _ = std::fs::write(dir.join(name), png);
        }
    }
    let out_dir = std::env::var_os("SEADIVE_VISUAL_OUT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("seadive_visual"));

    let default_cfg = seadive_core::default_config_path().expect("default config");
    let mut loaded = seadive_core::load_config(
        Some(&default_cfg),
        false,
        |k| std::env::var(k).ok(),
        &seadive_core::CliOverrides::default(),
    )
    .expect("load cfg");
    loaded.config.intelligence.vision_enabled = true;
    loaded.config.intelligence.timeout_ms = 60_000;

    let provider = OpenAiProvider::new(
        loaded.config.intelligence.clone(),
        Arc::new(WinCredResolver),
    )
    .expect("provider");
    let observer = DesktopLoopObserver::connect(None, true).expect("observer");
    let executor = DesktopExecutor::connect_with_user_scope(&[]).expect("executor");
    let overlay = WindowsUiOverlaySink::spawn().expect("overlay");
    let approver = PolicyApprovalHandler::new(ApprovalMode::FullAuto, DenyFallback);
    let orchestrator = Orchestrator::default();
    let cfg = AgentLoopConfig {
        max_turns: 12,
        max_uia_elements: 72,
        cdp_port: None,
        chrome_profile_dir: None,
        user_paths_hint: None,
        som_enabled: true,
        data_dir: loaded.config.paths.data_dir.clone(),
        guide_mode: false,
        stdin_prompts: false,
        interactive_steering: false,
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    rt.block_on(async {
        provider.warm_connection().await;

        let cases = [
            (
                TaskId(7001),
                "EASY_SUN",
                "Open MS Paint and draw a cheerful smiling sun with rays centered on the blank white canvas.",
                "visual_easy_sun.png",
                false,
            ),
            (
                TaskId(7002),
                "MEDIUM_CAT",
                "In MS Paint, start a fresh blank canvas cleanly (Ctrl+N -> click Don't Save if prompted, or maximize Paint first) and draw a recognizable sitting cat with round head, two attached triangular ears, eyes, triangle nose, smiling mouth, whiskers, touching body oval, and curved tail.",
                "visual_medium_cat.png",
                false,
            ),
            (
                TaskId(7003),
                "COMPLEX_SCENE",
                "In MS Paint, start a fresh blank canvas cleanly (Ctrl+N -> Don't Save if prompted) and draw a complete house scene: house box with triangular roof, chimney with smoke curve, rectangular door with knob, two square windows with mullions, a smiling sun in top-right sky, and a tree with trunk and puffy canopy beside the house.",
                "visual_complex_scene.png",
                false,
            ),
        ];

        for (id, tag, instr, out_png, primary_cap) in cases {
            let sink = StderrSink(tag);
            let rep = orchestrator
                .execute_interactive_task_with_overlay(
                    id,
                    instr,
                    &[],
                    &cfg,
                    &observer,
                    &provider,
                    &executor,
                    Some(&approver),
                    Some(&sink),
                    &TaskControl::default(),
                    Some(&overlay),
                )
                .await;
            eprintln!("=== {tag}: final={:?} turns={} err={:?} sum={} ===", rep.final_state, rep.turns_executed, rep.error, rep.summary);
            tokio::time::sleep(Duration::from_millis(250)).await;
            save_shot(&out_dir, out_png, primary_cap);
            assert_eq!(rep.final_state, seadive_core::TaskState::Completed, "{tag} failed: {:?}", rep.error);
            let _: &[AuditEntry] = &rep.audit;
        }

        // Close Paint before testing desktop icon & taskbar screen annotations cleanly.
        let _ = std::process::Command::new("taskkill")
            .args(["/IM", "mspaint.exe", "/F"])
            .status();
        tokio::time::sleep(Duration::from_millis(300)).await;

        let annot_cases = [
            (
                TaskId(7004),
                "ANNOT_VB",
                "On the desktop screen, circle and point out with an arrow where the Oracle VirtualBox icon is.",
                "visual_annot_virtualbox.png",
            ),
            (
                TaskId(7005),
                "ANNOT_TASKBAR",
                "Circle and label where the Start button or File Explorer icon is on the Windows taskbar.",
                "visual_annot_taskbar.png",
            ),
        ];

        for (id, tag, instr, out_png) in annot_cases {
            overlay.clear();
            let sink = StderrSink(tag);
            let rep = orchestrator
                .execute_interactive_task_with_overlay(
                    id,
                    instr,
                    &[],
                    &cfg,
                    &observer,
                    &provider,
                    &executor,
                    Some(&approver),
                    Some(&sink),
                    &TaskControl::default(),
                    Some(&overlay),
                )
                .await;
            eprintln!("=== {tag}: final={:?} turns={} err={:?} sum={} ===", rep.final_state, rep.turns_executed, rep.error, rep.summary);
            tokio::time::sleep(Duration::from_millis(300)).await;
            save_shot(&out_dir, out_png, true);
            assert_eq!(rep.final_state, seadive_core::TaskState::Completed, "{tag} failed: {:?}", rep.error);
        }
        overlay.clear();

        // Test live web HTML5 <canvas> drawing on autodraw.com via CDP 9223 in a clean test profile.
        let autodraw_port = 9223u16;
        let autodraw_prof = std::env::temp_dir().join("seadive_visual_chrome_prof");
        let _ = std::fs::remove_dir_all(&autodraw_prof);
        let _ = std::fs::create_dir_all(&autodraw_prof);
        let chrome_observer = DesktopLoopObserver::connect(Some(autodraw_port), true).expect("chrome observer");
        let chrome_cfg = AgentLoopConfig {
            max_turns: 12,
            max_uia_elements: 72,
            cdp_port: Some(autodraw_port),
            chrome_profile_dir: Some(autodraw_prof),
            user_paths_hint: None,
            som_enabled: true,
            data_dir: loaded.config.paths.data_dir.clone(),
            guide_mode: false,
            stdin_prompts: false,
            interactive_steering: false,
        };
        let sink = StderrSink("WEB_AUTODRAW_CAT");
        let web_rep = orchestrator
            .execute_interactive_task_with_overlay(
                TaskId(7006),
                "Open chrome.exe with https://www.autodraw.com, click 'Start Drawing' if shown, select the drawing pencil/autodraw tool, and draw a recognizable sitting cat (head, two ears, eyes, whiskers, smiling mouth, body oval, tail) onto the white canvas.",
                &[],
                &chrome_cfg,
                &chrome_observer,
                &provider,
                &executor,
                Some(&approver),
                Some(&sink),
                &TaskControl::default(),
                Some(&overlay),
            )
            .await;
        eprintln!(
            "=== WEB_AUTODRAW_CAT: final={:?} turns={} err={:?} sum={} ===",
            web_rep.final_state, web_rep.turns_executed, web_rep.error, web_rep.summary
        );
        tokio::time::sleep(Duration::from_millis(400)).await;
        save_shot(&out_dir, "visual_autodraw_cat.png", true);
        let _ = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "Get-CimInstance Win32_Process -Filter \"Name='chrome.exe'\" | Where-Object { $_.CommandLine -like '*seadive_visual_chrome_prof*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }",
            ])
            .status();
        assert_eq!(
            web_rep.final_state,
            seadive_core::TaskState::Completed,
            "WEB_AUTODRAW_CAT failed: {:?}",
            web_rep.error
        );
    });
}

#[test]
fn provider_cli_lists_top_10_manages_custom_providers_and_fetches_models() {
    use seadive_intelligence::ListedModel;

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let work_dir = std::env::temp_dir().join(format!("seadive_provider_cli_{nanos}"));
    std::fs::create_dir_all(&work_dir).unwrap();
    let cfg_path = work_dir.join("config.toml");
    let cfg_str = cfg_path.to_string_lossy().into_owned();

    // 1. `provider list --json` returns the Top 10 popular presets.
    let list_cli = Cli::try_parse_from([
        "seadive", "--config", &cfg_str, "provider", "list", "--json",
    ])
    .expect("parse provider list");
    // Ensure fresh non-existent implicit config? Use save_config or let provider list work if config missing?
    // Wait: --config explicit missing fails `load_config`! So write an empty default config first!
    seadive_core::save_config(&cfg_path, &seadive_core::AppConfig::default()).unwrap();

    let mut list_out = Vec::new();
    run_cli(list_cli, |_| None, &mut list_out, false).expect("provider list succeeds");
    let providers: Vec<ProviderSummary> =
        serde_json::from_slice(&list_out).expect("valid ProviderSummary JSON");
    assert_eq!(providers.len(), 10);
    assert!(providers.iter().any(|p| p.id == "openai" && p.active));
    assert!(
        providers
            .iter()
            .any(|p| p.id == "ollama" && p.auth_optional)
    );

    // 2. Spawn a local loopback OpenAI-compatible server serving /v1/models and /v1/chat/completions.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
    let addr = listener.local_addr().expect("addr");
    std::thread::spawn(move || {
        for i in 0..2 {
            if let Ok((mut sock, _)) = listener.accept() {
                read_full_http_request(&mut sock);
                let body = if i == 0 {
                    serde_json::json!({
                        "object": "list",
                        "data": [
                            { "id": "local-qwen-14b", "owned_by": "local" },
                            { "id": "nomic-embed-text", "owned_by": "local" }
                        ]
                    })
                    .to_string()
                } else {
                    let plan_json = serde_json::json!({
                        "done": true,
                        "summary": "Waited via custom provider",
                        "steps": [ActionStep {
                            id: ActionId(1),
                            action: ActionKind::Wait { duration_ms: 5 },
                            timeout_ms: 1000,
                            verification: Default::default(),
                        }]
                    })
                    .to_string();
                    serde_json::json!({
                        "choices": [{ "message": { "content": plan_json } }]
                    })
                    .to_string()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes());
                let _ = sock.flush();
                let _ = sock.shutdown(Shutdown::Write);
            }
        }
    });

    // 3. `provider add` saves a custom provider and switches to it with `--use`.
    let custom_url = format!("http://{addr}/v1");
    let add_cli = Cli::try_parse_from([
        "seadive",
        "--config",
        &cfg_str,
        "provider",
        "add",
        "My Local Lab",
        "--base-url",
        &custom_url,
        "--model",
        "local-qwen-14b",
        "--no-auth",
        "--use",
    ])
    .expect("parse provider add");
    let mut add_out = Vec::new();
    run_cli(add_cli, |_| None, &mut add_out, false).expect("provider add succeeds");

    // 4. `provider list --json` now shows 11 entries with "My Local Lab" active.
    let list2_cli = Cli::try_parse_from([
        "seadive", "--config", &cfg_str, "provider", "list", "--json",
    ])
    .unwrap();
    let mut list2_out = Vec::new();
    run_cli(list2_cli, |_| None, &mut list2_out, false).unwrap();
    let providers2: Vec<ProviderSummary> = serde_json::from_slice(&list2_out).unwrap();
    assert_eq!(providers2.len(), 11);
    assert!(
        providers2
            .iter()
            .any(|p| p.name == "My Local Lab" && p.kind == "custom" && p.active)
    );

    // 5. `seadive models --json` queries the active custom provider's /v1/models cleanly.
    let models_cli =
        Cli::try_parse_from(["seadive", "--config", &cfg_str, "models", "--json"]).unwrap();
    let mut models_out = Vec::new();
    run_cli(models_cli, |_| None, &mut models_out, false).expect("models command succeeds");
    let listed: Vec<ListedModel> = serde_json::from_slice(&models_out).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, "local-qwen-14b");

    // 6. `seadive ask` runs against the saved custom local provider WITHOUT any API key!
    let data_dir_str = work_dir.join("data").to_string_lossy().into_owned();
    let ask_cli = Cli::try_parse_from([
        "seadive",
        "--config",
        &cfg_str,
        "--data-dir",
        &data_dir_str,
        "ask",
        "Wait briefly",
        "--cdp-port",
        "0",
        "--json",
    ])
    .unwrap();
    let mut ask_out = Vec::new();
    run_cli(ask_cli, |_| None, &mut ask_out, false).expect("local custom ask succeeds without key");
    let rep: AskReport = serde_json::from_slice(&ask_out).unwrap();
    assert_eq!(rep.final_state, Some(TaskState::Completed));

    // 7. `provider use groq --model llama-3.3-70b-versatile` switches preset, and `provider remove` deletes custom.
    let use_cli = Cli::try_parse_from([
        "seadive",
        "--config",
        &cfg_str,
        "provider",
        "use",
        "groq",
        "--model",
        "llama-3.3-70b-versatile",
    ])
    .unwrap();
    let mut use_out = Vec::new();
    run_cli(use_cli, |_| None, &mut use_out, false).expect("provider use groq succeeds");

    let rm_cli = Cli::try_parse_from([
        "seadive",
        "--config",
        &cfg_str,
        "provider",
        "remove",
        "My Local Lab",
    ])
    .unwrap();
    let mut rm_out = Vec::new();
    run_cli(rm_cli, |_| None, &mut rm_out, false).expect("provider remove succeeds");

    let loaded = seadive_core::load_config(
        Some(&cfg_path),
        true,
        |_| None,
        &seadive_core::CliOverrides::default(),
    )
    .unwrap();
    assert_eq!(loaded.config.intelligence.preset.as_deref(), Some("groq"));
    assert_eq!(
        loaded.config.intelligence.base_url,
        "https://api.groq.com/openai/v1"
    );
    assert_eq!(loaded.config.intelligence.model, "llama-3.3-70b-versatile");
    assert!(loaded.config.intelligence.custom_providers.is_empty());

    let _ = std::fs::remove_dir_all(work_dir);
}
