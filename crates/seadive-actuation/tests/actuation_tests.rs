#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use seadive_actuation::{
    Key, MouseButton, VerificationCondition, click_window_point, drag_path, key_combo, key_state,
    mouse_button_state, scroll_notches, verify_condition, verify_until,
};
use seadive_core::{DesktopError, ScreenPoint, UiQuery, UiTargetRef, WindowId, WindowPoint};
use seadive_windows::UiaClient;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    BS_PUSHBUTTON, CreateWindowExW, DefWindowProcW, DispatchMessageW, ES_AUTOHSCROLL, GetMessageW,
    HMENU, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SW_SHOWNOACTIVATE, ShowWindow,
    TranslateMessage, WINDOW_STYLE, WM_CLOSE, WM_DESTROY, WNDCLASSW, WS_BORDER, WS_CHILD,
    WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

struct VerifiedHostWindow {
    id: WindowId,
    thread: Option<JoinHandle<()>>,
}

impl VerifiedHostWindow {
    fn spawn() -> Self {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            let hinst = GetModuleHandleW(None).expect("module handle");
            let class_name: Vec<u16> =
                format!("SeadiveVerifyHost_{:?}\0", std::thread::current().id())
                    .encode_utf16()
                    .collect();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as *mut _),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                Default::default(),
                PCWSTR(class_name.as_ptr()),
                w!("Seadive Actuation Verify Host"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                140,
                140,
                320,
                180,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .expect("create host");

            let _btn = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!("VerifyBtn"),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32),
                20,
                20,
                100,
                30,
                Some(hwnd),
                Some(HMENU(101 as *mut _)),
                Some(hinst.into()),
                None,
            )
            .expect("create button");

            let _edit = CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                w!("before"),
                WS_CHILD | WS_VISIBLE | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                20,
                70,
                200,
                28,
                Some(hwnd),
                Some(HMENU(102 as *mut _)),
                Some(hinst.into()),
                None,
            )
            .expect("create edit");

            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            tx.send(WindowId(hwnd.0 as isize)).expect("send hwnd");

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        let id = rx.recv_timeout(Duration::from_secs(5)).expect("hwnd ready");
        Self {
            id,
            thread: Some(thread),
        }
    }

    fn close(mut self) {
        self.close_inner();
    }

    fn close_inner(&mut self) {
        if let Some(t) = self.thread.take() {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(self.id.0 as *mut _)),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            let _ = t.join();
        }
    }
}

impl Drop for VerifiedHostWindow {
    fn drop(&mut self) {
        self.close_inner();
    }
}

#[test]
fn verify_until_succeeds_and_times_out_boundedly() {
    let counter = Arc::new(AtomicU32::new(0));
    let c = Arc::clone(&counter);
    verify_until(
        "counter reaches 3",
        Duration::from_millis(300),
        Duration::from_millis(10),
        move || Ok(c.fetch_add(1, Ordering::SeqCst) + 1 >= 3),
    )
    .expect("condition becomes true");

    let err = verify_until(
        "never true",
        Duration::from_millis(40),
        Duration::from_millis(10),
        || Ok(false),
    )
    .expect_err("must time out");
    assert!(matches!(err, DesktopError::VerificationTimeout { .. }));
}

#[test]
fn rejects_invalid_window_or_empty_key_combo_without_injecting_input() {
    let err = click_window_point(
        WindowPoint {
            window: WindowId(0),
            x: 10,
            y: 10,
        },
        MouseButton::Left,
    )
    .expect_err("invalid window must fail before SendInput");
    assert!(matches!(err, DesktopError::WindowNotFound { .. }));

    let key_err = key_combo(&[]).expect_err("empty key combo must fail");
    assert!(matches!(key_err, DesktopError::InputInjectionFailed { .. }));

    let bad_fn = key_combo(&[Key::Function(25)]).expect_err("F25 invalid");
    assert!(matches!(bad_fn, DesktopError::InputInjectionFailed { .. }));

    // New mouse/keyboard validation & name parsing without injecting real OS input.
    let short_drag = drag_path(&[ScreenPoint { x: 10, y: 10 }], MouseButton::Left)
        .expect_err("drag with 1 point must fail");
    assert!(matches!(
        short_drag,
        DesktopError::InvalidCoordinates { .. }
    ));

    let oob_drag = drag_path(
        &[
            ScreenPoint { x: 10, y: 10 },
            ScreenPoint {
                x: 999_999,
                y: 999_999,
            },
        ],
        MouseButton::Middle,
    )
    .expect_err("out-of-bounds drag point must fail before SendInput");
    assert!(matches!(oob_drag, DesktopError::InvalidCoordinates { .. }));

    let oob_hold = mouse_button_state(
        Some(ScreenPoint {
            x: 999_999,
            y: 999_999,
        }),
        MouseButton::Middle,
        true,
    )
    .expect_err("out-of-bounds mouse_button_state must fail");
    assert!(matches!(oob_hold, DesktopError::InvalidCoordinates { .. }));

    let zero_scroll = scroll_notches(None, 0, 0).expect_err("zero scroll must fail");
    assert!(matches!(
        zero_scroll,
        DesktopError::InputInjectionFailed { .. }
    ));

    let bad_state = key_state(&[], true).expect_err("empty key_state must fail");
    assert!(matches!(
        bad_state,
        DesktopError::InputInjectionFailed { .. }
    ));

    for name in [
        "up",
        "down",
        "left",
        "right",
        "delete",
        "insert",
        "home",
        "end",
        "pageup",
        "pagedown",
        "capslock",
        "printscreen",
        "plus",
        "minus",
        "[",
        "/",
        "numpad5",
        "volume_mute",
        "f12",
    ] {
        Key::from_name(name).unwrap_or_else(|e| panic!("key `{name}` should parse: {e}"));
    }
    assert!(Key::from_name("not_a_real_key").is_err());
}

#[test]
fn verifies_live_window_elements_value_changes_and_closure() {
    let host = VerifiedHostWindow::spawn();
    let uia = UiaClient::connect().expect("UIA connects");

    verify_condition(
        Some(&uia),
        &VerificationCondition::ElementPresent {
            window: host.id,
            query: UiQuery {
                name: Some("VerifyBtn".to_string()),
                ..Default::default()
            },
        },
        Duration::from_secs(2),
    )
    .expect("button present");

    let edit_query = UiQuery {
        control_type: Some(50004),
        max_results: 4,
        ..Default::default()
    };
    let edits = uia.find_elements(host.id, &edit_query).expect("find edit");
    assert_eq!(edits.len(), 1);
    let edit_target = UiTargetRef {
        window: host.id,
        runtime_id: edits[0].runtime_id.clone(),
        fallback_query: edit_query,
    };

    uia.set_value(&edit_target, "verified text")
        .expect("set value succeeds");
    verify_condition(
        Some(&uia),
        &VerificationCondition::ElementValueEquals {
            target: edit_target,
            expected: "verified text".to_string(),
        },
        Duration::from_secs(2),
    )
    .expect("element value verified");

    let closed_id = host.id;
    host.close();
    verify_condition(
        None,
        &VerificationCondition::WindowClosed(closed_id),
        Duration::from_secs(2),
    )
    .expect("window closure verified");
}

static DWELL_OBSERVED_CTRL_DOWN: std::sync::Mutex<Vec<bool>> = std::sync::Mutex::new(Vec::new());

unsafe extern "system" fn dwell_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    if msg == windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN && wparam.0 == 'W' as usize {
        std::thread::sleep(Duration::from_millis(12));
        let ctrl = unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(i32::from(
                windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL.0,
            ))
        } as u16
            & 0x8000
            != 0;
        if let Ok(mut observed) = DWELL_OBSERVED_CTRL_DOWN.lock() {
            observed.push(ctrl);
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[test]
#[ignore = "live foreground SendInput timing test; run manually on Windows desktop"]
fn key_combo_holds_modifiers_long_enough_for_delayed_input_readers() {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, SW_SHOW, SetForegroundWindow,
    };

    let (tx, rx) = mpsc::channel();
    let thread = std::thread::spawn(move || unsafe {
        let hinst = GetModuleHandleW(None).expect("module handle");
        let class_name: Vec<u16> =
            format!("SeadiveKeyDwellHost_{:?}\0", std::thread::current().id())
                .encode_utf16()
                .collect();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(dwell_wndproc),
            hInstance: hinst.into(),
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as *mut _),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            Default::default(),
            PCWSTR(class_name.as_ptr()),
            w!("Seadive Key Dwell Host"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            120,
            120,
            240,
            120,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .expect("create host");
        let _ = ShowWindow(hwnd, SW_SHOW);
        tx.send(WindowId(hwnd.0 as isize)).expect("send hwnd");
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
    let id = rx.recv_timeout(Duration::from_secs(5)).expect("hwnd ready");
    let previous_fg = unsafe { GetForegroundWindow() };
    seadive_windows::focus_window(id).expect("focus test host");
    let hwnd = HWND(id.0 as *mut _);
    for _ in 0..100 {
        if unsafe { GetForegroundWindow() } == hwnd {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        unsafe { GetForegroundWindow() },
        hwnd,
        "test host must be foreground before sending live keyboard input"
    );
    std::thread::sleep(Duration::from_millis(50));

    DWELL_OBSERVED_CTRL_DOWN.lock().unwrap().clear();
    key_combo(&[Key::Control, Key::Ascii('w')]).expect("ctrl+w injects");
    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    while DWELL_OBSERVED_CTRL_DOWN.lock().unwrap().is_empty()
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    let observed = DWELL_OBSERVED_CTRL_DOWN.lock().unwrap().clone();

    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    let _ = thread.join();
    if !previous_fg.0.is_null() {
        unsafe {
            let _ = SetForegroundWindow(previous_fg);
        }
    }

    assert_eq!(observed.len(), 1, "expected one delayed Ctrl+W keydown");
    assert!(
        observed[0],
        "Ctrl must remain held while the target processes keydown (no dwell before keyup)"
    );
}
