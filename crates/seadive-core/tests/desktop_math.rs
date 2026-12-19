#![allow(clippy::expect_used, clippy::unwrap_used)]

use seadive_core::{
    DesktopError, Rect, ScreenPoint, VirtualScreenBounds, WindowId, WindowPoint,
    normalize_virtual_desktop_point, resolve_window_relative_point, scale_for_dpi,
};

#[test]
fn rect_metrics_and_containment() {
    let rect = Rect {
        left: 100,
        top: 50,
        right: 300,
        bottom: 150,
    };
    assert!(rect.is_valid());
    assert_eq!(rect.width(), 200);
    assert_eq!(rect.height(), 100);
    assert_eq!(rect.center(), Some(ScreenPoint { x: 200, y: 100 }));
    assert!(rect.contains(100, 50));
    assert!(!rect.contains(300, 150));
}

#[test]
fn normalize_virtual_desktop_handles_negative_multi_monitor_coordinates() {
    let bounds = VirtualScreenBounds {
        left: -1920,
        top: 0,
        width: 3840,
        height: 1080,
    };

    assert_eq!(
        normalize_virtual_desktop_point(ScreenPoint { x: -1920, y: 0 }, bounds).unwrap(),
        (0, 0)
    );
    assert_eq!(
        normalize_virtual_desktop_point(ScreenPoint { x: 1919, y: 1079 }, bounds).unwrap(),
        (65535, 65535)
    );
    let mid = normalize_virtual_desktop_point(ScreenPoint { x: 0, y: 540 }, bounds).unwrap();
    assert!((32700..=32850).contains(&mid.0), "mid.0 = {}", mid.0);
    assert!((32700..=32850).contains(&mid.1), "mid.1 = {}", mid.1);
}

#[test]
fn out_of_bounds_screen_point_returns_invalid_coordinates() {
    let bounds = VirtualScreenBounds {
        left: 0,
        top: 0,
        width: 1920,
        height: 1080,
    };
    let err = normalize_virtual_desktop_point(ScreenPoint { x: 1920, y: 100 }, bounds)
        .expect_err("point outside virtual screen must fail");
    assert!(matches!(err, DesktopError::InvalidCoordinates { .. }));
}

#[test]
fn resolves_and_validates_window_relative_coordinates() {
    let rect = Rect {
        left: -500,
        top: 100,
        right: -100,
        bottom: 400,
    };
    let pt = resolve_window_relative_point(
        rect,
        WindowPoint {
            window: WindowId(1),
            x: 50,
            y: 25,
        },
    )
    .expect("point inside window should resolve");
    assert_eq!(pt, ScreenPoint { x: -450, y: 125 });

    let err = resolve_window_relative_point(
        rect,
        WindowPoint {
            window: WindowId(1),
            x: 500,
            y: 25,
        },
    )
    .expect_err("point outside window bounds must fail");
    assert!(matches!(err, DesktopError::InvalidCoordinates { .. }));
}

#[test]
fn scales_logical_pixels_by_dpi_and_rejects_zero_dpi() {
    assert_eq!(scale_for_dpi(100, 96).unwrap(), 100);
    assert_eq!(scale_for_dpi(100, 144).unwrap(), 150);
    assert_eq!(scale_for_dpi(100, 192).unwrap(), 200);
    assert_eq!(scale_for_dpi(-1, 96).unwrap(), -1);
    assert_eq!(scale_for_dpi(-1, 144).unwrap(), -2);
    assert!(matches!(
        scale_for_dpi(100, 0),
        Err(DesktopError::InvalidCoordinates { .. })
    ));
}

#[test]
fn rect_center_and_checked_expected_len_avoid_overflow() {
    let huge = Rect {
        left: i32::MIN,
        top: -100,
        right: i32::MAX,
        bottom: 100,
    };
    assert_eq!(huge.center(), Some(ScreenPoint { x: -1, y: 0 }));
    assert!(seadive_core::CapturedFrame::checked_expected_len(u32::MAX, u32::MAX).is_none());
    assert_eq!(
        seadive_core::CapturedFrame::checked_expected_len(10, 20),
        Some(800)
    );
}
