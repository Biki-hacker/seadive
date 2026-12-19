#![allow(clippy::expect_used, clippy::unwrap_used)]

use seadive_core::{
    ActionId, ActionKind, ActionStep, ActionTarget, ScreenPoint, VerificationSpec, WindowId,
};
use seadive_safety::{
    ApprovalDecision, ApprovalHandler, ApprovalMode, PolicyApprovalHandler, SafetyEngine,
    redact_secrets,
};

struct DenyAllHandler;
impl ApprovalHandler for DenyAllHandler {
    fn decide(&self, _step: &ActionStep, _fingerprint: &str) -> ApprovalDecision {
        ApprovalDecision::Deny {
            reason: "denied by policy test".to_string(),
        }
    }
}

struct ApproveExactFingerprint {
    expected: String,
}
impl ApprovalHandler for ApproveExactFingerprint {
    fn decide(&self, _step: &ActionStep, fingerprint: &str) -> ApprovalDecision {
        if fingerprint == self.expected {
            ApprovalDecision::Approve
        } else {
            ApprovalDecision::Deny {
                reason: "fingerprint mismatch".to_string(),
            }
        }
    }
}

#[test]
fn read_and_reversible_actions_auto_approve_while_modifying_requires_bound_approval() {
    let engine = SafetyEngine::new();

    let observe = ActionStep {
        id: ActionId(1),
        action: ActionKind::Observe {
            window: None,
            capture: false,
        },
        timeout_ms: 1000,
        verification: VerificationSpec::None,
    };
    engine
        .authorize(&observe, None)
        .expect("Read auto-approved");

    let focus = ActionStep {
        id: ActionId(2),
        action: ActionKind::FocusWindow {
            window: WindowId(99),
        },
        timeout_ms: 1000,
        verification: VerificationSpec::None,
    };
    engine
        .authorize(&focus, None)
        .expect("Reversible auto-approved");

    let type_step = ActionStep {
        id: ActionId(3),
        action: ActionKind::TypeText {
            target: None,
            text: "hello".to_string(),
        },
        timeout_ms: 1000,
        verification: VerificationSpec::None,
    };
    assert!(engine.authorize(&type_step, None).is_err());
    assert!(engine.authorize(&type_step, Some(&DenyAllHandler)).is_err());

    let fp = SafetyEngine::fingerprint(&type_step).expect("fingerprint succeeds");
    let handler = ApproveExactFingerprint { expected: fp };
    engine
        .authorize(&type_step, Some(&handler))
        .expect("matching fingerprint approves");

    // Mutating any argument invalidates the prior approval binding.
    let mut mutated = type_step.clone();
    mutated.action = ActionKind::TypeText {
        target: None,
        text: "rm -rf /".to_string(),
    };
    assert!(
        engine.authorize(&mutated, Some(&handler)).is_err(),
        "mutated action must invalidate prior fingerprint approval"
    );
}

#[test]
fn redacts_secret_tokens_and_keys_before_logging() {
    let raw = "Authorization: Bearer sk-1234567890abcdef token=abc12345 api_key: xyz987654";
    let clean = redact_secrets(raw);
    assert!(!clean.contains("sk-1234567890abcdef"));
    assert!(!clean.contains("abc12345"));
    assert!(!clean.contains("xyz987654"));
    assert!(clean.contains("[REDACTED]"));
}

fn step_with(id: u64, action: ActionKind) -> ActionStep {
    ActionStep {
        id: ActionId(id),
        action,
        timeout_ms: 1000,
        verification: VerificationSpec::None,
    }
}

#[test]
fn approval_modes_enforce_three_policy_levels_with_validation() {
    assert_eq!(ApprovalMode::default(), ApprovalMode::Confirm);
    assert_eq!(ApprovalMode::Confirm.cycle(), ApprovalMode::AutoUi);
    assert_eq!(ApprovalMode::AutoUi.cycle(), ApprovalMode::FullAuto);
    assert_eq!(ApprovalMode::FullAuto.cycle(), ApprovalMode::Guide);
    assert_eq!(ApprovalMode::Guide.cycle(), ApprovalMode::Confirm);
    assert_eq!("guide".parse::<ApprovalMode>(), Ok(ApprovalMode::Guide));

    assert_eq!(
        "confirm".parse::<ApprovalMode>().unwrap(),
        ApprovalMode::Confirm
    );
    assert_eq!(
        "auto-ui".parse::<ApprovalMode>().unwrap(),
        ApprovalMode::AutoUi
    );
    assert_eq!(
        "full-auto".parse::<ApprovalMode>().unwrap(),
        ApprovalMode::FullAuto
    );
    assert!("invalid".parse::<ApprovalMode>().is_err());

    let engine = SafetyEngine::new();
    let ui_click = step_with(
        1,
        ActionKind::Click {
            target: ActionTarget::ScreenPoint(ScreenPoint { x: 10, y: 20 }),
            button: seadive_core::MouseButtonKind::Left,
        },
    );
    let browser_type = step_with(
        2,
        ActionKind::BrowserType {
            endpoint_port: 9222,
            target_id: None,
            selector: "input".to_string(),
            text: "hi".to_string(),
        },
    );
    let fs_write = step_with(
        3,
        ActionKind::FsWrite {
            path: std::path::PathBuf::from("note.txt"),
            content: "hello".to_string(),
            create_dirs: false,
        },
    );
    let fs_delete = step_with(
        4,
        ActionKind::FsDelete {
            path: std::path::PathBuf::from("note.txt"),
        },
    );
    let run_proc = step_with(
        5,
        ActionKind::RunProcess {
            executable: "whoami".to_string(),
            args: Vec::new(),
            working_dir: None,
        },
    );

    // 1. Confirm mode: prompts (and DenyAll rejects) both UI and system/file actions.
    let confirm = PolicyApprovalHandler::new(ApprovalMode::Confirm, DenyAllHandler);
    assert!(engine.authorize(&ui_click, Some(&confirm)).is_err());
    assert!(engine.authorize(&browser_type, Some(&confirm)).is_err());
    assert!(engine.authorize(&fs_write, Some(&confirm)).is_err());
    assert!(engine.authorize(&fs_delete, Some(&confirm)).is_err());
    assert!(engine.authorize(&run_proc, Some(&confirm)).is_err());

    // 2. AutoUi mode: UI & browser auto-approve, while system/file actions still prompt.
    let auto_ui = PolicyApprovalHandler::new(ApprovalMode::AutoUi, DenyAllHandler);
    engine
        .authorize(&ui_click, Some(&auto_ui))
        .expect("UI click auto-approves in AutoUi");
    engine
        .authorize(&browser_type, Some(&auto_ui))
        .expect("Browser type auto-approves in AutoUi");
    assert!(engine.authorize(&fs_write, Some(&auto_ui)).is_err());
    assert!(engine.authorize(&fs_delete, Some(&auto_ui)).is_err());
    assert!(engine.authorize(&run_proc, Some(&auto_ui)).is_err());

    // 3. FullAuto mode: all valid steps execute without prompting, while invalid steps still fail validation.
    let full_auto = PolicyApprovalHandler::new(ApprovalMode::FullAuto, DenyAllHandler);
    engine
        .authorize(&ui_click, Some(&full_auto))
        .expect("UI click passes in FullAuto");
    engine
        .authorize(&fs_delete, Some(&full_auto))
        .expect("valid step passes in FullAuto");
    engine
        .authorize(&run_proc, Some(&full_auto))
        .expect("valid process passes in FullAuto");

    let invalid_step = step_with(
        6,
        ActionKind::RunProcess {
            executable: "   ".to_string(),
            args: Vec::new(),
            working_dir: None,
        },
    );
    assert!(
        engine.authorize(&invalid_step, Some(&full_auto)).is_err(),
        "FullAuto must never bypass action validation"
    );

    // 4. Guide mode: modifying actions must never silently auto-approve.
    let guide = PolicyApprovalHandler::new(ApprovalMode::Guide, DenyAllHandler);
    assert!(engine.authorize(&ui_click, Some(&guide)).is_err());
    assert!(engine.authorize(&fs_write, Some(&guide)).is_err());
}

#[test]
fn redact_secrets_handles_json_and_preserves_normal_hyphenated_words() {
    use seadive_safety::redact_secrets;

    let clean = "Run task-12345678 and ask-question on disk-partition";
    assert_eq!(redact_secrets(clean), clean);

    let json =
        r#"{"api_key":"sk-live-secret999","authorization":"Bearer abc.def.ghi","note":"ok"}"#;
    let out = redact_secrets(json);
    assert!(!out.contains("sk-live-secret999"), "{out}");
    assert!(!out.contains("abc.def.ghi"), "{out}");
    assert!(out.contains("\"note\":\"ok\""), "{out}");

    let escaped = r#"{\"passwd\":\"hunter2\",\"credential_target\":\"Seadive/OpenAI/api_key\"}"#;
    let esc_out = redact_secrets(escaped);
    assert!(!esc_out.contains("hunter2"), "{esc_out}");
    assert!(esc_out.contains("Seadive/OpenAI/api_key"), "{esc_out}");
}
