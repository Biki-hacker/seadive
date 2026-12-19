#![allow(clippy::expect_used, clippy::unwrap_used)]

use seadive_core::{
    ActionKind, ActionTarget, AnnotationColor, AnnotationShape, CoreError, FailureClass,
    MouseButtonKind, PermissionClass, Rect, ScreenAnnotation, ScreenPoint, TaskState, UiQuery,
    UiTargetRef, WindowId,
};

#[test]
fn task_state_machine_enforces_valid_transitions_and_universal_cancellation() {
    let s = TaskState::Idle
        .transition(TaskState::Understanding)
        .unwrap();
    let s = s.transition(TaskState::Planning).unwrap();
    let s = s.transition(TaskState::Authorization).unwrap();
    let s = s.transition(TaskState::Execution).unwrap();
    let s = s.transition(TaskState::Observation).unwrap();
    let s = s.transition(TaskState::Verification).unwrap();
    let done = s.transition(TaskState::Completed).unwrap();
    assert!(done.is_terminal());

    // Cannot skip straight from Idle to Completed or transition out of terminal state.
    assert!(matches!(
        TaskState::Idle.transition(TaskState::Completed),
        Err(CoreError::InvalidStateTransition { .. })
    ));
    assert!(matches!(
        done.transition(TaskState::Execution),
        Err(CoreError::InvalidStateTransition { .. })
    ));

    // Every active non-terminal state allows cancellation.
    for active in [
        TaskState::Idle,
        TaskState::Understanding,
        TaskState::Planning,
        TaskState::Authorization,
        TaskState::Execution,
        TaskState::Observation,
        TaskState::Verification,
        TaskState::Recovery,
        TaskState::Replanning,
    ] {
        let cancelled = active.transition(TaskState::Cancelled).unwrap();
        assert!(cancelled.is_terminal());
    }
}

#[test]
fn action_validation_and_permission_classification() {
    let observe = ActionKind::Observe {
        window: None,
        capture: false,
    };
    assert_eq!(observe.permission_class(), PermissionClass::Read);
    observe.validate().unwrap();

    let focus = ActionKind::FocusWindow {
        window: WindowId(42),
    };
    assert_eq!(focus.permission_class(), PermissionClass::Reversible);
    focus.validate().unwrap();

    let set_val = ActionKind::SetControlValue {
        target: UiTargetRef {
            window: WindowId(42),
            runtime_id: vec![1, 2],
            fallback_query: UiQuery::default(),
        },
        value: "hello".to_string(),
    };
    assert_eq!(set_val.permission_class(), PermissionClass::Modifying);
    set_val.validate().unwrap();

    let bad_wait = ActionKind::Wait { duration_ms: 0 };
    assert!(bad_wait.validate().is_err());

    let no_identity_target = ActionKind::InvokeControl {
        target: UiTargetRef {
            window: WindowId(42),
            runtime_id: Vec::new(),
            fallback_query: UiQuery::default(),
        },
    };
    assert!(
        no_identity_target.validate().is_err(),
        "UIA target with neither runtime_id nor query filters must be rejected"
    );

    let bad_keys = ActionKind::PressKey { keys: vec![] };
    assert!(bad_keys.validate().is_err());

    let bad_click = ActionKind::Click {
        target: ActionTarget::ScreenPoint(ScreenPoint { x: 10, y: 10 }),
        button: MouseButtonKind::Left,
    };
    assert_eq!(bad_click.permission_class(), PermissionClass::Modifying);
    assert!(bad_click.friendly_description().contains("click"));

    let mid_click = ActionKind::Click {
        target: ActionTarget::ScreenPoint(ScreenPoint { x: 20, y: 30 }),
        button: MouseButtonKind::Middle,
    };
    mid_click.validate().unwrap();

    let move_mouse = ActionKind::MoveMouse {
        target: ActionTarget::ScreenPoint(ScreenPoint { x: 50, y: 60 }),
    };
    assert_eq!(move_mouse.permission_class(), PermissionClass::Reversible);
    move_mouse.validate().unwrap();

    let drag = ActionKind::Drag {
        button: MouseButtonKind::Left,
        points: vec![ScreenPoint { x: 10, y: 10 }, ScreenPoint { x: 90, y: 90 }],
    };
    assert_eq!(drag.permission_class(), PermissionClass::Modifying);
    drag.validate().unwrap();
    let bad_drag = ActionKind::Drag {
        button: MouseButtonKind::Left,
        points: vec![ScreenPoint { x: 10, y: 10 }],
    };
    assert!(bad_drag.validate().is_err());

    let draw_canvas = seadive_core::ActionKind::DrawCanvas {
        canvas_rect: Rect {
            left: 200,
            top: 200,
            right: 1200,
            bottom: 900,
        },
        preserve_aspect: true,
        strokes: vec![
            seadive_core::CanvasPrimitive::Circle {
                center: ScreenPoint { x: 500, y: 350 },
                radius: 140,
            },
            seadive_core::CanvasPrimitive::Spline {
                points: vec![
                    ScreenPoint { x: 600, y: 700 },
                    ScreenPoint { x: 750, y: 650 },
                    ScreenPoint { x: 780, y: 500 },
                ],
                closed: false,
            },
        ],
    };
    assert_eq!(draw_canvas.permission_class(), PermissionClass::Modifying);
    draw_canvas.validate().unwrap();
    let bad_draw = seadive_core::ActionKind::DrawCanvas {
        canvas_rect: Rect {
            left: 0,
            top: 0,
            right: 100,
            bottom: 100,
        },
        preserve_aspect: true,
        strokes: vec![seadive_core::CanvasPrimitive::Circle {
            center: ScreenPoint { x: 1200, y: 500 },
            radius: 100,
        }],
    };
    assert!(bad_draw.validate().is_err());

    let scroll = ActionKind::Scroll {
        target: None,
        delta_x: 0,
        delta_y: -3,
    };
    scroll.validate().unwrap();
    let bad_scroll = ActionKind::Scroll {
        target: None,
        delta_x: 0,
        delta_y: 0,
    };
    assert!(bad_scroll.validate().is_err());

    let hold_key = ActionKind::KeyHold {
        keys: vec!["shift".to_string()],
        down: true,
    };
    assert_eq!(hold_key.permission_class(), PermissionClass::Modifying);
    hold_key.validate().unwrap();
    assert!(
        ActionKind::KeyHold {
            keys: Vec::new(),
            down: true,
        }
        .validate()
        .is_err()
    );

    let hold_mouse = ActionKind::MouseHold {
        target: None,
        button: MouseButtonKind::Right,
        down: true,
    };
    hold_mouse.validate().unwrap();

    let annotate = ActionKind::AnnotateScreen {
        title: Some("Copilot Input".to_string()),
        message: Some("Type prompt here".to_string()),
        annotations: vec![
            ScreenAnnotation {
                shape: AnnotationShape::Box,
                color: AnnotationColor::Cyan,
                rect: Some(Rect {
                    left: 100,
                    top: 200,
                    right: 400,
                    bottom: 260,
                }),
                point: None,
                radius: None,
                from: None,
                to: None,
                label: Some("Input".to_string()),
                step: Some(1),
            },
            ScreenAnnotation {
                shape: AnnotationShape::Circle,
                color: AnnotationColor::Green,
                rect: None,
                point: Some(ScreenPoint { x: 430, y: 230 }),
                radius: Some(20),
                from: None,
                to: None,
                label: None,
                step: Some(2),
            },
            ScreenAnnotation {
                shape: AnnotationShape::Arrow,
                color: AnnotationColor::Amber,
                rect: None,
                point: None,
                radius: None,
                from: Some(ScreenPoint { x: 50, y: 120 }),
                to: Some(ScreenPoint { x: 100, y: 200 }),
                label: Some("Click".to_string()),
                step: None,
            },
            ScreenAnnotation {
                shape: AnnotationShape::Text,
                color: AnnotationColor::Red,
                rect: None,
                point: Some(ScreenPoint { x: 250, y: 150 }),
                radius: None,
                from: None,
                to: None,
                label: Some("Look here".to_string()),
                step: None,
            },
        ],
        clear: false,
    };
    assert_eq!(annotate.permission_class(), PermissionClass::Read);
    assert!(annotate.is_safe_to_retry());
    annotate.validate().unwrap();

    let clear_overlay = ActionKind::AnnotateScreen {
        title: None,
        message: None,
        annotations: Vec::new(),
        clear: true,
    };
    clear_overlay.validate().unwrap();

    // Invalid AnnotateScreen variants fail cleanly.
    assert!(
        ActionKind::AnnotateScreen {
            title: None,
            message: None,
            annotations: Vec::new(),
            clear: false,
        }
        .validate()
        .is_err()
    );
    assert!(
        ActionKind::AnnotateScreen {
            title: None,
            message: None,
            annotations: vec![ScreenAnnotation {
                shape: AnnotationShape::Arrow,
                color: AnnotationColor::Cyan,
                rect: None,
                point: None,
                radius: None,
                from: Some(ScreenPoint { x: 10, y: 10 }),
                to: Some(ScreenPoint { x: 10, y: 10 }),
                label: None,
                step: None,
            }],
            clear: false,
        }
        .validate()
        .is_err()
    );
    assert!(
        ActionKind::AnnotateScreen {
            title: None,
            message: None,
            annotations: vec![ScreenAnnotation {
                shape: AnnotationShape::Text,
                color: AnnotationColor::Cyan,
                rect: None,
                point: Some(ScreenPoint { x: 50, y: 50 }),
                radius: None,
                from: None,
                to: None,
                label: Some("   ".to_string()),
                step: None,
            }],
            clear: false,
        }
        .validate()
        .is_err()
    );
}

#[test]
fn failure_classification_never_retries_permission_validation_or_cancellation() {
    assert!(FailureClass::Transient.is_retryable());
    assert!(FailureClass::StaleTarget.is_retryable());
    assert!(FailureClass::Timeout.is_retryable());
    assert!(!FailureClass::PermissionDenied.is_retryable());
    assert!(!FailureClass::ValidationFailed.is_retryable());
    assert!(!FailureClass::Cancelled.is_retryable());
    assert!(!FailureClass::Fatal.is_retryable());
}

#[test]
fn launch_app_with_args_is_modifying_and_annotation_handles_i32_min() {
    let launch_bare = ActionKind::LaunchApp {
        executable: "notepad.exe".to_string(),
        args: Vec::new(),
        working_dir: None,
    };
    assert_eq!(launch_bare.permission_class(), PermissionClass::Reversible);

    let launch_args = ActionKind::LaunchApp {
        executable: "powershell.exe".to_string(),
        args: vec!["-Command".to_string(), "Write-Host hi".to_string()],
        working_dir: None,
    };
    assert_eq!(launch_args.permission_class(), PermissionClass::Modifying);

    let min_arrow = ActionKind::AnnotateScreen {
        title: None,
        message: None,
        annotations: vec![ScreenAnnotation {
            shape: AnnotationShape::Arrow,
            color: AnnotationColor::Cyan,
            rect: None,
            point: None,
            radius: None,
            from: Some(ScreenPoint { x: i32::MIN, y: 0 }),
            to: Some(ScreenPoint { x: 0, y: 0 }),
            label: None,
            step: None,
        }],
        clear: false,
    };
    assert!(min_arrow.validate().is_err());

    let huge_arc = ActionKind::DrawCanvas {
        canvas_rect: Rect {
            left: 0,
            top: 0,
            right: 500,
            bottom: 500,
        },
        preserve_aspect: true,
        strokes: vec![seadive_core::CanvasPrimitive::Arc {
            center: ScreenPoint { x: 250, y: 250 },
            rx: 50,
            ry: 50,
            start_deg: i32::MIN,
            end_deg: i32::MAX,
        }],
    };
    assert!(huge_arc.validate().is_err());
}
