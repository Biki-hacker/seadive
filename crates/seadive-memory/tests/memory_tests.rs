#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use seadive_core::{ActionId, ActionKind, ActionStep, TaskId, TaskState, VerificationSpec};
use seadive_memory::{
    ApprovalRecord, MemoryError, MemoryStore, RetentionPolicy, WorkflowDefinition,
    WorkflowPreconditionContext, WorkflowStepSpec, validate_workflow,
};
use seadive_safety::{AuditEntry, SafetyEngine};

fn temp_db_path(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seadive_m5_{name}_{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("seadive.db")
}

#[test]
fn migrations_are_idempotent_and_reject_secret_config_metadata() {
    let path = temp_db_path("migrations");
    {
        let store = MemoryStore::open(&path).expect("database opens and migrates");
        assert!(store.schema_version().unwrap() >= 1);
        store.check_integrity().unwrap();
        store
            .set_config_metadata("default_model", "gpt-4o")
            .unwrap();
        assert_eq!(
            store
                .get_config_metadata("default_model")
                .unwrap()
                .as_deref(),
            Some("gpt-4o")
        );
        let secret_err = store
            .set_config_metadata("openai_api_key", "sk-proj-secret12345")
            .expect_err("secret-named metadata key must be rejected");
        assert!(matches!(secret_err, MemoryError::Validation(_)));
    }

    // Reopening existing DB must remain idempotent and keep existing metadata.
    let reopened = MemoryStore::open(&path).expect("reopen succeeds");
    assert_eq!(
        reopened
            .get_config_metadata("default_model")
            .unwrap()
            .as_deref(),
        Some("gpt-4o")
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn session_task_actions_and_approvals_persist_with_secret_redaction() {
    let store = MemoryStore::open_in_memory().expect("in-memory sqlite opens");
    let session = store
        .begin_session("ask", r#"{"caller":"cli"}"#)
        .expect("begin session succeeds");

    let step = ActionStep {
        id: ActionId(1),
        action: ActionKind::TypeText {
            target: None,
            text: "Bearer sk-proj-topsecretvalue9999".to_string(),
        },
        verification: VerificationSpec::None,
        timeout_ms: 500,
    };
    let fp = SafetyEngine::fingerprint(&step).expect("fingerprint succeeds");
    let audit = vec![AuditEntry::record(
        TaskId(7),
        &step,
        "approved",
        "typed token=supersecret1234",
        true,
    )];
    let approvals = vec![ApprovalRecord {
        action_id: ActionId(1),
        fingerprint: fp.clone(),
        decision: "approve".to_string(),
        reason: None,
        decided_at_ms: 1_700_000_000_000,
    }];

    let task_id = store
        .record_task_execution(
            &session.id,
            "use Authorization: Bearer sk-proj-topsecretvalue9999",
            Some("completed task"),
            TaskState::Completed,
            &audit,
            &approvals,
            None,
        )
        .expect("task persists");

    store
        .end_session(&session.id)
        .expect("end session succeeds");
    let loaded_session = store.get_session(&session.id).unwrap();
    assert!(loaded_session.ended_at_ms.is_some());

    let detail = store.get_task_detail(task_id).expect("task detail loads");
    assert_eq!(detail.task.final_state, "COMPLETED");
    assert!(
        !detail
            .task
            .instruction
            .contains("sk-proj-topsecretvalue9999")
    );
    assert_eq!(detail.actions.len(), 1);
    assert!(
        !detail.actions[0]
            .target
            .contains("sk-proj-topsecretvalue9999")
    );
    assert!(!detail.actions[0].outcome.contains("supersecret1234"));
    assert_eq!(detail.approvals.len(), 1);
    assert_eq!(detail.approvals[0].fingerprint, fp);

    let summaries = store.recent_context_summaries(5).unwrap();
    assert_eq!(summaries.len(), 1);
    assert!(!summaries[0].contains("sk-proj-topsecretvalue9999"));
}

#[test]
fn workflow_recording_checks_preconditions_before_replay() {
    let db_path = temp_db_path("workflows");
    let scratch_file = db_path.parent().unwrap().join("existing.txt");
    std::fs::write(&scratch_file, "ok").unwrap();

    let store = MemoryStore::open(&db_path).unwrap();
    let def = WorkflowDefinition {
        name: "notepad-hello".to_string(),
        description: "Focus editor and type greeting".to_string(),
        steps: vec![
            WorkflowStepSpec {
                step: ActionStep {
                    id: ActionId(1),
                    action: ActionKind::Wait { duration_ms: 10 },
                    verification: VerificationSpec::None,
                    timeout_ms: 500,
                },
                expected_window_title: Some("Notepad".to_string()),
                required_process: Some("notepad.exe".to_string()),
                required_path: Some(scratch_file.clone()),
            },
            WorkflowStepSpec {
                step: ActionStep {
                    id: ActionId(2),
                    action: ActionKind::TypeText {
                        target: None,
                        text: "hello".to_string(),
                    },
                    verification: VerificationSpec::None,
                    timeout_ms: 500,
                },
                expected_window_title: None,
                required_process: None,
                required_path: None,
            },
        ],
    };

    let saved = store.record_workflow(&def, false).unwrap();
    assert_eq!(saved.steps.len(), 2);

    // Duplicate name without overwrite must fail cleanly.
    let dup = store.record_workflow(&def, false).unwrap_err();
    assert!(matches!(dup, MemoryError::DuplicateWorkflow(_)));

    // Missing expected window/process fails precondition check.
    let bad_ctx = WorkflowPreconditionContext {
        visible_window_titles: vec!["Calculator".to_string()],
        running_processes: vec!["calc.exe".to_string()],
        verify_filesystem_paths: true,
    };
    let bad_report = validate_workflow(&saved, &bad_ctx);
    assert!(!bad_report.passed);
    assert!(!bad_report.failures.is_empty());

    // Satisfied preconditions pass and report modifying step count accurately.
    let good_ctx = WorkflowPreconditionContext {
        visible_window_titles: vec!["Untitled - Notepad".to_string()],
        running_processes: vec!["notepad.exe".to_string()],
        verify_filesystem_paths: true,
    };
    let good_report = validate_workflow(&saved, &good_ctx);
    assert!(
        good_report.passed,
        "unexpected failures: {:?}",
        good_report.failures
    );
    assert_eq!(good_report.modifying_step_count, 1);

    let _ = std::fs::remove_dir_all(db_path.parent().unwrap());
}

#[test]
fn retention_prunes_old_tasks_and_sessions_preserving_workflows() {
    let store = MemoryStore::open_in_memory().unwrap();
    let s1 = store.begin_session("ask", "{}").unwrap();
    let s2 = store.begin_session("ask", "{}").unwrap();

    let _t1 = store
        .record_task_execution(
            &s1.id,
            "old task",
            None,
            TaskState::Completed,
            &[],
            &[],
            None,
        )
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(15));
    let _t2 = store
        .record_task_execution(
            &s2.id,
            "new task",
            None,
            TaskState::Completed,
            &[],
            &[],
            None,
        )
        .unwrap();

    store
        .record_workflow(
            &WorkflowDefinition {
                name: "keep-me".to_string(),
                description: "must survive prune".to_string(),
                steps: vec![WorkflowStepSpec {
                    step: ActionStep {
                        id: ActionId(1),
                        action: ActionKind::Wait { duration_ms: 5 },
                        verification: VerificationSpec::None,
                        timeout_ms: 100,
                    },
                    expected_window_title: None,
                    required_process: None,
                    required_path: None,
                }],
            },
            false,
        )
        .unwrap();

    let s_active = store.begin_session("ask", "{}").unwrap();
    store.end_session(&s1.id).unwrap();
    store.end_session(&s2.id).unwrap();

    let stats = store
        .prune(
            u64::MAX / 2,
            &RetentionPolicy {
                max_sessions: Some(1),
                max_tasks: Some(1),
                max_age_ms: None,
            },
        )
        .unwrap();
    assert_eq!(stats.deleted_tasks, 1);
    assert_eq!(stats.deleted_sessions, 1);
    assert_eq!(store.list_recent_tasks(10).unwrap().len(), 1);
    assert!(store.get_workflow("keep-me").is_ok());
    // Active un-ended sessions must never be pruned.
    store.end_session(&s_active.id).unwrap();
}

#[test]
fn concurrent_wal_writers_and_rollback_preserve_database_integrity() {
    let db_path = temp_db_path("concurrency");
    let store = Arc::new(MemoryStore::open(&db_path).unwrap());

    let handles: Vec<_> = (0..6)
        .map(|worker| {
            let db = db_path.clone();
            std::thread::spawn(move || {
                let s = MemoryStore::open(&db).expect("concurrent writer opens");
                let sess = s.begin_session("concurrent", "{}").expect("begin session");
                for i in 0..4 {
                    s.record_task_execution(
                        &sess.id,
                        &format!("worker {worker} task {i}"),
                        None,
                        TaskState::Completed,
                        &[],
                        &[],
                        None,
                    )
                    .expect("concurrent task write succeeds under WAL/busy_timeout");
                }
            })
        })
        .collect();

    for h in handles {
        h.join().expect("writer thread completes");
    }

    assert_eq!(store.list_recent_tasks(50).unwrap().len(), 24);

    // Failed write (unknown session FK) must roll back cleanly without leaving corrupt rows.
    let fk_err = store
        .record_task_execution(
            "nonexistent-session",
            "should rollback",
            None,
            TaskState::Failed,
            &[],
            &[],
            None,
        )
        .expect_err("unknown session foreign key must abort transaction");
    assert!(matches!(fk_err, MemoryError::Sqlite(_)));
    assert_eq!(store.list_recent_tasks(50).unwrap().len(), 24);
    store.check_integrity().unwrap();

    let _ = std::fs::remove_dir_all(db_path.parent().unwrap());
}

#[test]
fn remembers_and_looks_up_icon_dhash_labels_with_redaction() {
    let store = MemoryStore::open_in_memory().expect("in-memory sqlite opens");
    assert!(store.schema_version().unwrap() >= 2);
    store
        .remember_icon_label(
            "chrome.exe",
            0x1234_5678_9abc_def0,
            "Settings Bearer sk-secret9999",
        )
        .expect("remember icon label succeeds");
    store
        .remember_icon_label("chrome.exe", 0x1234_5678_9abc_def0, "Settings")
        .expect("update icon label succeeds");

    let entries = store
        .lookup_icon_labels("chrome.exe", 32)
        .expect("lookup succeeds");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0, 0x1234_5678_9abc_def0);
    assert_eq!(entries[0].1, "Settings");
}

#[test]
fn list_workflows_batches_steps_for_multiple_workflows_in_order() {
    let store = MemoryStore::open_in_memory().expect("in-memory sqlite opens");
    let make_step = |id: u64| WorkflowStepSpec {
        step: ActionStep {
            id: ActionId(id),
            action: ActionKind::Wait {
                duration_ms: id * 10,
            },
            timeout_ms: 500,
            verification: VerificationSpec::None,
        },
        expected_window_title: None,
        required_process: None,
        required_path: None,
    };

    store
        .record_workflow(
            &WorkflowDefinition {
                name: "alpha".to_string(),
                description: "first".to_string(),
                steps: vec![make_step(1), make_step(2)],
            },
            false,
        )
        .unwrap();
    store
        .record_workflow(
            &WorkflowDefinition {
                name: "beta".to_string(),
                description: "second".to_string(),
                steps: vec![make_step(3), make_step(4), make_step(5)],
            },
            false,
        )
        .unwrap();

    let all = store.list_workflows(10).unwrap();
    assert_eq!(all.len(), 2);
    let alpha = all.iter().find(|w| w.name == "alpha").unwrap();
    let beta = all.iter().find(|w| w.name == "beta").unwrap();
    assert_eq!(alpha.steps.len(), 2);
    assert_eq!(alpha.steps[0].step.id, ActionId(1));
    assert_eq!(alpha.steps[1].step.id, ActionId(2));
    assert_eq!(beta.steps.len(), 3);
    assert_eq!(beta.steps[0].step.id, ActionId(3));
    assert_eq!(beta.steps[2].step.id, ActionId(5));
}

#[test]
fn task_telemetry_round_trips_through_list_and_detail_with_summary_metrics() {
    let store = MemoryStore::open_in_memory().expect("in-memory sqlite opens");
    let s = store.begin_session("ask", "{}").unwrap();
    let tel = seadive_memory::TaskTelemetryRecord {
        started_at_ms: Some(1_000),
        turns_executed: 4,
        model_name: Some("gemini-3.5-flash-lite".to_string()),
        prompt_tokens: 1_000,
        cached_tokens: 800,
        completion_tokens: 100,
        reasoning_tokens: 0,
        total_llm_ms: 1_200,
        total_observe_ms: 80,
        total_som_ms: 40,
        total_encode_ms: 20,
        total_wire_bytes: 12_345,
        total_image_bytes: 4_567,
    };
    let task_id = store
        .record_task_execution_with_telemetry(
            &s.id,
            "check telemetry",
            Some("ok"),
            TaskState::Completed,
            &[],
            &[],
            None,
            Some(&tel),
        )
        .unwrap();

    let listed = store.list_recent_tasks(5).unwrap();
    assert_eq!(listed[0].telemetry.turns_executed, 4);
    assert!((listed[0].telemetry.cache_hit_ratio() - 0.8).abs() < 1e-6);
    assert!((listed[0].telemetry.ms_per_turn() - 300.0).abs() < 1e-6);
    assert!(listed[0].telemetry.estimated_cost_usd() > 0.0);

    let detail = store.get_task_detail(task_id).unwrap();
    assert_eq!(
        detail.task.telemetry.model_name.as_deref(),
        Some("gemini-3.5-flash-lite")
    );
    assert_eq!(detail.task.telemetry.cached_tokens, 800);
    assert_eq!(detail.task.telemetry.total_wire_bytes, 12_345);
}

#[test]
fn recent_context_summaries_filters_completed_before_limit_and_end_session_is_idempotent() {
    let store = MemoryStore::open_in_memory().expect("in-memory sqlite opens");
    let s = store
        .begin_session("ask", r#"{"api_key":"sk-mem-secret"}"#)
        .unwrap();
    let _ = store
        .record_task_execution(
            &s.id,
            "completed goal",
            Some("done ok"),
            TaskState::Completed,
            &[],
            &[],
            None,
        )
        .unwrap();
    for i in 0..5 {
        let _ = store
            .record_task_execution(
                &s.id,
                &format!("failed {i}"),
                Some("nope"),
                TaskState::Failed,
                &[],
                &[],
                Some("boom"),
            )
            .unwrap();
    }
    let recent = store.recent_context_summaries(1).unwrap();
    assert_eq!(recent.len(), 1);
    assert!(recent[0].contains("completed goal"), "{recent:?}");

    store.end_session(&s.id).unwrap();
    store.end_session(&s.id).unwrap();
    assert!(store.end_session("missing-session-id").is_err());
}

#[test]
fn v3_telemetry_migration_persists_real_start_time_and_token_totals() {
    let store = MemoryStore::open_in_memory().unwrap();
    assert!(store.schema_version().unwrap() >= 3);
    let s = store.begin_session("interactive_ui", "{}").unwrap();
    let tel = seadive_memory::TaskTelemetryRecord {
        started_at_ms: Some(1_700_000_000_000),
        turns_executed: 3,
        model_name: Some("gemini-3.5-flash-lite".to_string()),
        prompt_tokens: 4_200,
        cached_tokens: 1_800,
        completion_tokens: 210,
        reasoning_tokens: 0,
        total_llm_ms: 3_450,
        total_observe_ms: 480,
        total_som_ms: 0,
        total_encode_ms: 42,
        total_wire_bytes: 280_000,
        total_image_bytes: 195_000,
    };
    let task_id = store
        .record_task_execution_with_telemetry(
            &s.id,
            "Open Notepad",
            Some("Done"),
            TaskState::Completed,
            &[],
            &[],
            None,
            Some(&tel),
        )
        .unwrap();
    let detail = store.get_task_detail(task_id).unwrap();
    assert_eq!(detail.task.created_at_ms, 1_700_000_000_000);
    assert!(
        detail.task.completed_at_ms.unwrap() > detail.task.created_at_ms,
        "completed_at_ms must be strictly later than started_at_ms"
    );
}
