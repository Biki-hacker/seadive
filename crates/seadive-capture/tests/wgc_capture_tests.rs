#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use seadive_capture::{
    capture_primary_monitor, capture_primary_monitor_shared, capture_window, is_capture_supported,
};
use seadive_core::{CapturedFrame, DesktopError, WindowId};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_ACTIVECAPTION, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, PostMessageW,
    PostQuitMessage, RegisterClassW, SW_SHOWNOACTIVATE, ShowWindow, TranslateMessage, WM_CLOSE,
    WM_DESTROY, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::core::PCWSTR;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

struct CaptureTargetWindow {
    id: WindowId,
    thread: Option<JoinHandle<()>>,
}

impl CaptureTargetWindow {
    fn spawn() -> Self {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            let hinst = GetModuleHandleW(None).expect("module handle");
            let class_name: Vec<u16> =
                format!("SeadiveWgcTest_{:?}\0", std::thread::current().id())
                    .encode_utf16()
                    .collect();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                hbrBackground: HBRUSH((COLOR_ACTIVECAPTION.0 + 1) as *mut _),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc);

            let title: Vec<u16> = "Seadive WGC Test\0".encode_utf16().collect();
            let hwnd = CreateWindowExW(
                Default::default(),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                160,
                160,
                320,
                200,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .expect("create capture test window");
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            tx.send(WindowId(hwnd.0 as isize)).expect("send hwnd");

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        let id = rx.recv_timeout(Duration::from_secs(5)).expect("hwnd ready");
        std::thread::sleep(Duration::from_millis(120));
        Self {
            id,
            thread: Some(thread),
        }
    }
}

impl Drop for CaptureTargetWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.id.0 as *mut _)),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            );
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[test]
fn captures_window_and_primary_monitor_and_rejects_invalid_window() {
    assert!(is_capture_supported());

    let win = CaptureTargetWindow::spawn();
    let frame = capture_window(win.id, Duration::from_secs(3)).expect("window capture succeeds");
    assert!(frame.width > 0 && frame.height > 0);
    assert_eq!(
        frame.bgra_pixels.len(),
        CapturedFrame::expected_len(frame.width, frame.height)
    );

    let monitor =
        capture_primary_monitor(Duration::from_secs(3)).expect("monitor capture succeeds");
    assert!(monitor.width > 0 && monitor.height > 0);
    assert_eq!(
        monitor.bgra_pixels.len(),
        CapturedFrame::expected_len(monitor.width, monitor.height)
    );

    let err = capture_window(WindowId(0), Duration::from_secs(1))
        .expect_err("invalid window handle must fail");
    assert!(matches!(err, DesktopError::WindowNotFound { .. }));
}

#[test]
fn primary_monitor_repeated_shared_captures_stay_consistent_and_fast() {
    let first =
        capture_primary_monitor_shared(Duration::from_secs(3)).expect("initial capture succeeds");
    assert!(first.width > 0 && first.height > 0);

    let started = std::time::Instant::now();
    for _ in 0..10 {
        let next = capture_primary_monitor_shared(Duration::from_secs(2))
            .expect("repeated shared capture succeeds");
        assert_eq!(next.width, first.width);
        assert_eq!(next.height, first.height);
        assert_eq!(
            next.bgra_pixels.len(),
            CapturedFrame::expected_len(next.width, next.height)
        );
    }
    let elapsed = started.elapsed();
    // 10 repeated primary captures must stay well below ~1200ms cold per-call WGC
    // while tolerating transient contention on shared CI runners (observed ~320ms).
    assert!(
        elapsed < Duration::from_millis(750),
        "10 repeated primary captures took too long: {elapsed:?}"
    );
}
