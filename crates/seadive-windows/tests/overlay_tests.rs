#![allow(clippy::expect_used, clippy::unwrap_used)]

use seadive_core::{Rect, ScreenPoint, VirtualScreenBounds};
use seadive_windows::{
    HighlightShape, OverlayActions, OverlayArrow, OverlayCue, OverlayHandle, OverlayIntent,
    OverlayTarget, TypewriterReveal, choose_highlight_shape, compute_arrow_endpoints,
    compute_bottom_right_callout_rect, compute_centered_callout_rect, compute_compact_callout_rect,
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

    let work_area = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1032,
    };
    let br = compute_bottom_right_callout_rect(work_area, 320, 110);
    assert_eq!(br.right, 1904);
    assert_eq!(br.bottom, 1016);
    assert_eq!(br.left, 1584);
    assert_eq!(br.top, 906);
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

#[test]
fn sparse_scene_renders_svg_primitives_and_enforces_selective_capture_affinity() {
    use seadive_core::{
        AnnotationColor, AnnotationMode, AnnotationShape, ArrowHeadStyle, OverlayAnchor,
        OverlayAnimation, OverlaySpotlight, ScreenAnnotation, SpotlightCutout, SpotlightShape,
    };
    use seadive_windows::{OverlaySceneCommand, window_capture_affinity_excluded};

    let handle = match OverlayHandle::spawn() {
        Ok(h) => h,
        Err(err) => panic!("failed spawning overlay thread: {err}"),
    };

    let cmd = OverlaySceneCommand {
        mode: AnnotationMode::Replace,
        layer: "scene".to_string(),
        items: vec![
            ScreenAnnotation {
                shape: AnnotationShape::Circle,
                id: Some("c1".to_string()),
                point: Some(ScreenPoint { x: 90, y: 90 }),
                radius: Some(26),
                stroke_hex: Some("#38BDF8".to_string()),
                fill_hex: Some("#38BDF833".to_string()),
                animation: OverlayAnimation::FadeIn,
                ..Default::default()
            },
            ScreenAnnotation {
                shape: AnnotationShape::Arrow,
                id: Some("a1".to_string()),
                from: Some(ScreenPoint { x: 120, y: 120 }),
                to: Some(ScreenPoint { x: 240, y: 200 }),
                arrow_head: Some(ArrowHeadStyle::Curved),
                color: AnnotationColor::Amber,
                dashed: true,
                ..Default::default()
            },
            ScreenAnnotation {
                shape: AnnotationShape::Path,
                id: Some("p1".to_string()),
                d: Some("M 600 100 C 660 40 740 160 800 100".to_string()),
                stroke_hex: Some("#34D399".to_string()),
                stroke_width_tenths: Some(40),
                ..Default::default()
            },
            ScreenAnnotation {
                shape: AnnotationShape::Card,
                id: Some("score".to_string()),
                rect: Some(Rect {
                    left: 600,
                    top: 180,
                    right: 780,
                    bottom: 250,
                }),
                label: Some("Score".to_string()),
                value: Some("12 - 8".to_string()),
                ..Default::default()
            },
            ScreenAnnotation {
                shape: AnnotationShape::Progress,
                id: Some("prog".to_string()),
                rect: Some(Rect {
                    left: 600,
                    top: 270,
                    right: 780,
                    bottom: 298,
                }),
                progress_pct: Some(72),
                label: Some("Build".to_string()),
                ..Default::default()
            },
            ScreenAnnotation {
                shape: AnnotationShape::Svg,
                id: Some("svg1".to_string()),
                rect: Some(Rect {
                    left: 820,
                    top: 100,
                    right: 920,
                    bottom: 200,
                }),
                svg: Some(
                    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><circle cx="50" cy="50" r="42" fill="none" stroke="#F43F5E" stroke-width="6"/><text x="50" y="57" text-anchor="middle" font-size="24" fill="#FFFFFF">AI</text></svg>"##
                        .to_string(),
                ),
                ..Default::default()
            },
        ],
        anchor: OverlayAnchor::Screen,
        spotlight: Some(OverlaySpotlight {
            cutouts: vec![SpotlightCutout {
                rect: Rect {
                    left: 60,
                    top: 60,
                    right: 120,
                    bottom: 120,
                },
                shape: SpotlightShape::Circle,
            }],
            dim_opacity_bps: Some(3500),
        }),
        ..Default::default()
    };

    let rep = handle.apply_scene(cmd, None).expect("apply_scene succeeds");
    assert_eq!(rep.item_count, 6);
    assert!(
        rep.surface_count >= 2,
        "sparse items should split across >=2 compact surfaces, got {}",
        rep.surface_count
    );
    assert!(
        rep.visible_pixels > 500,
        "expected rendered pixels > 500, got {}",
        rep.visible_pixels
    );
    assert!(rep.has_spotlight);
    assert!(rep.bounds.is_some());

    // By default, BOTH controls strip AND drawing surfaces are capture-excluded.
    let (_card, ctrl, surfaces, spotlights, _sens) = handle.diagnostic_hwnds();
    assert!(!surfaces.is_empty());
    assert_eq!(window_capture_affinity_excluded(ctrl), Some(true));
    let mut ctrl_rc = windows::Win32::Foundation::RECT::default();
    // SAFETY: `ctrl` is a live overlay controls HWND returned by `diagnostic_hwnds()`.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowRect(
            windows::Win32::Foundation::HWND(ctrl as *mut std::ffi::c_void),
            &mut ctrl_rc,
        )
        .expect("GetWindowRect on controls pill");
    }
    assert_eq!(ctrl_rc.right - ctrl_rc.left, 320);
    assert_eq!(ctrl_rc.bottom - ctrl_rc.top, 40);
    assert_eq!(window_capture_affinity_excluded(surfaces[0]), Some(true));
    if let Some(&sp) = spotlights.first() {
        assert_eq!(window_capture_affinity_excluded(sp), Some(true));
    }

    // Verification reveal unmasks ONLY drawing/spotlight surfaces; controls strip stays masked!
    handle.set_capture_visible(true).expect("reveal succeeds");
    assert_eq!(window_capture_affinity_excluded(ctrl), Some(true));
    assert_eq!(window_capture_affinity_excluded(surfaces[0]), Some(false));
    if let Some(&sp) = spotlights.first() {
        assert_eq!(window_capture_affinity_excluded(sp), Some(false));
    }

    // Re-masking restores `WDA_EXCLUDEFROMCAPTURE`.
    handle.set_capture_visible(false).expect("remask succeeds");
    assert_eq!(window_capture_affinity_excluded(surfaces[0]), Some(true));

    // Sensitive Y/N confirmation overlay ALWAYS stays capture-excluded even if reveal is requested.
    handle
        .show(OverlayCue {
            title: "Confirm Action (Y/N)".to_string(),
            message: "Delete temp.txt?".to_string(),
            hint: None,
            intent: OverlayIntent::UserQuestion,
            step_progress: None,
            targets: Vec::new(),
            arrows: Vec::new(),
            animate_typing: false,
            centered: true,
            actions: OverlayActions::ConfirmYesNo,
        })
        .expect("show confirm");
    std::thread::sleep(std::time::Duration::from_millis(60));
    handle
        .set_capture_visible(true)
        .expect("reveal with confirm");
    let (card, ctrl, _surfaces, _spotlights, sens) = handle.diagnostic_hwnds();
    assert!(sens, "ConfirmYesNo card must be marked sensitive");
    assert_eq!(window_capture_affinity_excluded(card), Some(true));
    assert_eq!(window_capture_affinity_excluded(ctrl), Some(true));

    assert!(handle.clear().is_ok());

    // Malicious SVG renders 0 pixels (blocked by sanitizer).
    let bad_rep = handle
        .apply_scene(
            OverlaySceneCommand {
                mode: AnnotationMode::Replace,
                layer: "default".to_string(),
                items: vec![ScreenAnnotation {
                    shape: AnnotationShape::Svg,
                    rect: Some(Rect {
                        left: 100,
                        top: 100,
                        right: 220,
                        bottom: 220,
                    }),
                    svg: Some(
                        r#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script><rect width="100" height="100" fill="red"/></svg>"#
                            .to_string(),
                    ),
                    ..Default::default()
                }],
                ..Default::default()
            },
            None,
        )
        .expect("apply bad svg");
    assert_eq!(bad_rep.visible_pixels, 0);

    assert!(handle.clear().is_ok());
}
