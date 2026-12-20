use seadive_core::{Rect, ScreenPoint, VirtualScreenBounds};
use seadive_windows::{
    HighlightShape, OverlayActions, OverlayArrow, OverlayCue, OverlayHandle, OverlayIntent,
    OverlayTarget, TypewriterReveal, choose_highlight_shape, compute_arrow_endpoints,
    compute_centered_callout_rect, compute_compact_callout_rect,
};

#[test]
fn circle_vs_box_heuristic_selects_circle_for_icons_and_box_for_wide_fields() {
    let small_icon = Rect {
        left: 100,
        top: 100,
        right: 132,
        bottom: 132,
    };
    assert_eq!(choose_highlight_shape(small_icon), HighlightShape::Circle);

    let wide_button = Rect {
        left: 200,
        top: 300,
        right: 380,
        bottom: 340,
    };
    assert_eq!(
        choose_highlight_shape(wide_button),
        HighlightShape::RoundedBox
    );
}

#[test]
fn compact_callout_placement_avoids_target_and_clamps_to_screen_bounds() {
    let bounds = VirtualScreenBounds {
        left: 0,
        top: 0,
        width: 1920,
        height: 1080,
    };
    let bottom_target = Rect {
        left: 1700,
        top: 1000,
        right: 1900,
        bottom: 1060,
    };
    let placed = compute_compact_callout_rect(bounds, Some(bottom_target), 320, 96);
    assert!(placed.left >= 12);
    assert!(placed.right <= 1908);
    assert!(placed.top >= 12);
    // Near bottom edge -> flipped above bottom_target without overlapping it!
    assert!(placed.bottom <= bottom_target.top);

    let (start, end) = compute_arrow_endpoints(placed, bottom_target);
    assert_eq!(start.y, placed.bottom);
    assert_eq!(end.y, bottom_target.top);

    let centered = compute_centered_callout_rect(
        Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        },
        360,
        140,
    );
    assert_eq!(centered.left, 780);
    assert_eq!(centered.top, 470);
    assert_eq!(centered.width(), 360);
    assert_eq!(centered.height(), 140);
}

#[test]
fn typewriter_reveal_progresses_utf8_safely_and_finishes() {
    let mut anim = TypewriterReveal::new("Step 1 -> Click ✓", true);
    assert!(!anim.is_finished());
    assert_eq!(anim.visible_slice(), "");

    assert!(anim.advance(6));
    assert_eq!(anim.visible_slice(), "Step 1");
    assert!(!anim.is_finished());

    assert!(anim.advance(100));
    assert_eq!(anim.visible_slice(), "Step 1 -> Click ✓");
    assert!(anim.is_finished());
    assert!(!anim.advance(1));
}

#[test]
fn direct2d_layered_overlay_creates_renders_animates_and_cleans_up() {
    let handle = match OverlayHandle::spawn() {
        Ok(h) => h,
        Err(err) => panic!("failed spawning Win32 Direct2D overlay thread: {err}"),
    };

    let res = handle.show(OverlayCue {
        title: "Step 1 of 2".to_string(),
        message: "Click Export to save CSV".to_string(),
        hint: Some("Click inside circle [Enter: Next]".to_string()),
        intent: OverlayIntent::GuideInstruction,
        step_progress: Some((1, 2)),
        targets: vec![OverlayTarget {
            rect: Rect {
                left: 120,
                top: 140,
                right: 164,
                bottom: 184,
            },
            shape: HighlightShape::Circle,
            intent: OverlayIntent::GuideInstruction,
            step_number: Some(1),
            label: Some("Export".to_string()),
        }],
        arrows: Vec::new(),
        animate_typing: true,
        centered: false,
        actions: OverlayActions::Dismiss,
    });
    assert!(res.is_ok(), "overlay show guide failed: {res:?}");
    std::thread::sleep(std::time::Duration::from_millis(80));

    let q_res = handle.show(OverlayCue {
        title: "Question".to_string(),
        message: "Which folder should I export into?".to_string(),
        hint: Some("[F2] Speak or type + Enter".to_string()),
        intent: OverlayIntent::UserQuestion,
        step_progress: None,
        targets: Vec::new(),
        arrows: Vec::new(),
        animate_typing: true,
        centered: true,
        actions: OverlayActions::ConfirmYesNo,
    });
    assert!(q_res.is_ok(), "overlay show question failed: {q_res:?}");
    std::thread::sleep(std::time::Duration::from_millis(60));

    assert!(handle.clear().is_ok());
    drop(handle);
}

#[test]
fn direct2d_overlay_renders_circles_boxes_arrows_and_free_text() {
    let handle = match OverlayHandle::spawn() {
        Ok(h) => h,
        Err(err) => panic!("failed spawning overlay thread: {err}"),
    };
    let res = handle.show(OverlayCue {
        title: String::new(),
        message: String::new(),
        hint: None,
        intent: OverlayIntent::GuideInstruction,
        step_progress: None,
        targets: vec![
            OverlayTarget {
                rect: Rect {
                    left: 160,
                    top: 160,
                    right: 420,
                    bottom: 220,
                },
                shape: HighlightShape::RoundedBox,
                intent: OverlayIntent::GuideInstruction,
                step_number: Some(1),
                label: Some("Text Input".to_string()),
            },
            OverlayTarget {
                rect: Rect {
                    left: 440,
                    top: 170,
                    right: 484,
                    bottom: 214,
                },
                shape: HighlightShape::Circle,
                intent: OverlayIntent::Completed,
                step_number: None,
                label: Some("Send".to_string()),
            },
            OverlayTarget {
                rect: Rect {
                    left: 200,
                    top: 90,
                    right: 201,
                    bottom: 91,
                },
                shape: HighlightShape::Text,
                intent: OverlayIntent::UserQuestion,
                step_number: None,
                label: Some("Type prompt here".to_string()),
            },
        ],
        arrows: vec![
            OverlayArrow {
                from: ScreenPoint { x: 240, y: 112 },
                to: ScreenPoint { x: 260, y: 158 },
                intent: OverlayIntent::UserQuestion,
                label: Some("Here".to_string()),
            },
            OverlayArrow {
                from: ScreenPoint { x: 540, y: 260 },
                to: ScreenPoint { x: 468, y: 216 },
                intent: OverlayIntent::Warning,
                label: None,
            },
        ],
        animate_typing: false,
        centered: false,
        actions: OverlayActions::Dismiss,
    });
    assert!(res.is_ok(), "freeform overlay render failed: {res:?}");
    std::thread::sleep(std::time::Duration::from_millis(60));
    assert!(handle.clear().is_ok());
}
