#![allow(clippy::expect_used, clippy::unwrap_used)]

use seadive_core::{CapturedFrame, Rect};
use seadive_perception::{compute_frame_diff, compute_frame_diff_bbox, observe_desktop};
use seadive_windows::UiaClient;

#[test]
fn frame_diff_detects_identical_changed_and_resized_frames() {
    let a = CapturedFrame {
        width: 2,
        height: 2,
        bgra_pixels: vec![
            10, 20, 30, 255, // px0
            10, 20, 30, 255, // px1
            10, 20, 30, 255, // px2
            10, 20, 30, 255, // px3
        ],
    };

    let identical = compute_frame_diff(&a, &a);
    assert!(!identical.dimension_changed);
    assert_eq!(identical.changed_pixels, 0);
    assert_eq!(identical.total_pixels, 4);
    assert_eq!(identical.change_ratio, 0.0);

    let mut b = a.clone();
    b.bgra_pixels[0] = 99; // change 1 of 4 pixels
    let modified = compute_frame_diff(&a, &b);
    assert!(!modified.dimension_changed);
    assert_eq!(modified.changed_pixels, 1);
    assert_eq!(modified.total_pixels, 4);
    assert!((modified.change_ratio - 0.25).abs() < f64::EPSILON);

    let resized = CapturedFrame {
        width: 3,
        height: 2,
        bgra_pixels: vec![0; 3 * 2 * 4],
    };
    let dim_diff = compute_frame_diff(&a, &resized);
    assert!(dim_diff.dimension_changed);
    assert_eq!(dim_diff.change_ratio, 1.0);
}

#[test]
fn observe_desktop_builds_compact_observation_and_lists_open_windows() {
    let uia = UiaClient::connect().expect("UIA connects");
    let obs = observe_desktop(&uia, None, 1, 8, None).expect("observe desktop succeeds");
    assert!(obs.capture.is_none());
    assert!(obs.timestamp_ms > 0);
    assert!(obs.windows.len() <= 24);
    if let Some(active) = &obs.active_window {
        assert!(!active.title.is_empty());
    }
}

#[test]
fn frame_diff_bbox_returns_exact_changed_region_or_none_when_identical() {
    let w = 20u32;
    let h = 16u32;
    let a = CapturedFrame {
        width: w,
        height: h,
        bgra_pixels: vec![0x80; CapturedFrame::expected_len(w, h)],
    };
    let (same_diff, same_bbox) = compute_frame_diff_bbox(&a, &a);
    assert_eq!(same_diff.changed_pixels, 0);
    assert!(same_bbox.is_none());

    let mut b = a.clone();
    for y in 4..7u32 {
        for x in 10..14u32 {
            let idx = ((y * w + x) * 4) as usize;
            b.bgra_pixels[idx] = 0xFF;
        }
    }
    let (diff, bbox) = compute_frame_diff_bbox(&a, &b);
    assert_eq!(diff.changed_pixels, 12);
    assert_eq!(
        bbox,
        Some(Rect {
            left: 10,
            top: 4,
            right: 14,
            bottom: 7,
        })
    );

    let truncated = CapturedFrame {
        width: w,
        height: h,
        bgra_pixels: vec![0x80; 12],
    };
    let (trunc_diff, trunc_bbox) = compute_frame_diff_bbox(&a, &truncated);
    assert!(trunc_diff.dimension_changed);
    assert_eq!(
        trunc_bbox,
        Some(Rect {
            left: 0,
            top: 0,
            right: w as i32,
            bottom: h as i32,
        })
    );
}

#[test]
fn frame_diff_dirty_rects_scans_only_requested_regions() {
    let w = 32u32;
    let h = 24u32;
    let a = CapturedFrame {
        width: w,
        height: h,
        bgra_pixels: vec![0x10; CapturedFrame::expected_len(w, h)],
    };
    let mut b = a.clone();
    // Change pixel outside dirty rect (x=2, y=2) and inside dirty rect (x=20..22, y=10..12).
    b.bgra_pixels[(2 * w as usize + 2) * 4] = 0xFE;
    for y in 10..12u32 {
        for x in 20..22u32 {
            b.bgra_pixels[(y as usize * w as usize + x as usize) * 4] = 0xFF;
        }
    }
    let dirty = [Rect {
        left: 18,
        top: 8,
        right: 26,
        bottom: 16,
    }];
    let (diff, bbox) = seadive_perception::compute_frame_diff_dirty_rects(&a, &b, &dirty);
    assert_eq!(diff.changed_pixels, 4);
    assert_eq!(
        bbox,
        Some(Rect {
            left: 20,
            top: 10,
            right: 22,
            bottom: 12,
        })
    );
    let (empty_diff, empty_bbox) = seadive_perception::compute_frame_diff_dirty_rects(&a, &b, &[]);
    assert_eq!(empty_diff.changed_pixels, 0);
    assert!(empty_bbox.is_none());
}
