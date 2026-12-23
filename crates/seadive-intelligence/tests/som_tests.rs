use seadive_core::{CapturedFrame, Rect, ScreenPoint};
use seadive_intelligence::{
    CompactElement, CompactSomMark, IconDetectSession, LetterboxSpec, SomTextRegion,
    apply_som_grounding, build_compact_context, compute_icon_dhash, decode_yolov8_icon_detections,
    detect_edge_contrast_icons, detect_edge_contrast_icons_with_ocr, fuse_som_marks,
    letterbox_bgra_to_640_nchw, paint_som_marks, paint_vision_telemetry_grid_in_place,
    recommended_cpu_threads, resolve_icon_detect_model_path, segment_ui_sections,
};
use seadive_perception::DesktopObservation;

#[test]
fn fuse_som_marks_deduplicates_overlaps_sorts_and_redacts() {
    let uia = vec![
        // Giant root window/pane must NOT burn a SoM badge slot.
        CompactElement {
            id: None,
            name: "Main Window".to_string(),
            automation_id: String::new(),
            control_type: 50032,
            control_type_name: "window".to_string(),
            rect: Rect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1140,
            },
            is_enabled: true,
            has_focus: false,
            ..Default::default()
        },
        CompactElement {
            id: None,
            name: "Pay sk-1234567890abcdef".to_string(),
            automation_id: "payBtn".to_string(),
            control_type: 50000,
            control_type_name: "Button".to_string(),
            rect: Rect {
                left: 200,
                top: 300,
                right: 320,
                bottom: 340,
            },
            is_enabled: true,
            has_focus: false,
            ..Default::default()
        },
    ];

    // Overlapping OCR box (IoU > 0.55 with UIA button) + distinct top OCR line.
    let ocr = vec![
        SomTextRegion {
            text: "Pay now".to_string(),
            rect: Rect {
                left: 204,
                top: 302,
                right: 318,
                bottom: 338,
            },
        },
        SomTextRegion {
            text: "Authorization: Bearer secret_tok_999".to_string(),
            rect: Rect {
                left: 40,
                top: 20,
                right: 180,
                bottom: 44,
            },
        },
    ];

    let icons = vec![
        // Heavily overlaps UIA button -> dropped in favor of UIA.
        seadive_intelligence::IconCandidate {
            rect: Rect {
                left: 205,
                top: 300,
                right: 315,
                bottom: 340,
            },
            confidence: 0.92,
        },
        // Distinct toolbar icon between y=20 and y=300.
        seadive_intelligence::IconCandidate {
            rect: Rect {
                left: 20,
                top: 100,
                right: 52,
                bottom: 132,
            },
            confidence: 0.88,
        },
    ];

    let marks = fuse_som_marks(&uia, &ocr, &icons, 48);
    assert_eq!(marks.len(), 3, "expected 1 top OCR + 1 icon + 1 UIA mark");
    assert_eq!(marks[0].id, 1);
    assert_eq!(marks[0].source, "ocr");
    assert!(
        !marks[0].label.contains("secret_tok_999"),
        "OCR secret leaked: {}",
        marks[0].label
    );
    assert_eq!(marks[1].id, 2);
    assert_eq!(marks[1].source, "icon");
    assert_eq!(marks[1].center, ScreenPoint { x: 36, y: 116 });
    assert_eq!(marks[2].id, 3);
    assert_eq!(marks[2].source, "uia");
    assert!(
        !marks[2].label.contains("sk-1234567890abcdef"),
        "UIA secret leaked: {}",
        marks[2].label
    );
}

#[test]
fn paint_som_marks_draws_border_and_badge_without_panicking_on_clip() {
    let width = 160u32;
    let height = 100u32;
    let frame = CapturedFrame {
        width,
        height,
        bgra_pixels: vec![0xFF; CapturedFrame::expected_len(width, height)],
    };
    let origin = ScreenPoint { x: 1000, y: 500 };

    let marks = fuse_som_marks(
        &[
            CompactElement {
                id: None,
                name: "OK".to_string(),
                automation_id: "ok".to_string(),
                control_type: 50000,
                control_type_name: "Button".to_string(),
                rect: Rect {
                    left: 1020,
                    top: 520,
                    right: 1100,
                    bottom: 560,
                },
                is_enabled: true,
                has_focus: false,
                ..Default::default()
            },
            CompactElement {
                id: None,
                name: "Clipped".to_string(),
                automation_id: "clip".to_string(),
                control_type: 50000,
                control_type_name: "Button".to_string(),
                rect: Rect {
                    left: 1140,
                    top: 580,
                    right: 1210,
                    bottom: 630,
                },
                is_enabled: true,
                has_focus: false,
                ..Default::default()
            },
        ],
        &[],
        &[],
        48,
    );
    assert_eq!(marks.len(), 2);

    let painted = paint_som_marks(&frame, origin, &marks);
    assert_eq!(painted.width, width);
    assert_eq!(painted.height, height);

    let px_at = |x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * width + x) * 4) as usize;
        [
            painted.bgra_pixels[idx],
            painted.bgra_pixels[idx + 1],
            painted.bgra_pixels[idx + 2],
            painted.bgra_pixels[idx + 3],
        ]
    };

    // Border at (20, 20) must be painted (no longer pure white).
    assert_ne!(px_at(20, 20), [0xFF, 0xFF, 0xFF, 0xFF]);
    // Deep inside center (70, 45) remains clean white so inner text/icons stay readable.
    assert_eq!(px_at(70, 45), [0xFF, 0xFF, 0xFF, 0xFF]);
}

#[test]
fn letterbox_bgra_640_preserves_aspect_and_swaps_rgb() {
    let width = 1280u32;
    let height = 640u32;
    // Solid pure blue in BGRA = [255, 0, 0, 255].
    let mut bgra = Vec::with_capacity(CapturedFrame::expected_len(width, height));
    for _ in 0..(width * height) {
        bgra.extend_from_slice(&[255, 0, 0, 255]);
    }
    let frame = CapturedFrame {
        width,
        height,
        bgra_pixels: bgra,
    };

    let (nchw, spec) = match letterbox_bgra_to_640_nchw(&frame) {
        Ok(res) => res,
        Err(err) => panic!("expected letterbox success, got: {err}"),
    };
    assert_eq!(nchw.len(), 3 * 640 * 640);
    assert!((spec.scale - 0.5).abs() < 1e-4);
    assert!((spec.pad_y - 160.0).abs() < 1e-4);

    // Row 0 is gray letterbox padding (~114/255 = 0.447).
    let top_pad_r = nchw[0];
    assert!((top_pad_r - (114.0 / 255.0)).abs() < 0.02);

    // Row 320 (inside scaled image): R=0, G=0, B=1.0.
    let plane = 640 * 640;
    let idx = 320 * 640 + 320;
    assert!(nchw[idx] < 0.02, "expected R near 0, got {}", nchw[idx]);
    assert!(
        nchw[plane + idx] < 0.02,
        "expected G near 0, got {}",
        nchw[plane + idx]
    );
    assert!(
        (nchw[2 * plane + idx] - 1.0).abs() < 0.02,
        "expected B near 1.0, got {}",
        nchw[2 * plane + idx]
    );
}

#[test]
fn yolov8_decode_and_nms_maps_coordinates_to_screen_rect() {
    // Shape [1, 5, 3]: 3 anchors, 5 rows = [cx, cy, w, h, conf] in 640x640 letterbox coords.
    // Source 1280x640 -> scale=0.5, pad_x=0, pad_y=160.
    // Box 0 (conf 0.90): cx=320, cy=320, w=100, h=40 -> screen x: 540..740, y: 280..360.
    // Box 1 (conf 0.60): nearly identical to Box 0 -> suppressed by NMS.
    // Box 2 (conf 0.20): below 0.35 threshold -> filtered.
    let data = vec![
        320.0, 322.0, 100.0, // cx
        320.0, 320.0, 200.0, // cy
        100.0, 98.0, 40.0, // w
        40.0, 40.0, 40.0, // h
        0.90, 0.60, 0.20, // conf
    ];
    let spec = LetterboxSpec {
        src_width: 1280,
        src_height: 640,
        scale: 0.5,
        pad_x: 0.0,
        pad_y: 160.0,
    };
    let origin = ScreenPoint { x: 100, y: 50 };
    let dets = decode_yolov8_icon_detections(&data, &[1, 5, 3], spec, origin, 0.35, 0.45);
    assert_eq!(dets.len(), 1);
    assert_eq!(
        dets[0].rect,
        Rect {
            left: 100 + 540,
            top: 50 + 280,
            right: 100 + 740,
            bottom: 50 + 360,
        }
    );
}

#[test]
fn heuristic_icon_fallback_finds_compact_dark_square() {
    let width = 200u32;
    let height = 120u32;
    let mut bgra = vec![0xFF; CapturedFrame::expected_len(width, height)];
    for y in 40..64u32 {
        for x in 30..54u32 {
            let idx = ((y * width + x) * 4) as usize;
            bgra[idx] = 20;
            bgra[idx + 1] = 20;
            bgra[idx + 2] = 20;
            bgra[idx + 3] = 255;
        }
    }
    let frame = CapturedFrame {
        width,
        height,
        bgra_pixels: bgra,
    };
    let icons = detect_edge_contrast_icons(&frame, ScreenPoint { x: 10, y: 20 }, 12);
    assert!(
        icons.iter().any(|icon| {
            icon.rect.left <= 48
                && icon.rect.right >= 56
                && icon.rect.top <= 68
                && icon.rect.bottom >= 76
        }),
        "expected heuristic cluster near screen (40..64, 60..84), got: {icons:?}"
    );

    // Saturated colored swatch on gray toolbar must also be detected even when luma is close.
    let mut color_bgra = vec![0xD8; CapturedFrame::expected_len(width, height)];
    for px in color_bgra.chunks_exact_mut(4) {
        px[3] = 255;
    }
    for y in 20..44u32 {
        for x in 80..104u32 {
            let idx = ((y * width + x) * 4) as usize;
            color_bgra[idx] = 60;
            color_bgra[idx + 1] = 205;
            color_bgra[idx + 2] = 60;
            color_bgra[idx + 3] = 255;
        }
    }
    let color_frame = CapturedFrame {
        width,
        height,
        bgra_pixels: color_bgra,
    };
    let color_icons = detect_edge_contrast_icons(&color_frame, ScreenPoint { x: 0, y: 0 }, 12);
    assert!(
        color_icons.iter().any(|c| c.rect.contains(92, 32)),
        "expected color swatch near (92, 32), got: {color_icons:?}"
    );
}

#[test]
fn apply_som_grounding_populates_marks_and_annotates_screenshot() {
    let width = 120u32;
    let height = 80u32;
    let frame = CapturedFrame {
        width,
        height,
        bgra_pixels: vec![0xFF; CapturedFrame::expected_len(width, height)],
    };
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
    let mut ctx = build_compact_context("Click Export", &obs, &[], 16, Some(frame.clone()));
    let ocr = vec![SomTextRegion {
        text: "Export".to_string(),
        rect: Rect {
            left: 16,
            top: 20,
            right: 72,
            bottom: 42,
        },
    }];

    let count = apply_som_grounding(&mut ctx, ScreenPoint { x: 0, y: 0 }, &ocr, None);
    assert_eq!(count, 1);
    assert_eq!(ctx.som_marks.len(), 1);
    assert_eq!(ctx.som_marks[0].id, 1);
    assert_eq!(ctx.som_marks[0].label, "Export");
    let Some(annotated) = ctx.screenshot.as_ref() else {
        panic!("screenshot must remain attached");
    };
    assert_ne!(
        annotated.bgra_pixels, frame.bgra_pixels,
        "SoM tags must visibly annotate screenshot pixels"
    );
}

#[test]
#[ignore = "requires local or downloaded OmniParser-icon_detect model_int8.onnx (~3.08 MiB)"]
fn benchmark_icon_detect_int8_cpu_latency() {
    let model_path = resolve_icon_detect_model_path(None);
    assert!(
        model_path.is_file(),
        "missing model_int8.onnx at {}",
        model_path.display()
    );

    let load_start = std::time::Instant::now();
    let mut session = match IconDetectSession::load(&model_path, recommended_cpu_threads()) {
        Ok(s) => s,
        Err(err) => panic!("failed loading icon_detect model: {err}"),
    };
    let load_ms = load_start.elapsed().as_millis();

    let width = 1280u32;
    let height = 720u32;
    let mut bgra = vec![0xFF; CapturedFrame::expected_len(width, height)];
    for y in 40..88u32 {
        for x in 40..88u32 {
            let idx = ((y * width + x) * 4) as usize;
            bgra[idx] = 25;
            bgra[idx + 1] = 100;
            bgra[idx + 2] = 220;
            bgra[idx + 3] = 255;
        }
    }
    let frame = CapturedFrame {
        width,
        height,
        bgra_pixels: bgra,
    };

    let warmup_start = std::time::Instant::now();
    let _ = match session.detect(&frame, ScreenPoint { x: 0, y: 0 }) {
        Ok(v) => v,
        Err(err) => panic!("icon_detect warmup run failed: {err}"),
    };
    let warmup_ms = warmup_start.elapsed().as_millis();

    let run_start = std::time::Instant::now();
    let dets = match session.detect(&frame, ScreenPoint { x: 0, y: 0 }) {
        Ok(v) => v,
        Err(err) => panic!("icon_detect run failed: {err}"),
    };
    let infer_ms = run_start.elapsed().as_millis();
    println!(
        "icon_detect_int8 CPU: threads={} load_ms={} warmup_ms={} infer_ms={} detections={}",
        recommended_cpu_threads(),
        load_ms,
        warmup_ms,
        infer_ms,
        dets.len()
    );
}

#[test]
fn segments_ui_sections_and_maps_marks_from_synthetic_app_layout() {
    let width = 600u32;
    let height = 400u32;
    let mut bgra = vec![0xFF; CapturedFrame::expected_len(width, height)];

    // Top bar (y: 0..48) in dark slate #2D2D30 (BGRA: 0x30, 0x2D, 0x2D, 0xFF)
    for y in 0..48u32 {
        for x in 0..width {
            let idx = ((y * width + x) * 4) as usize;
            bgra[idx] = 0x30;
            bgra[idx + 1] = 0x2D;
            bgra[idx + 2] = 0x2D;
            bgra[idx + 3] = 0xFF;
        }
    }
    // Left sidebar (x: 0..140, y: 48..400) in #202022 + 1px divider at x=140
    for y in 48..height {
        for x in 0..140u32 {
            let idx = ((y * width + x) * 4) as usize;
            bgra[idx] = 0x22;
            bgra[idx + 1] = 0x20;
            bgra[idx + 2] = 0x20;
            bgra[idx + 3] = 0xFF;
        }
        let div = ((y * width + 140) * 4) as usize;
        bgra[div] = 0x60;
        bgra[div + 1] = 0x60;
        bgra[div + 2] = 0x60;
        bgra[div + 3] = 0xFF;
    }

    let frame = CapturedFrame {
        width,
        height,
        bgra_pixels: bgra,
    };
    let marks = vec![
        CompactSomMark {
            id: 1,
            source: "uia".to_string(),
            label: "File".to_string(),
            rect: Rect {
                left: 12,
                top: 10,
                right: 52,
                bottom: 34,
            },
            center: ScreenPoint { x: 32, y: 22 },
        },
        CompactSomMark {
            id: 2,
            source: "uia".to_string(),
            label: "Explorer".to_string(),
            rect: Rect {
                left: 16,
                top: 80,
                right: 110,
                bottom: 110,
            },
            center: ScreenPoint { x: 63, y: 95 },
        },
        CompactSomMark {
            id: 3,
            source: "ocr".to_string(),
            label: "Document".to_string(),
            rect: Rect {
                left: 240,
                top: 140,
                right: 360,
                bottom: 170,
            },
            center: ScreenPoint { x: 300, y: 155 },
        },
    ];

    let sections = segment_ui_sections(&frame, ScreenPoint { x: 0, y: 0 }, &[], &marks);
    assert!(
        sections.len() >= 3,
        "expected top bar, sidebar, and main content sections, got: {sections:?}"
    );
    assert!(
        sections
            .iter()
            .any(|s| s.kind == "top_bar" && s.mark_ids.contains(&1)),
        "top_bar should contain mark #1: {sections:?}"
    );
    assert!(
        sections
            .iter()
            .any(|s| s.kind == "left_sidebar" && s.mark_ids.contains(&2)),
        "left_sidebar should contain mark #2: {sections:?}"
    );
    assert!(
        sections
            .iter()
            .any(|s| s.kind == "main_content" && s.mark_ids.contains(&3)),
        "main_content should contain mark #3: {sections:?}"
    );
}

#[test]
fn ocr_masked_icon_detector_separates_adjacent_toolbar_icons_and_computes_dhash() {
    let width = 260u32;
    let height = 80u32;
    let mut bgra = vec![0xF4; CapturedFrame::expected_len(width, height)];
    for px in bgra.chunks_exact_mut(4) {
        px[3] = 0xFF;
    }

    // Two distinct 20x20 icons separated by 10px gap: x=20..40 and x=50..70.
    for &(sx, sy) in &[(20u32, 20u32), (50u32, 20u32)] {
        for y in sy..(sy + 20) {
            for x in sx..(sx + 20) {
                if x == sx || x + 1 == sx + 20 || y == sy || y + 1 == sy + 20 {
                    let idx = ((y * width + x) * 4) as usize;
                    bgra[idx] = 25;
                    bgra[idx + 1] = 25;
                    bgra[idx + 2] = 25;
                }
            }
        }
    }
    // Simulated OCR text area at x=90..180, y=20..40 that should be masked out from icon detection.
    for y in 22..38u32 {
        for x in 92..172u32 {
            if (x + y) % 3 == 0 {
                let idx = ((y * width + x) * 4) as usize;
                bgra[idx] = 20;
                bgra[idx + 1] = 20;
                bgra[idx + 2] = 20;
            }
        }
    }

    let frame = CapturedFrame {
        width,
        height,
        bgra_pixels: bgra,
    };
    let ocr = vec![SomTextRegion {
        text: "Settings".to_string(),
        rect: Rect {
            left: 88,
            top: 18,
            right: 178,
            bottom: 42,
        },
    }];

    let icons = detect_edge_contrast_icons_with_ocr(&frame, ScreenPoint { x: 0, y: 0 }, &ocr, 16);
    assert!(
        icons.iter().any(|c| c.rect.contains(30, 30)),
        "expected first icon around (30,30): {icons:?}"
    );
    assert!(
        icons.iter().any(|c| c.rect.contains(60, 30)),
        "expected second icon around (60,30) without merging with first: {icons:?}"
    );
    assert!(
        !icons.iter().any(|c| c.rect.contains(130, 30)),
        "OCR text region must be masked from icon candidates: {icons:?}"
    );

    let hash_a = compute_icon_dhash(
        &frame,
        ScreenPoint { x: 0, y: 0 },
        Rect {
            left: 20,
            top: 20,
            right: 40,
            bottom: 40,
        },
    );
    let hash_b = compute_icon_dhash(
        &frame,
        ScreenPoint { x: 0, y: 0 },
        Rect {
            left: 50,
            top: 20,
            right: 70,
            bottom: 40,
        },
    );
    assert!(hash_a.is_some());
    assert_eq!(
        hash_a, hash_b,
        "identical icon glyphs must produce same dHash"
    );
}

#[test]
fn telemetry_grid_crosshair_center_blends_once_without_double_alpha() {
    let w = 260u32;
    let h = 260u32;
    let mut frame = CapturedFrame {
        width: w,
        height: h,
        bgra_pixels: vec![0xFFu8; CapturedFrame::expected_len(w, h)],
    };
    paint_vision_telemetry_grid_in_place(&mut frame, ScreenPoint { x: 0, y: 0 }, None, None);
    let px = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [
            frame.bgra_pixels[i],
            frame.bgra_pixels[i + 1],
            frame.bgra_pixels[i + 2],
            frame.bgra_pixels[i + 3],
        ]
    };
    // Crosshair at (200, 200): center must match arm pixel (201, 200) & (200, 201) identically!
    assert_eq!(px(200, 200), px(201, 200));
    assert_eq!(px(200, 200), px(200, 201));
    assert_ne!(px(200, 200), [0xFF, 0xFF, 0xFF, 0xFF]);
}
