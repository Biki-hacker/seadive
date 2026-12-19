#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use seadive_core::{DesktopError, ScreenPoint, UiQuery, UiTargetRef, WindowId};
use seadive_windows::{
    UiaClient, enable_per_monitor_v2_dpi, enumerate_windows, inspect_window, virtual_screen_bounds,
    window_capture_origin,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    BS_PUSHBUTTON, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    ES_AUTOHSCROLL, GetMessageW, HMENU, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
    SW_SHOWNOACTIVATE, ShowWindow, TranslateMessage, WM_COMMAND, WM_DESTROY, WNDCLASSW, WS_BORDER,
    WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

const BUTTON_ID: usize = 1001;
const EDIT_ID: usize = 1002;
const WM_APP_RECREATE_BUTTON: u32 = 0x8001;

struct TestWindowState {
    clicks: Arc<AtomicU32>,
    button_hwnd: HWND,
}

unsafe extern "system" fn test_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{GWLP_USERDATA, GetWindowLongPtrW};

    if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }

    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut TestWindowState;
    if !state_ptr.is_null() {
        let state = unsafe { &mut *state_ptr };
        if msg == WM_COMMAND && (wparam.0 & 0xFFFF) == BUTTON_ID {
            state.clicks.fetch_add(1, Ordering::SeqCst);
            return LRESULT(0);
        }
        if msg == WM_APP_RECREATE_BUTTON {
            unsafe {
                let _ = DestroyWindow(state.button_hwnd);
                let hinstance = GetModuleHandleW(None).unwrap_or_default();
                let new_btn = CreateWindowExW(
                    Default::default(),
                    w!("BUTTON"),
                    w!("Test Action"),
                    WS_CHILD
                        | WS_VISIBLE
                        | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                            BS_PUSHBUTTON as u32,
                        ),
                    20,
                    20,
                    140,
                    32,
                    Some(hwnd),
                    Some(HMENU(BUTTON_ID as *mut _)),
                    Some(hinstance.into()),
                    None,
                )
                .expect("recreate button");
                state.button_hwnd = new_btn;
            }
            return LRESULT(0);
        }
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

struct TestAppWindow {
    hwnd: WindowId,
    clicks: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl TestAppWindow {
    fn spawn(title: &str) -> Self {
        let (tx, rx) = mpsc::channel();
        let clicks = Arc::new(AtomicU32::new(0));
        let clicks_clone = Arc::clone(&clicks);
        let title_owned = title.to_string();

        let thread = std::thread::spawn(move || unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{GWLP_USERDATA, SetWindowLongPtrW};

            let hinstance = GetModuleHandleW(None).expect("module handle");
            let class_name_wide: Vec<u16> =
                format!("SeadiveTestWnd_{:?}\0", std::thread::current().id())
                    .encode_utf16()
                    .collect();
            let title_wide: Vec<u16> = format!("{title_owned}\0").encode_utf16().collect();

            let wc = WNDCLASSW {
                lpfnWndProc: Some(test_wndproc),
                hInstance: hinstance.into(),
                hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as *mut _),
                lpszClassName: PCWSTR(class_name_wide.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                Default::default(),
                PCWSTR(class_name_wide.as_ptr()),
                PCWSTR(title_wide.as_ptr()),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                120,
                120,
                360,
                220,
                None,
                None,
                Some(hinstance.into()),
                None,
            )
            .expect("create test window");

            let button = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!("Test Action"),
                WS_CHILD
                    | WS_VISIBLE
                    | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_PUSHBUTTON as u32),
                20,
                20,
                140,
                32,
                Some(hwnd),
                Some(HMENU(BUTTON_ID as *mut _)),
                Some(hinstance.into()),
                None,
            )
            .expect("create button");

            let _edit = CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                w!("initial"),
                WS_CHILD
                    | WS_VISIBLE
                    | WS_BORDER
                    | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                20,
                70,
                240,
                28,
                Some(hwnd),
                Some(HMENU(EDIT_ID as *mut _)),
                Some(hinstance.into()),
                None,
            )
            .expect("create edit");

            let mut state = Box::new(TestWindowState {
                clicks: clicks_clone,
                button_hwnd: button,
            });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&raw mut *state) as isize);

            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            tx.send(WindowId(hwnd.0 as isize)).expect("send hwnd");

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            drop(state);
        });

        let hwnd = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("window ready");
        Self {
            hwnd,
            clicks,
            thread: Some(thread),
        }
    }

    fn recreate_button(&self) {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd.0 as *mut _)),
                WM_APP_RECREATE_BUTTON,
                WPARAM(0),
                LPARAM(0),
            );
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

impl Drop for TestAppWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd.0 as *mut _)),
                windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            );
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[test]
fn enumerates_controlled_window_queries_uia_invokes_and_recovers_stale_element() {
    enable_per_monitor_v2_dpi();
    let vbounds = virtual_screen_bounds().expect("virtual bounds");
    assert!(vbounds.width > 0 && vbounds.height > 0);

    let app = TestAppWindow::spawn("Seadive M1 Integration Host");
    let windows = enumerate_windows().expect("enumerate windows");
    let found = windows
        .iter()
        .find(|w| w.id == app.hwnd)
        .expect("controlled window should appear in enumeration");
    assert_eq!(found.title, "Seadive M1 Integration Host");
    assert!(found.dpi >= 96);
    assert_eq!(
        window_capture_origin(found.id).expect("capture origin"),
        ScreenPoint {
            x: found.rect.left,
            y: found.rect.top
        },
        "window capture origin must align with DWM extended frame bounds"
    );

    let client = UiaClient::connect().expect("UIA MTA worker should connect");
    let tree = client
        .shallow_tree(found.id, 6, 32)
        .expect("BFS shallow_tree succeeds");
    assert!(
        tree.iter().any(|n| n.element.name == "Test Action"),
        "BFS shallow_tree must discover child button controls"
    );
    let root_name = client.root_element_name().expect("root element accessible");
    assert!(!root_name.is_empty());

    let btn_query = UiQuery {
        name: Some("Test Action".to_string()),
        automation_id: None,
        control_type: None,
        max_results: 4,
    };

    let deadline = Instant::now() + Duration::from_secs(3);
    let buttons = loop {
        let list = client
            .find_elements(app.hwnd, &btn_query)
            .expect("find button elements");
        if !list.is_empty() || Instant::now() >= deadline {
            break list;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(buttons.len(), 1);
    let btn = &buttons[0];

    let target = UiTargetRef {
        window: app.hwnd,
        runtime_id: btn.runtime_id.clone(),
        fallback_query: btn_query.clone(),
    };

    client.invoke(&target).expect("first invoke should succeed");
    assert_eq!(app.clicks.load(Ordering::SeqCst), 1);

    // Destroy and recreate the button so the cached runtime_id becomes stale.
    app.recreate_button();
    let refreshed = client
        .invoke(&target)
        .expect("stale runtime_id should re-resolve by fallback_query and invoke");
    assert_eq!(app.clicks.load(Ordering::SeqCst), 2);
    assert_ne!(refreshed.runtime_id, btn.runtime_id);

    // Verify ValuePattern on the EDIT child control.
    let edit_query = UiQuery {
        name: None,
        automation_id: None,
        control_type: Some(50004), // UIA_EditControlTypeId
        max_results: 4,
    };
    let edits = client
        .find_elements(app.hwnd, &edit_query)
        .expect("find edit");
    assert_eq!(edits.len(), 1);
    let edit_target = UiTargetRef {
        window: app.hwnd,
        runtime_id: edits[0].runtime_id.clone(),
        fallback_query: edit_query,
    };
    client
        .set_value(&edit_target, "hello seadive")
        .expect("ValuePattern SetValue should succeed");

    // Verify window inspection fails cleanly once closed.
    let closed_id = app.hwnd;
    drop(app);
    std::thread::sleep(Duration::from_millis(50));
    let err = inspect_window(closed_id).expect_err("closed window must fail inspection");
    assert!(matches!(err, DesktopError::WindowNotFound { .. }));
}
