use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

static NOTCH_WINDOW_TEST_LOCK: Mutex<()> = Mutex::new(());

use seadive_core::{Rect, VirtualScreenBounds};
use seadive_windows::{
    NotchButton, NotchHandle, NotchHit, NotchSnapshot, NotchStatus, apply_resize_drag,
    clamp_notch_window_pos, compute_notch_layout, default_notch_window_rect, hit_test_notch,
};

#[test]
fn default_notch_window_positions_top_middle_of_primary_work_area() {
    let work_area = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1152,
    };
    let layout = compute_notch_layout(420, 72, false);
    let win = default_notch_window_rect(work_area, 420, 72, false);
    assert_eq!(win.width(), layout.win_w);
    assert_eq!(win.height(), layout.win_h);
    // Pill horizontal center aligns with primary work area center (960 px).
    let pill_center_x = win.left + layout.pill.left + layout.pill.width() / 2;
    assert!((pill_center_x - 960).abs() <= 1);
    // Pill sits near the top edge (within 24 px).
    let pill_top = win.top + layout.pill.top;
    assert!((8..=24).contains(&pill_top));
}

#[test]
fn notch_layout_positions_four_buttons_below_pill_without_overlap_even_at_min_width() {
    for (w, typing) in [(260, false), (420, false), (420, true), (640, true)] {
        let layout = compute_notch_layout(w, 76, typing);
        assert_eq!(layout.buttons.len(), 4);
        assert_eq!(layout.buttons[0].0, NotchButton::Mute);
        assert_eq!(layout.buttons[1].0, NotchButton::Pause);
        assert_eq!(layout.buttons[2].0, NotchButton::Stop);
        assert_eq!(layout.buttons[3].0, NotchButton::Type);

        for pair in layout.buttons.windows(2) {
            assert!(
                pair[0].1.right <= pair[1].1.left,
                "buttons overlapped at width={w}: {:?} vs {:?}",
                pair[0],
                pair[1]
            );
        }
        for (btn, r) in &layout.buttons {
            assert!(
                r.top > layout.pill.bottom,
                "{btn:?} must sit below pill ({:?} vs {:?})",
                r,
                layout.pill
            );
            assert!(
                r.left >= layout.pill.left && r.right <= layout.pill.right,
                "{btn:?} must stay within pill width at width={w}"
            );
            let cx = r.left + r.width() / 2;
            let cy = r.top + r.height() / 2;
            assert_eq!(hit_test_notch(&layout, cx, cy), NotchHit::Button(*btn));
        }

        if typing {
            let Some(input) = layout.input_box else {
                panic!("input_box required when typing=true");
            };
            assert!(input.width() > 100);
            assert!(input.bottom <= layout.pill.bottom);
            assert_eq!(
                hit_test_notch(&layout, input.left + 10, input.top + 10),
                NotchHit::InputBox
            );
        } else {
            assert!(layout.input_box.is_none());
        }
    }
}

#[test]
fn notch_hit_testing_and_resize_math_anchor_opposite_edge_and_clamp() {
    let bounds = VirtualScreenBounds {
        left: -1920,
        top: 0,
        width: 3840,
        height: 1200,
    };
    let layout = compute_notch_layout(420, 84, false);
    assert_eq!(
        hit_test_notch(&layout, layout.pill.left + 2, layout.pill.top + 42),
        NotchHit::ResizeLeft
    );
    assert_eq!(
        hit_test_notch(&layout, layout.pill.right - 2, layout.pill.top + 42),
        NotchHit::ResizeRight
    );
    assert_eq!(
        hit_test_notch(&layout, layout.pill.left + 210, layout.pill.bottom - 2),
        NotchHit::ResizeBottom
    );
    assert_eq!(
        hit_test_notch(&layout, layout.pill.right - 4, layout.pill.bottom - 4),
        NotchHit::ResizeBottomRight
    );
    assert_eq!(
        hit_test_notch(&layout, layout.pill.left + 4, layout.pill.bottom - 4),
        NotchHit::ResizeBottomLeft
    );
    assert_eq!(
        hit_test_notch(&layout, layout.pill.left + 120, layout.pill.top + 36),
        NotchHit::DragBody
    );
    // Transparent outer padding passes through cleanly.
    assert_eq!(hit_test_notch(&layout, 0, 0), NotchHit::None);

    let start = Rect {
        left: 700,
        top: 0,
        right: 700 + layout.win_w,
        bottom: layout.win_h,
    };
    // Left-edge drag right by 40px shrinks width by 40px and shifts left edge right by 40px (right edge anchored!).
    let (nx, ny, nw, nh) = apply_resize_drag(start, 420, 84, NotchHit::ResizeLeft, 40, 0, bounds);
    assert_eq!(nw, 380);
    assert_eq!(nh, 84);
    assert_eq!(nx, start.left + 40);
    assert_eq!(ny, start.top);

    // Over-shrinking left edge clamps at min width without sliding past anchored right edge.
    let (nx_min, _, nw_min, _) =
        apply_resize_drag(start, 420, 84, NotchHit::ResizeLeft, 500, 0, bounds);
    assert_eq!(nw_min, 260);
    assert_eq!(nx_min, start.left + (420 - 260));

    // Clamp window dragging inside multi-monitor virtual desktop bounds.
    let (cx, cy) = clamp_notch_window_pos(9999, -500, layout.win_w, layout.win_h, bounds);
    assert!(cx + layout.win_w <= bounds.left + bounds.width + 24);
    assert!(cy >= bounds.top - 24);

    // Left-edge resize must use the same shadow-aware min_x as clamp_notch_window_pos (no 14 px jump).
    let (min_x, _) = clamp_notch_window_pos(-9999, 0, layout.win_w, layout.win_h, bounds);
    assert!(min_x < bounds.left, "min_x should account for SHADOW_PAD");
    let near_left = Rect {
        left: min_x,
        top: 0,
        right: min_x + layout.win_w,
        bottom: layout.win_h,
    };
    let (lx, _ly, lw, _lh) =
        apply_resize_drag(near_left, 420, 84, NotchHit::ResizeLeft, 0, 0, bounds);
    assert_eq!(
        lx, min_x,
        "resizing left edge at min_x with dx=0 must not jump right"
    );
    assert_eq!(
        lw, 420,
        "resizing left edge at min_x with dx=0 must not shrink width"
    );
    // Dragging farther left than min_x clamps cleanly at min_x while keeping right edge anchored.
    let (lx2, _ly2, lw2, _lh2) =
        apply_resize_drag(near_left, 420, 84, NotchHit::ResizeLeft, -200, 0, bounds);
    assert_eq!(lx2, min_x);
    assert_eq!(lw2, 420);
    // Starting 40 px right of min_x and dragging left 200 px expands by 40 px to min_x.
    let offset_start = Rect {
        left: min_x + 40,
        top: 0,
        right: min_x + 40 + layout.win_w,
        bottom: layout.win_h,
    };
    let (lx3, _ly3, lw3, _lh3) =
        apply_resize_drag(offset_start, 420, 84, NotchHit::ResizeLeft, -200, 0, bounds);
    assert_eq!(lx3, min_x);
    assert_eq!(lw3, 460);
    assert_eq!(lx3 + lw3, offset_start.left + 420);
}

#[test]
fn notch_window_spawns_updates_animates_hides_and_drops_cleanly() {
    let _guard = NOTCH_WINDOW_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let audio = Arc::new(AtomicU32::new(0.25f32.to_bits()));
    let handle = match NotchHandle::spawn(Arc::clone(&audio), |_action| {}) {
        Ok(h) => h,
        Err(err) => panic!("floating notch window must spawn cleanly: {err}"),
    };
    assert!(
        handle
            .update(NotchSnapshot {
                text: "Opening Chrome and checking your tabs...".to_string(),
                status: NotchStatus::Hearing,
                muted: false,
                paused: false,
                has_active_task: true,
                animate_typing: true,
            })
            .is_ok()
    );
    audio.store(0.6f32.to_bits(), Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(80));
    assert!(
        handle
            .update(NotchSnapshot {
                text: "All set!".to_string(),
                status: NotchStatus::Completed,
                muted: true,
                paused: true,
                has_active_task: false,
                animate_typing: false,
            })
            .is_ok()
    );
    std::thread::sleep(Duration::from_millis(40));
    assert!(handle.hide().is_ok());
    drop(handle);
}

#[test]
fn notch_button_clicks_emit_mute_pause_stop_and_open_type() {
    let _guard = NOTCH_WINDOW_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    use seadive_windows::NotchAction;
    use std::sync::mpsc;
    use windows::Win32::Foundation::{LPARAM, POINT, RECT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetWindowRect, SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
        WindowFromPoint,
    };
    use windows::core::w;

    let (tx, rx) = mpsc::channel::<NotchAction>();
    let audio = Arc::new(AtomicU32::new(0));
    let handle = match NotchHandle::spawn(audio, move |act| {
        let _ = tx.send(act);
    }) {
        Ok(h) => h,
        Err(err) => panic!("spawn failed: {err}"),
    };
    if let Err(err) = handle.update(NotchSnapshot {
        text: "Listening... say a command".to_string(),
        status: NotchStatus::Listening,
        muted: false,
        paused: false,
        has_active_task: false,
        animate_typing: false,
    }) {
        panic!("notch update failed: {err}");
    }
    // Wait for open slide animation to settle completely.
    std::thread::sleep(Duration::from_millis(320));

    let hwnd = match unsafe { FindWindowW(w!("SeadiveNotchClass"), w!("Seadive Hands-Free")) } {
        Ok(h) => h,
        Err(err) => panic!("FindWindowW failed: {err}"),
    };
    let mut wr = RECT::default();
    if let Err(err) = unsafe { GetWindowRect(hwnd, &mut wr) } {
        panic!("GetWindowRect failed: {err}");
    }
    let layout = compute_notch_layout(420, 72, false);

    let mut click_btn = |target: NotchButton| {
        let Some((_, r)) = layout.buttons.iter().find(|(b, _)| *b == target) else {
            panic!("missing button {target:?} in layout");
        };
        let cx = r.left + r.width() / 2;
        let cy = r.top + r.height() / 2;
        // Wait briefly for slide/layered-alpha settling on loaded CI runners before hit-testing.
        let deadline = Instant::now() + Duration::from_millis(1500);
        let mut hit_hwnd = unsafe {
            WindowFromPoint(POINT {
                x: wr.left + cx,
                y: wr.top + cy,
            })
        };
        while hit_hwnd != hwnd && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
            let _ = unsafe { GetWindowRect(hwnd, &mut wr) };
            hit_hwnd = unsafe {
                WindowFromPoint(POINT {
                    x: wr.left + cx,
                    y: wr.top + cy,
                })
            };
        }
        assert_eq!(hit_hwnd, hwnd, "{target:?} button should hit notch window");
        let lparam = LPARAM(((cy as u32 & 0xFFFF) << 16 | (cx as u32 & 0xFFFF)) as isize);
        unsafe {
            let _ = SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(lparam));
            let _ = SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(lparam));
            let _ = SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(lparam));
        }
        rx.recv_timeout(Duration::from_millis(200)).ok()
    };

    assert_eq!(click_btn(NotchButton::Mute), Some(NotchAction::ToggleMute));
    assert_eq!(
        click_btn(NotchButton::Pause),
        Some(NotchAction::TogglePause)
    );
    assert_eq!(click_btn(NotchButton::Stop), Some(NotchAction::Stop));
    assert_eq!(click_btn(NotchButton::Type), None);

    drop(handle);
}
