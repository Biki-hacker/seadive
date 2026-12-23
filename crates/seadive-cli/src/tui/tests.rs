use seadive_agent::AgentEvent;
use seadive_core::{ActionId, ActionKind, ActionStep, TaskState, VerificationSpec};
use seadive_runtime::TaskControl;
use seadive_session::format_user_error;

use super::*;

#[test]
fn tui_state_handles_voice_agent_and_approval_events() {
    let cfg = AppConfig::default();
    let mut state = TuiState::new(&cfg, Some("sk-test"), 9222, 10, true, ApprovalMode::Confirm);
    assert!(
        !state.credential_present,
        "API keys must never be accepted from non-keystore arguments/env"
    );
    assert!(state.vision_enabled);
    assert_eq!(state.approval_mode, ApprovalMode::Confirm);

    assert_eq!(state.cycle_approval_mode(), ApprovalMode::AutoUi);
    assert_eq!(state.cycle_approval_mode(), ApprovalMode::FullAuto);
    assert_eq!(state.cycle_approval_mode(), ApprovalMode::Guide);
    assert_eq!(state.cycle_approval_mode(), ApprovalMode::Confirm);

    let cmd = state.apply_event(UiEvent::VoiceTranscript {
        text: "Open Chrome".to_string(),
        audio_duration_ms: 1200,
        inference_ms: 180,
        load_ms: Some(900),
        hands_free_gen: None,
    });
    assert_eq!(cmd.as_deref(), Some("Open Chrome"));
    assert!(!state.transcribing);

    let silent = state.apply_event(UiEvent::VoiceSilence {
        audio_duration_ms: 800,
        inference_ms: 0,
        load_ms: None,
        hands_free_gen: None,
    });
    assert!(silent.is_none());
    assert_eq!(state.stage, "IDLE");

    let (tx, _rx) = mpsc::sync_channel(1);
    state.apply_event(UiEvent::ApprovalNeeded {
        step: Box::new(ActionStep {
            id: ActionId(1),
            action: ActionKind::TypeText {
                target: None,
                text: "Hello?".to_string(),
            },
            timeout_ms: 1000,
            verification: VerificationSpec::None,
        }),
        fingerprint: "abcdef1234567890".to_string(),
        responder: tx,
    });
    assert!(state.pending_approval.is_some());
    assert_eq!(state.stage, "AWAITING APPROVAL");

    state.apply_event(UiEvent::TaskFinished {
        final_state: TaskState::Completed,
        turns_executed: 2,
        summary: "Sent greeting".to_string(),
        error: None,
    });
    assert!(state.pending_approval.is_none());
    assert_eq!(state.stage, "COMPLETED");
    assert_eq!(state.turn_label, "2/10");

    // Continuation lines must stay strictly within max_width after accounting for 2-space indent.
    let wrapped = wrap_text(
        "Check file contents inside C:\\Users\\demo\\Workspace\\notes.txt",
        24,
    );
    assert!(wrapped.len() >= 2);
    assert!(
        wrapped.iter().all(|l| l.chars().count() <= 24),
        "{wrapped:?}"
    );

    record_command_history(&mut state.session, "first task");
    record_command_history(&mut state.session, "second task");
    recall_history_prev(&mut state.session);
    assert_eq!(state.input, "second task");
    recall_history_prev(&mut state.session);
    assert_eq!(state.input, "first task");
    recall_history_next(&mut state.session);
    assert_eq!(state.input, "second task");
    recall_history_next(&mut state.session);
    assert!(state.input.is_empty());

    assert!(format_user_error("HTTP 503 high demand").contains("temporarily busy"));
    assert!(format_user_error("provider authentication failed: HTTP 401").contains("config.toml"));
    // Bare screen coordinates must never trigger HTTP status error rewriting.
    let coord_err = "click failed at (429, 503) in window 401";
    assert_eq!(format_user_error(coord_err), coord_err);
}

#[test]
fn tui_mid_flight_steering_pauses_and_steers_existing_task() {
    let cfg = AppConfig::default();
    let mut state = TuiState::new(&cfg, Some("sk-test"), 9222, 10, true, ApprovalMode::Confirm);
    let ctrl = TaskControl::default();
    state.hands_free_enabled = true;
    state.hands_free_gen = 1;
    state.running_cancel = Some(ctrl.cancel_token().clone());
    state.running_control = Some(ctrl.clone());

    // Hands-free speech onset immediately pauses active execution.
    assert!(
        state
            .apply_event(UiEvent::HandsFreeSpeechStarted { generation: 1 })
            .is_none()
    );
    assert!(ctrl.is_paused());

    // Empty STT transcript after accidental cough resumes cleanly instead of freezing forever.
    assert!(
        state
            .apply_event(UiEvent::VoiceSilence {
                audio_duration_ms: 400,
                inference_ms: 10,
                load_ms: None,
                hands_free_gen: Some(1),
            })
            .is_none()
    );
    assert!(!ctrl.is_paused());

    // Spoken context steering while busy injects note into existing ctrl and returns None.
    let launch_new = state.apply_event(UiEvent::VoiceTranscript {
        text: "Save as PDF instead".to_string(),
        audio_duration_ms: 1000,
        inference_ms: 120,
        load_ms: None,
        hands_free_gen: Some(1),
    });
    assert!(
        launch_new.is_none(),
        "mid-flight steering must NOT launch a second parallel task"
    );
    assert_eq!(
        ctrl.drain_steering(),
        vec!["Save as PDF instead".to_string()]
    );

    // "stop" cancels the running task locally without extra tokens.
    assert!(state.apply_mid_flight_steering("stop"));
    assert!(ctrl.is_cancelled());

    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => Arc::new(r),
        Err(e) => panic!("failed building runtime: {e}"),
    };
    let (ev_tx, _ev_rx) = mpsc::channel();
    let ctrl2 = TaskControl::default();
    state.running_cancel = Some(ctrl2.cancel_token().clone());
    state.running_control = Some(ctrl2.clone());
    state.pending_approval = None;
    state.recording = None;

    // Empty Backspace and Alt+char must NOT pause an active task.
    assert!(!handle_key_event(
        KeyCode::Backspace,
        KeyModifiers::NONE,
        &rt,
        &mut state,
        &ev_tx,
    ));
    assert!(!ctrl2.is_paused());
    assert!(!handle_key_event(
        KeyCode::Char('x'),
        KeyModifiers::ALT,
        &rt,
        &mut state,
        &ev_tx,
    ));
    assert!(!ctrl2.is_paused());
    assert!(state.input.is_empty());

    // Typing into the prompt box pauses execution; clearing via Esc resumes it cleanly.
    assert!(!handle_key_event(
        KeyCode::Char('g'),
        KeyModifiers::NONE,
        &rt,
        &mut state,
        &ev_tx,
    ));
    assert!(ctrl2.is_paused());
    assert!(!handle_key_event(
        KeyCode::Esc,
        KeyModifiers::NONE,
        &rt,
        &mut state,
        &ev_tx,
    ));
    assert!(state.input.is_empty());
    assert!(!ctrl2.is_paused());

    // Typing and pressing Enter steers with context.
    assert!(!handle_key_event(
        KeyCode::Char('g'),
        KeyModifiers::NONE,
        &rt,
        &mut state,
        &ev_tx,
    ));
    assert!(!handle_key_event(
        KeyCode::Char('o'),
        KeyModifiers::NONE,
        &rt,
        &mut state,
        &ev_tx,
    ));
    assert!(!handle_key_event(
        KeyCode::Enter,
        KeyModifiers::NONE,
        &rt,
        &mut state,
        &ev_tx,
    ));
    assert!(state.input.is_empty());
    assert_eq!(ctrl2.drain_steering(), vec!["go".to_string()]);
}

#[test]
fn tui_sticky_overlay_persists_across_completion_until_dismissed() {
    let cfg = AppConfig::default();
    let mut state = TuiState::new(&cfg, Some("sk-test"), 9222, 10, true, ApprovalMode::Confirm);
    assert!(
        state
            .apply_event(UiEvent::Agent(AgentEvent::OverlayUpdated { active: true }))
            .is_none()
    );
    assert!(state.sticky_overlay_active);

    state.apply_event(UiEvent::TaskFinished {
        final_state: TaskState::Completed,
        turns_executed: 1,
        summary: "Annotated".to_string(),
        error: None,
    });
    assert!(state.sticky_overlay_active);

    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => Arc::new(r),
        Err(e) => panic!("failed building runtime: {e}"),
    };
    let (ev_tx, _ev_rx) = mpsc::channel();
    let quit = handle_key_event(KeyCode::Esc, KeyModifiers::NONE, &rt, &mut state, &ev_tx);
    assert!(!quit);
    assert!(!state.sticky_overlay_active);

    let _ = state.apply_event(UiEvent::Agent(AgentEvent::OverlayUpdated { active: true }));
    let quit_f8 = handle_key_event(KeyCode::F(8), KeyModifiers::NONE, &rt, &mut state, &ev_tx);
    assert!(!quit_f8);
    assert!(!state.sticky_overlay_active);
}

#[test]
fn voice_model_ready_clears_preload_busy_flags() {
    let cfg = AppConfig::default();
    let mut state = TuiState::new(&cfg, Some("sk-test"), 9222, 10, true, ApprovalMode::Confirm);
    state.transcribing = true;
    state.downloading_stt = true;
    state.stt_loading = true;
    assert!(state.is_busy());
    assert!(
        state
            .apply_event(UiEvent::VoiceModelReady(PathBuf::from(
                "C:/models/moonshine-medium-streaming-en"
            )))
            .is_none()
    );
    assert!(!state.transcribing);
    assert!(!state.downloading_stt);
    assert!(!state.stt_loading);
    assert!(!state.is_busy());
    assert_eq!(state.stage, "IDLE");
}

#[test]
fn tui_provider_modal_adds_custom_provider_filters_models_and_activates_selection() {
    let nanos = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_nanos(),
        Err(e) => panic!("clock error: {e}"),
    };
    let dir = std::env::temp_dir().join(format!("seadive_tui_provider_{nanos}"));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        panic!("failed creating temp dir: {e}");
    }
    let cfg_path = dir.join("config.toml");

    let cfg = AppConfig::default();
    let mut state = TuiState::new(&cfg, Some("sk-test"), 9222, 10, true, ApprovalMode::Confirm)
        .with_runtime_env(Some(cfg_path.clone()), HashMap::new());
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => Arc::new(r),
        Err(e) => panic!("failed building runtime: {e}"),
    };
    let (ev_tx, _ev_rx) = mpsc::channel();

    assert!(!handle_key_event(
        KeyCode::F(9),
        KeyModifiers::NONE,
        &rt,
        &mut state,
        &ev_tx,
    ));
    assert!(state.provider_modal.is_some());

    assert!(!handle_key_event(
        KeyCode::Char('a'),
        KeyModifiers::NONE,
        &rt,
        &mut state,
        &ev_tx,
    ));
    for ch in "Local LM".chars() {
        let _ = handle_key_event(
            KeyCode::Char(ch),
            KeyModifiers::NONE,
            &rt,
            &mut state,
            &ev_tx,
        );
    }
    let _ = handle_key_event(KeyCode::Tab, KeyModifiers::NONE, &rt, &mut state, &ev_tx);
    for ch in "http://127.0.0.1:1234/v1".chars() {
        let _ = handle_key_event(
            KeyCode::Char(ch),
            KeyModifiers::NONE,
            &rt,
            &mut state,
            &ev_tx,
        );
    }
    let _ = handle_key_event(KeyCode::Enter, KeyModifiers::NONE, &rt, &mut state, &ev_tx);
    assert_eq!(state.active_config.intelligence.custom_providers.len(), 1);
    assert_eq!(
        state.active_config.intelligence.custom_providers[0].name,
        "Local LM"
    );
    assert!(state.active_config.intelligence.custom_providers[0].auth_optional);

    let req_id = state.provider_fetch_seq;
    let _ = state.apply_event(UiEvent::ProviderModelsLoaded {
        request_id: req_id,
        models: Ok(vec![
            ListedModel {
                id: "llama-3.2-3b".to_string(),
                display_name: None,
                context_length: Some(8192),
                supports_vision: Some(false),
                owned_by: None,
            },
            ListedModel {
                id: "qwen2.5-coder-7b".to_string(),
                display_name: None,
                context_length: Some(32768),
                supports_vision: Some(false),
                owned_by: None,
            },
        ]),
    });

    for ch in "qwen".chars() {
        let _ = handle_key_event(
            KeyCode::Char(ch),
            KeyModifiers::NONE,
            &rt,
            &mut state,
            &ev_tx,
        );
    }
    let _ = handle_key_event(KeyCode::Enter, KeyModifiers::NONE, &rt, &mut state, &ev_tx);

    assert!(state.provider_modal.is_none());
    assert_eq!(state.provider_label, "Local LM");
    assert_eq!(state.model, "qwen2.5-coder-7b");
    assert_eq!(state.base_url, "http://127.0.0.1:1234/v1");
    assert_eq!(state.active_config.intelligence.model, "qwen2.5-coder-7b");

    let reloaded = match seadive_core::load_config(
        Some(&cfg_path),
        true,
        |_| None,
        &seadive_core::CliOverrides::default(),
    ) {
        Ok(r) => r,
        Err(e) => panic!("persisted TUI config failed to load: {e}"),
    };
    assert_eq!(reloaded.config.intelligence.model, "qwen2.5-coder-7b");
    assert_eq!(reloaded.config.intelligence.custom_providers.len(), 1);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn hands_free_notch_actions_control_mute_pause_stop_type_and_display_text() {
    use seadive_windows::{NotchAction, NotchStatus};

    let cfg = AppConfig::default();
    let mut state = TuiState::new(&cfg, Some("sk-test"), 9222, 10, true, ApprovalMode::Confirm);
    state.hands_free_enabled = true;
    state.hands_free_gen = 1;

    // Mute ignores buffered voice transcripts even during an active task.
    assert!(
        state
            .apply_event(UiEvent::Notch(NotchAction::ToggleMute))
            .is_none()
    );
    assert!(state.hands_free_muted);
    assert_eq!(state.notch_status, NotchStatus::Muted);
    assert!(
        state
            .apply_event(UiEvent::VoiceTranscript {
                text: "stale utterance".to_string(),
                audio_duration_ms: 500,
                inference_ms: 40,
                load_ms: None,
                hands_free_gen: Some(1),
            })
            .is_none()
    );

    // Explicit Type submission bypasses mic mute and returns the command to launch.
    let typed = state.apply_event(UiEvent::Notch(NotchAction::SubmitText(
        "Open Notepad".to_string(),
    )));
    assert_eq!(typed.as_deref(), Some("Open Notepad"));

    // Active task + user Pause: VoiceSilence must NOT auto-resume a user-paused task.
    let ctrl = TaskControl::default();
    state.running_cancel = Some(ctrl.cancel_token().clone());
    state.running_control = Some(ctrl.clone());
    assert!(
        state
            .apply_event(UiEvent::Notch(NotchAction::TogglePause))
            .is_none()
    );
    assert!(state.hands_free_paused);
    assert!(ctrl.is_paused());
    assert_eq!(state.notch_status, NotchStatus::Paused);
    assert!(
        state
            .apply_event(UiEvent::VoiceTranscript {
                text: "buffered during pause".to_string(),
                audio_duration_ms: 400,
                inference_ms: 15,
                load_ms: None,
                hands_free_gen: Some(1),
            })
            .is_none()
    );
    assert!(ctrl.drain_steering().is_empty());
    assert!(
        state
            .apply_event(UiEvent::VoiceSilence {
                audio_duration_ms: 300,
                inference_ms: 10,
                load_ms: None,
                hands_free_gen: Some(1),
            })
            .is_none()
    );
    assert!(ctrl.is_paused());

    // Toggle Pause again resumes active task.
    assert!(
        state
            .apply_event(UiEvent::Notch(NotchAction::TogglePause))
            .is_none()
    );
    assert!(!state.hands_free_paused);
    assert!(!ctrl.is_paused());

    // Voice auto-pause followed by Mute resumes task cleanly so it doesn't freeze forever.
    state.hands_free_muted = false;
    assert!(
        state
            .apply_event(UiEvent::HandsFreeSpeechStarted { generation: 1 })
            .is_none()
    );
    assert!(ctrl.is_paused());
    assert!(
        state
            .apply_event(UiEvent::Notch(NotchAction::ToggleMute))
            .is_none()
    );
    assert!(state.hands_free_muted);
    assert!(!ctrl.is_paused());

    // Planned display_text preserves Muted status while muted.
    assert!(
        state
            .apply_event(UiEvent::Agent(AgentEvent::Planned {
                turn: 1,
                done: true,
                summary: "Internal summary: opened Notepad hwnd=123".to_string(),
                display_text: Some("All set! Notepad is open.".to_string()),
                step_count: 1,
                model_latency_ms: 120,
            }))
            .is_none()
    );
    assert_eq!(state.notch_text, "All set! Notepad is open.");
    assert_eq!(state.notch_status, NotchStatus::Muted);
    assert!(
        state
            .apply_event(UiEvent::TaskFinished {
                final_state: TaskState::Completed,
                turns_executed: 1,
                summary: "Internal summary: opened Notepad hwnd=123".to_string(),
                error: None,
            })
            .is_none()
    );
    assert_eq!(state.notch_text, "All set! Notepad is open.");

    // Stop while a task is running cancels the task but keeps Hands-Free ON.
    let ctrl2 = TaskControl::default();
    state.running_cancel = Some(ctrl2.cancel_token().clone());
    state.running_control = Some(ctrl2.clone());
    assert!(
        state
            .apply_event(UiEvent::Notch(NotchAction::Stop))
            .is_none()
    );
    assert!(ctrl2.is_cancelled());
    assert!(state.hands_free_enabled);

    // Stop while idle turns Hands-Free OFF and ignores subsequent late Notch/Speech events.
    state.running_cancel = None;
    state.running_control = None;
    state.hands_free_paused = true;
    assert!(
        state
            .apply_event(UiEvent::Notch(NotchAction::Stop))
            .is_none()
    );
    assert!(!state.hands_free_enabled);
    assert!(!state.hands_free_muted);
    assert!(!state.hands_free_paused);
}

#[test]
fn onboarding_modal_opens_with_f1_navigates_steps_and_skips()
-> Result<(), Box<dyn std::error::Error>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let rt = Arc::new(rt);
    let (tx, _rx) = mpsc::channel();
    let cfg = AppConfig::default();
    let mut state = TuiState::new(&cfg, None, 9222, 0, true, ApprovalMode::Confirm);

    assert!(state.provider_modal.is_none());
    handle_key_event(KeyCode::F(1), KeyModifiers::NONE, &rt, &mut state, &tx);
    assert!(matches!(
        state.provider_modal,
        Some(ProviderModalView::Onboarding { step: 0, .. })
    ));

    // Pick Guide mode on step 0, advance to provider selection, then back and skip.
    handle_key_event(KeyCode::Char('3'), KeyModifiers::NONE, &rt, &mut state, &tx);
    assert_eq!(state.session.approval_mode, ApprovalMode::Guide);

    handle_key_event(KeyCode::Enter, KeyModifiers::NONE, &rt, &mut state, &tx);
    assert!(matches!(
        state.provider_modal,
        Some(ProviderModalView::Onboarding { step: 1, .. })
    ));

    handle_key_event(KeyCode::Enter, KeyModifiers::NONE, &rt, &mut state, &tx);
    assert!(matches!(
        state.provider_modal,
        Some(ProviderModalView::Onboarding { step: 2, .. })
    ));

    handle_key_event(KeyCode::Esc, KeyModifiers::NONE, &rt, &mut state, &tx);
    handle_key_event(KeyCode::Esc, KeyModifiers::NONE, &rt, &mut state, &tx);
    handle_key_event(KeyCode::Esc, KeyModifiers::NONE, &rt, &mut state, &tx);
    assert!(state.provider_modal.is_none());
    Ok(())
}

#[test]
fn f3_opens_settings_modal_and_persists_approval_mode() -> Result<(), Box<dyn std::error::Error>> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seadive_tui_f3_settings_{nanos}"));
    std::fs::create_dir_all(&dir)?;
    let cfg_path = dir.join("config.toml");

    let rt = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?,
    );
    let (tx, _rx) = mpsc::channel();
    let cfg = AppConfig::default();
    let mut state = TuiState::new(&cfg, Some("sk-test"), 9222, 0, true, ApprovalMode::Confirm)
        .with_runtime_env(Some(cfg_path.clone()), HashMap::new());

    handle_key_event(KeyCode::F(3), KeyModifiers::NONE, &rt, &mut state, &tx);
    assert!(matches!(
        state.provider_modal,
        Some(ProviderModalView::Settings { selected: 0 })
    ));

    // Advance Approval Mode from Confirm -> AutoUi and verify it persisted to config.toml.
    handle_key_event(KeyCode::Right, KeyModifiers::NONE, &rt, &mut state, &tx);
    assert_eq!(state.session.approval_mode, ApprovalMode::AutoUi);
    let reloaded = seadive_core::load_config(
        Some(&cfg_path),
        true,
        |_| None,
        &seadive_core::CliOverrides::default(),
    )?;
    assert_eq!(
        seadive_session::resolve_saved_approval_mode(&reloaded.config),
        ApprovalMode::AutoUi
    );

    handle_key_event(KeyCode::Esc, KeyModifiers::NONE, &rt, &mut state, &tx);
    assert!(state.provider_modal.is_none());
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn tui_manage_keys_supports_add_rename_reorder_toggle_guard_and_delete()
-> Result<(), Box<dyn std::error::Error>> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seadive_tui_multikey_{nanos}"));
    std::fs::create_dir_all(&dir)?;
    let cfg_path = dir.join("config.toml");

    let rt = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?,
    );
    let (tx, _rx) = mpsc::channel();
    let cfg = AppConfig::default();
    let mut state = TuiState::new(&cfg, None, 9222, 0, true, ApprovalMode::Confirm)
        .with_runtime_env(Some(cfg_path.clone()), HashMap::new());
    let keys_path =
        seadive_session::resolve_keys_path(Some(&cfg_path)).ok_or("missing keys path")?;

    // Open Providers -> [K] on OpenAI -> starts directly in Add mode since 0 keys saved.
    handle_key_event(KeyCode::F(9), KeyModifiers::NONE, &rt, &mut state, &tx);
    handle_key_event(KeyCode::Char('k'), KeyModifiers::NONE, &rt, &mut state, &tx);
    for ch in "sk-primary-11111".chars() {
        handle_key_event(KeyCode::Char(ch), KeyModifiers::NONE, &rt, &mut state, &tx);
    }
    handle_key_event(KeyCode::Enter, KeyModifiers::NONE, &rt, &mut state, &tx);
    assert!(state.session.credential_present);

    // Attempting to disable the sole enabled key must keep it enabled and show an error.
    handle_key_event(KeyCode::Char(' '), KeyModifiers::NONE, &rt, &mut state, &tx);
    let listed = seadive_session::list_provider_keys(&keys_path, "Seadive/OpenAI/api_key")?;
    assert_eq!(listed.len(), 1);
    assert!(listed[0].enabled);
    assert!(matches!(
        &state.provider_modal,
        Some(ProviderModalView::ManageKeys { error: Some(_), .. })
    ));

    // Add a second named key: [A] -> label "Backup" -> Tab -> secret -> Enter.
    handle_key_event(KeyCode::Char('a'), KeyModifiers::NONE, &rt, &mut state, &tx);
    for ch in "Backup".chars() {
        handle_key_event(KeyCode::Char(ch), KeyModifiers::NONE, &rt, &mut state, &tx);
    }
    handle_key_event(KeyCode::Tab, KeyModifiers::NONE, &rt, &mut state, &tx);
    for ch in "sk-backup-22222".chars() {
        handle_key_event(KeyCode::Char(ch), KeyModifiers::NONE, &rt, &mut state, &tx);
    }
    handle_key_event(KeyCode::Enter, KeyModifiers::NONE, &rt, &mut state, &tx);
    let listed2 = seadive_session::list_provider_keys(&keys_path, "Seadive/OpenAI/api_key")?;
    assert_eq!(listed2.len(), 2);
    assert_eq!(listed2[1].name, "Backup");

    // Move Backup up to #1 with [U], then disable it with [E], then rename it with [R].
    handle_key_event(KeyCode::Char('u'), KeyModifiers::NONE, &rt, &mut state, &tx);
    assert_eq!(
        seadive_session::list_provider_keys(&keys_path, "Seadive/OpenAI/api_key")?[0].name,
        "Backup"
    );
    handle_key_event(KeyCode::Char('e'), KeyModifiers::NONE, &rt, &mut state, &tx);
    let after_toggle = seadive_session::list_provider_keys(&keys_path, "Seadive/OpenAI/api_key")?;
    assert!(!after_toggle[0].enabled);
    assert!(after_toggle[1].enabled);

    handle_key_event(KeyCode::Char('r'), KeyModifiers::NONE, &rt, &mut state, &tx);
    for _ in 0..6 {
        handle_key_event(KeyCode::Backspace, KeyModifiers::NONE, &rt, &mut state, &tx);
    }
    for ch in "Fallback".chars() {
        handle_key_event(KeyCode::Char(ch), KeyModifiers::NONE, &rt, &mut state, &tx);
    }
    handle_key_event(KeyCode::Enter, KeyModifiers::NONE, &rt, &mut state, &tx);
    assert_eq!(
        seadive_session::list_provider_keys(&keys_path, "Seadive/OpenAI/api_key")?[0].name,
        "Fallback"
    );

    // Delete Fallback with [D] -> [Y].
    handle_key_event(KeyCode::Char('d'), KeyModifiers::NONE, &rt, &mut state, &tx);
    handle_key_event(KeyCode::Char('y'), KeyModifiers::NONE, &rt, &mut state, &tx);
    let final_keys = seadive_session::list_provider_keys(&keys_path, "Seadive/OpenAI/api_key")?;
    assert_eq!(final_keys.len(), 1);
    assert_eq!(final_keys[0].name, "Key 1");

    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

fn render_modal_text(
    state: &TuiState,
    width: u16,
    height: u16,
) -> Result<String, Box<dyn std::error::Error>> {
    let backend = ratatui::backend::TestBackend::new(width, height);
    let mut terminal = ratatui::Terminal::new(backend)?;
    terminal.draw(|f| {
        if let Some(modal) = state.provider_modal.as_ref() {
            super::modal::draw_provider_modal(f, f.area(), state, modal);
        }
    })?;
    let buf = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    Ok(out)
}

#[test]
fn settings_modal_lists_local_components_and_shifts_update_rows()
-> Result<(), Box<dyn std::error::Error>> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seadive_tui_settings_local_{nanos}"));
    std::fs::create_dir_all(&dir)?;
    let cfg_path = dir.join("config.toml");

    let rt = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?,
    );
    let (tx, _rx) = mpsc::channel();
    let cfg = AppConfig::default();
    let mut state = TuiState::new(&cfg, Some("sk-test"), 9222, 0, true, ApprovalMode::Confirm)
        .with_runtime_env(Some(cfg_path), HashMap::new());
    let initial_auto = state.session.active_config.preferences.auto_check_updates;

    handle_key_event(KeyCode::F(3), KeyModifiers::NONE, &rt, &mut state, &tx);
    let screen = render_modal_text(&state, 120, 32)?;
    assert!(screen.contains("Moonshine STT (CPU)"));
    assert!(screen.contains("Windows OCR"));
    assert!(screen.contains("Built-in (no download)"));
    assert!(screen.contains("Icon Detection ONNX"));

    // Move to row 10 (Auto-check Updates) after Moonshine (7), Windows OCR (8), Icon ONNX (9).
    for _ in 0..10 {
        handle_key_event(KeyCode::Down, KeyModifiers::NONE, &rt, &mut state, &tx);
    }
    assert!(matches!(
        state.provider_modal,
        Some(ProviderModalView::Settings { selected: 10 })
    ));
    handle_key_event(KeyCode::Right, KeyModifiers::NONE, &rt, &mut state, &tx);
    assert_eq!(
        state.session.active_config.preferences.auto_check_updates,
        !initial_auto
    );

    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn onboarding_step3_renders_local_components_and_guards_typing()
-> Result<(), Box<dyn std::error::Error>> {
    let rt = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?,
    );
    let (tx, _rx) = mpsc::channel();
    let cfg = AppConfig::default();
    let mut state = TuiState::new(&cfg, None, 9222, 0, true, ApprovalMode::Confirm);

    handle_key_event(KeyCode::F(1), KeyModifiers::NONE, &rt, &mut state, &tx);
    handle_key_event(KeyCode::Enter, KeyModifiers::NONE, &rt, &mut state, &tx);
    handle_key_event(KeyCode::Enter, KeyModifiers::NONE, &rt, &mut state, &tx);

    let screen = render_modal_text(&state, 130, 34)?;
    assert!(screen.contains("Windows OCR (built-in text grounding)"));
    assert!(screen.contains("Reads on-screen text with no download needed."));
    assert!(screen.contains("Moonshine Medium STT (offline CPU voice)"));
    assert!(screen.contains("Required for voice commands."));
    assert!(screen.contains("Icon Detection ONNX (Set-of-Marks)"));
    assert!(screen.contains("Recommended for smoother operations."));

    let before_model = match &state.provider_modal {
        Some(ProviderModalView::Onboarding { model_id, .. }) => model_id.clone(),
        _ => return Err("expected onboarding step 2".into()),
    };

    // Built-in provider has 2 input fields (0=API Key, 1=Model ID); 2=Moonshine, 3=Icon ONNX.
    handle_key_event(KeyCode::Tab, KeyModifiers::NONE, &rt, &mut state, &tx);
    handle_key_event(KeyCode::Tab, KeyModifiers::NONE, &rt, &mut state, &tx);
    assert!(matches!(
        state.provider_modal,
        Some(ProviderModalView::Onboarding {
            step: 2,
            active_field: 2,
            ..
        })
    ));
    handle_key_event(KeyCode::Char('x'), KeyModifiers::NONE, &rt, &mut state, &tx);
    handle_key_event(KeyCode::Backspace, KeyModifiers::NONE, &rt, &mut state, &tx);

    handle_key_event(KeyCode::Tab, KeyModifiers::NONE, &rt, &mut state, &tx);
    assert!(matches!(
        state.provider_modal,
        Some(ProviderModalView::Onboarding {
            step: 2,
            active_field: 3,
            ..
        })
    ));
    handle_key_event(KeyCode::Char('y'), KeyModifiers::NONE, &rt, &mut state, &tx);
    handle_key_event(KeyCode::Backspace, KeyModifiers::NONE, &rt, &mut state, &tx);

    let after_model = match &state.provider_modal {
        Some(ProviderModalView::Onboarding { model_id, .. }) => model_id.clone(),
        _ => return Err("expected onboarding step 2".into()),
    };
    assert_eq!(after_model, before_model);

    // Tab wraps back to field 0 (API Key).
    handle_key_event(KeyCode::Tab, KeyModifiers::NONE, &rt, &mut state, &tx);
    assert!(matches!(
        state.provider_modal,
        Some(ProviderModalView::Onboarding {
            step: 2,
            active_field: 0,
            ..
        })
    ));
    Ok(())
}
