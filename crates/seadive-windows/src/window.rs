use std::mem::size_of;
use std::path::Path;

use seadive_core::{DesktopError, Rect, ScreenPoint, WindowId, WindowInfo};
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT, RPC_E_CHANGED_MODE, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    AccessibleObjectFromWindow, HWINEVENTHOOK, IAccessible, SetWinEventHook, UnhookWinEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, DispatchMessageW, EnumWindows, FindWindowExW, GWL_EXSTYLE, GetClassNameW,
    GetClientRect, GetCursorPos, GetForegroundWindow, GetMessageW, GetSystemMetrics,
    GetWindowDisplayAffinity, GetWindowLongW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, MSG, MoveWindow,
    MsgWaitForMultipleObjects, OBJID_CLIENT, PM_NOREMOVE, PM_REMOVE, PeekMessageW, PostMessageW,
    PostThreadMessageW, QS_ALLINPUT, SM_CXSCREEN, SM_CYSCREEN, SW_MAXIMIZE, SW_MINIMIZE,
    SW_RESTORE, SW_SHOW, SetForegroundWindow, SetWindowDisplayAffinity, ShowWindow,
    TranslateMessage, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_CLOSE, WM_QUIT, WS_EX_APPWINDOW,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS};
use windows::core::{BOOL, Interface, PCWSTR, PWSTR, w};

use crate::dpi::hwnd_dpi;

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was returned by `OpenProcess` and is closed once on drop.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

pub(crate) fn to_hwnd(id: WindowId) -> HWND {
    HWND(id.0 as *mut _)
}

/// Sets whether `hwnd` is excluded from DXGI Desktop Duplication and WGC capture (`WDA_EXCLUDEFROMCAPTURE` vs `WDA_NONE`).
pub(crate) fn set_window_capture_excluded(hwnd: HWND, excluded: bool) {
    let affinity = if excluded {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    // SAFETY: `hwnd` is a live window owned by the calling UI thread; ignored gracefully on older OS builds.
    let _ = unsafe { SetWindowDisplayAffinity(hwnd, affinity) };
}

/// Excludes a Seadive overlay window from DXGI Desktop Duplication and WGC capture on
/// Windows 10 2004+ (build 19041+) with zero flicker and zero sleep.
pub(crate) fn exclude_window_from_capture(hwnd: HWND) {
    set_window_capture_excluded(hwnd, true);
}

/// Forces DWM to commit pending display-affinity / layered surface updates before capture.
pub fn flush_dwm_frame() {
    // SAFETY: Process-wide DWM composition fence taking no pointers.
    let _ = unsafe { windows::Win32::Graphics::Dwm::DwmFlush() };
}

/// Queries whether `hwnd_raw` currently carries `WDA_EXCLUDEFROMCAPTURE` (used for diagnostics/tests).
#[must_use]
pub fn window_capture_affinity_excluded(hwnd_raw: isize) -> Option<bool> {
    if hwnd_raw == 0 {
        return None;
    }
    let mut affinity = 0u32;
    // SAFETY: Queries affinity into valid stack `u32` for caller-supplied HWND.
    unsafe { GetWindowDisplayAffinity(HWND(hwnd_raw as *mut _), &mut affinity) }
        .ok()
        .map(|()| affinity == WDA_EXCLUDEFROMCAPTURE.0)
}

/// Deterministic window arrangement mode executed via native `ShowWindow`/`MoveWindow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowArrangeMode {
    Minimize,
    Maximize,
    Restore,
    SnapLeft,
    SnapRight,
    SnapTop,
    SnapBottom,
    Center,
}

/// Moves and resizes `id` deterministically in physical virtual-screen pixels via `MoveWindow`.
pub fn move_resize_window(id: WindowId, rect: Rect) -> Result<(), DesktopError> {
    if !rect.is_valid() {
        return Err(DesktopError::InvalidCoordinates {
            reason: format!(
                "invalid target rect [{},{}..{},{}]",
                rect.left, rect.top, rect.right, rect.bottom
            ),
        });
    }
    let hwnd = validate_window(id)?;
    // SAFETY: `hwnd` was validated; restore if minimized/maximized so `MoveWindow` applies cleanly.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        MoveWindow(hwnd, rect.left, rect.top, rect.width(), rect.height(), true)
    }
    .map_err(|err| DesktopError::PlatformError {
        operation: "MoveWindow",
        detail: err.to_string(),
    })?;
    Ok(())
}

/// Arranges `id` (minimize, maximize, restore, snap half, or center) using native Win32 APIs.
pub fn arrange_window(id: WindowId, mode: WindowArrangeMode) -> Result<(), DesktopError> {
    let hwnd = validate_window(id)?;
    match mode {
        WindowArrangeMode::Minimize => {
            // SAFETY: Validated `hwnd`.
            unsafe {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
            }
            Ok(())
        }
        WindowArrangeMode::Maximize => {
            // SAFETY: Validated `hwnd`.
            unsafe {
                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            }
            Ok(())
        }
        WindowArrangeMode::Restore => {
            // SAFETY: Validated `hwnd`.
            unsafe {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            Ok(())
        }
        WindowArrangeMode::SnapLeft
        | WindowArrangeMode::SnapRight
        | WindowArrangeMode::SnapTop
        | WindowArrangeMode::SnapBottom
        | WindowArrangeMode::Center => {
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            // SAFETY: Queries work area of the monitor nearest `hwnd`.
            let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
            if hmon.is_invalid() || !unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() } {
                return Err(DesktopError::PlatformError {
                    operation: "GetMonitorInfoW",
                    detail: format!("failed to query monitor work area for {id}"),
                });
            }
            let wa = mi.rcWork;
            let ww = wa.right - wa.left;
            let wh = wa.bottom - wa.top;
            let target = match mode {
                WindowArrangeMode::SnapLeft => Rect {
                    left: wa.left,
                    top: wa.top,
                    right: wa.left + ww / 2,
                    bottom: wa.bottom,
                },
                WindowArrangeMode::SnapRight => Rect {
                    left: wa.left + ww / 2,
                    top: wa.top,
                    right: wa.right,
                    bottom: wa.bottom,
                },
                WindowArrangeMode::SnapTop => Rect {
                    left: wa.left,
                    top: wa.top,
                    right: wa.right,
                    bottom: wa.top + wh / 2,
                },
                WindowArrangeMode::SnapBottom => Rect {
                    left: wa.left,
                    top: wa.top + wh / 2,
                    right: wa.right,
                    bottom: wa.bottom,
                },
                WindowArrangeMode::Center => {
                    let mut wr = RECT::default();
                    let _ = unsafe { GetWindowRect(hwnd, &mut wr) };
                    let cur_w = (wr.right - wr.left).clamp(320, ww);
                    let cur_h = (wr.bottom - wr.top).clamp(240, wh);
                    let left = wa.left + (ww - cur_w) / 2;
                    let top = wa.top + (wh - cur_h) / 2;
                    Rect {
                        left,
                        top,
                        right: left + cur_w,
                        bottom: top + cur_h,
                    }
                }
                WindowArrangeMode::Minimize
                | WindowArrangeMode::Maximize
                | WindowArrangeMode::Restore => return Ok(()),
            };
            // SAFETY: Restores window before positioning so snapped rect takes effect.
            unsafe {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            move_resize_window(id, target)
        }
    }
}

/// Validates that `id` refers to an existing native window.
pub fn validate_window(id: WindowId) -> Result<HWND, DesktopError> {
    if id.0 == 0 {
        return Err(DesktopError::WindowNotFound { id });
    }
    let hwnd = to_hwnd(id);
    // SAFETY: `IsWindow` safely probes whether an HWND is valid.
    let valid = unsafe { IsWindow(Some(hwnd)).as_bool() };
    if !valid {
        return Err(DesktopError::WindowNotFound { id });
    }
    Ok(hwnd)
}

/// Requests polite window closure by posting `WM_CLOSE` to `id` (triggers app Save prompts normally).
pub fn close_window(id: WindowId) -> Result<(), DesktopError> {
    let hwnd = validate_window(id)?;
    // SAFETY: `hwnd` was validated by `validate_window`; `WM_CLOSE` takes zero parameters.
    unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }.map_err(|e| {
        DesktopError::PlatformError {
            operation: "PostMessageW(WM_CLOSE)",
            detail: e.to_string(),
        }
    })
}

fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    // SAFETY: `cloaked` is a stack `u32` matching `DWMWA_CLOAKED`'s `DWORD` size.
    let res = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    res.is_ok() && cloaked != 0
}

fn rect_from_win32(r: RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn window_rect(hwnd: HWND) -> Rect {
    let mut rect = RECT::default();
    // SAFETY: `rect` is valid stack storage matching `RECT` for `DWMWA_EXTENDED_FRAME_BOUNDS`.
    let dwm_ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut rect).cast(),
            size_of::<RECT>() as u32,
        )
    }
    .is_ok();

    if dwm_ok {
        return rect_from_win32(rect);
    }

    // SAFETY: `rect` is valid stack storage for `GetWindowRect`.
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
        rect_from_win32(rect)
    } else {
        Rect::default()
    }
}

fn client_screen_rect(hwnd: HWND) -> Rect {
    let mut client = RECT::default();
    // SAFETY: `client` is valid stack storage for `GetClientRect`.
    if unsafe { GetClientRect(hwnd, &mut client) }.is_err() {
        return Rect::default();
    }
    let mut origin = POINT {
        x: client.left,
        y: client.top,
    };
    // SAFETY: `origin` is a valid mutable `POINT`.
    if !unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool() {
        return Rect::default();
    }
    Rect {
        left: origin.x,
        top: origin.y,
        right: origin.x.saturating_add(client.right - client.left),
        bottom: origin.y.saturating_add(client.bottom - client.top),
    }
}

fn read_window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: `buf` is a mutable UTF-16 slice passed to `GetWindowTextW`.
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn read_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: `buf` is a mutable UTF-16 slice passed to `GetClassNameW`.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn process_basename(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: `OpenProcess` opens a query-only handle wrapped immediately in `OwnedHandle`.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let owned = OwnedHandle(handle);

    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` has capacity `len` UTF-16 code units and stays live for the call.
    unsafe {
        QueryFullProcessImageNameW(
            owned.0,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;

    let full = String::from_utf16_lossy(&buf[..len as usize]);
    Path::new(&full)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
}

pub(crate) fn inspect_hwnd_cached(
    hwnd: HWND,
    foreground: HWND,
    pid_cache: &mut Vec<(u32, Option<String>)>,
) -> Result<WindowInfo, DesktopError> {
    let id = WindowId(hwnd.0 as isize);
    // SAFETY: `IsWindow` safely validates `hwnd`.
    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return Err(DesktopError::WindowNotFound { id });
    }

    let mut pid: u32 = 0;
    // SAFETY: `pid` is valid mutable `u32` storage.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }

    let process_name = if let Some((_, cached)) = pid_cache.iter().find(|(p, _)| *p == pid) {
        cached.clone()
    } else {
        let name = process_basename(pid);
        pid_cache.push((pid, name.clone()));
        name
    };

    // SAFETY: `IsWindowVisible` and `IsIconic` take a validated `HWND`.
    let (is_visible, is_minimized) =
        unsafe { (IsWindowVisible(hwnd).as_bool(), IsIconic(hwnd).as_bool()) };

    Ok(WindowInfo {
        id,
        pid,
        process_name,
        title: read_window_title(hwnd),
        class_name: read_class_name(hwnd),
        rect: window_rect(hwnd),
        client_rect: client_screen_rect(hwnd),
        dpi: hwnd_dpi(hwnd),
        is_visible,
        is_minimized,
        is_foreground: hwnd == foreground,
    })
}

pub(crate) fn inspect_hwnd(hwnd: HWND, foreground: HWND) -> Result<WindowInfo, DesktopError> {
    let mut cache = Vec::new();
    inspect_hwnd_cached(hwnd, foreground, &mut cache)
}

struct EnumState {
    foreground: HWND,
    windows: Vec<WindowInfo>,
    pid_cache: Vec<(u32, Option<String>)>,
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` points to stack-owned `EnumState` alive for the synchronous `EnumWindows` call.
    let state = unsafe { &mut *(lparam.0 as *mut EnumState) };

    // SAFETY: `IsWindowVisible` and `GetWindowLongW` probe window flags before the DWM cloaked query.
    if !unsafe { IsWindowVisible(hwnd).as_bool() } {
        return BOOL(1);
    }
    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    let is_ghost_tool_window =
        (ex_style & WS_EX_TOOLWINDOW.0) != 0 && (ex_style & WS_EX_APPWINDOW.0) == 0;
    if (ex_style & WS_EX_TRANSPARENT.0) != 0 || is_ghost_tool_window || is_window_cloaked(hwnd) {
        return BOOL(1);
    }

    if let Ok(info) = inspect_hwnd_cached(hwnd, state.foreground, &mut state.pid_cache) {
        if !info.title.is_empty() || info.rect.is_valid() {
            state.windows.push(info);
        }
    }
    BOOL(1)
}

/// Enumerates visible, non-cloaked top-level desktop windows in Z-order.
pub fn enumerate_windows() -> Result<Vec<WindowInfo>, DesktopError> {
    // SAFETY: `GetForegroundWindow` returns the current foreground HWND (or null).
    let foreground = unsafe { GetForegroundWindow() };
    let mut state = EnumState {
        foreground,
        windows: Vec::with_capacity(24),
        pid_cache: Vec::with_capacity(16),
    };

    // SAFETY: `enum_windows_proc` runs synchronously while `state` is alive on the stack.
    unsafe { EnumWindows(Some(enum_windows_proc), LPARAM((&raw mut state) as isize)) }.map_err(
        |err| DesktopError::PlatformError {
            operation: "EnumWindows",
            detail: err.to_string(),
        },
    )?;

    Ok(state.windows)
}

/// Returns the active foreground [`WindowId`] without querying process paths, titles, or DWM.
#[must_use]
pub fn active_window_id() -> Option<WindowId> {
    // SAFETY: `GetForegroundWindow` returns the active foreground HWND or null.
    let foreground = unsafe { GetForegroundWindow() };
    (!foreground.is_invalid()).then_some(WindowId(foreground.0 as isize))
}

/// Validates `id` and returns `(is_visible, is_minimized, rect)` without opening the target process.
pub fn window_bounds_state(id: WindowId) -> Result<(bool, bool, Rect), DesktopError> {
    let hwnd = validate_window(id)?;
    // SAFETY: `hwnd` was validated by `validate_window`.
    let (is_visible, is_minimized) =
        unsafe { (IsWindowVisible(hwnd).as_bool(), IsIconic(hwnd).as_bool()) };
    Ok((is_visible, is_minimized, window_rect(hwnd)))
}

/// Returns metadata for the currently active foreground window.
pub fn active_window() -> Result<WindowInfo, DesktopError> {
    // SAFETY: `GetForegroundWindow` returns the active foreground HWND or null.
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_invalid() {
        return Err(DesktopError::NoForegroundWindow);
    }
    inspect_hwnd(foreground, foreground)
}

/// Inspects a specific window handle by [`WindowId`].
pub fn inspect_window(id: WindowId) -> Result<WindowInfo, DesktopError> {
    let hwnd = validate_window(id)?;
    // SAFETY: `GetForegroundWindow` returns the active foreground HWND or null.
    let foreground = unsafe { GetForegroundWindow() };
    inspect_hwnd(hwnd, foreground)
}

/// Brings `id` to the foreground, restoring it first if minimized and using `AttachThreadInput`
/// fallback when another process currently owns the foreground input lock.
pub fn focus_window(id: WindowId) -> Result<(), DesktopError> {
    let hwnd = validate_window(id)?;
    // SAFETY: `hwnd` was validated by `validate_window`; handles and thread IDs stay local to this call.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        if SetForegroundWindow(hwnd).as_bool() {
            let _ = BringWindowToTop(hwnd);
            return Ok(());
        }

        let fg = GetForegroundWindow();
        let fg_tid = if fg.is_invalid() {
            0
        } else {
            GetWindowThreadProcessId(fg, None)
        };
        let cur_tid = GetCurrentThreadId();
        let attached =
            fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let ok = SetForegroundWindow(hwnd).as_bool();
        if attached {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }
        if !ok && GetForegroundWindow() != hwnd {
            return Err(DesktopError::PlatformError {
                operation: "SetForegroundWindow",
                detail: format!("Windows denied foreground activation for {id}"),
            });
        }
    }
    Ok(())
}

/// Returns the bounding rectangle of the primary monitor in physical screen pixels (`(0,0)..(w,h)`).
#[must_use]
pub fn primary_monitor_rect() -> Rect {
    // SAFETY: `GetSystemMetrics` reads primary display dimensions without pointer arguments.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    Rect {
        left: 0,
        top: 0,
        right: w.max(0),
        bottom: h.max(0),
    }
}

/// Returns the top-left screen coordinate of `hwnd` matching WGC `CreateForWindow`
/// (`DWMWA_EXTENDED_FRAME_BOUNDS` with `GetWindowRect` fallback).
pub fn window_capture_origin(id: WindowId) -> Result<ScreenPoint, DesktopError> {
    let hwnd = validate_window(id)?;
    // SAFETY: `IsIconic` queries minimized state of validated `hwnd`.
    if unsafe { IsIconic(hwnd).as_bool() } {
        return Err(DesktopError::PlatformError {
            operation: "window_capture_origin",
            detail: format!("window {id} is minimized"),
        });
    }
    let dwm = window_rect(hwnd);
    if dwm.is_valid() {
        return Ok(ScreenPoint {
            x: dwm.left,
            y: dwm.top,
        });
    }
    let mut rect = RECT::default();
    // SAFETY: `rect` is valid stack storage for `GetWindowRect`.
    unsafe { GetWindowRect(hwnd, &mut rect) }.map_err(|e| DesktopError::PlatformError {
        operation: "GetWindowRect",
        detail: format!("GetWindowRect({id}) failed: {e}"),
    })?;
    Ok(ScreenPoint {
        x: rect.left,
        y: rect.top,
    })
}

/// Desktop shortcut/icon metadata extracted from the Windows Explorer desktop view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopIconInfo {
    pub name: String,
    pub rect: Rect,
}

fn find_desktop_folder_view_hwnd() -> Option<HWND> {
    // SAFETY: Standard Win32 window hierarchy lookup for Explorer desktop icon container (`Progman` / `WorkerW` -> `SHELLDLL_DefView` -> `FolderView`).
    unsafe {
        if let Ok(progman) = FindWindowExW(None, None, w!("Progman"), PCWSTR::null())
            && !progman.is_invalid()
            && let Ok(def_view) =
                FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), PCWSTR::null())
            && !def_view.is_invalid()
            && let Ok(lv) =
                FindWindowExW(Some(def_view), None, w!("SysListView32"), w!("FolderView"))
            && !lv.is_invalid()
        {
            return Some(lv);
        }

        let mut worker = HWND::default();
        while let Ok(next_worker) = FindWindowExW(
            None,
            (!worker.is_invalid()).then_some(worker),
            w!("WorkerW"),
            PCWSTR::null(),
        ) {
            if next_worker.is_invalid() {
                break;
            }
            if let Ok(def_view) = FindWindowExW(
                Some(next_worker),
                None,
                w!("SHELLDLL_DefView"),
                PCWSTR::null(),
            ) && !def_view.is_invalid()
                && let Ok(lv) =
                    FindWindowExW(Some(def_view), None, w!("SysListView32"), w!("FolderView"))
                && !lv.is_invalid()
            {
                return Some(lv);
            }
            worker = next_worker;
        }
    }
    None
}

/// Enumerates visible Windows desktop icons (`FolderView`) and their virtual-screen rectangles
/// via `IAccessible` without cross-process memory injection.
#[must_use]
pub fn enumerate_desktop_icons() -> Vec<DesktopIconInfo> {
    crate::dpi::enable_per_monitor_v2_dpi();
    let Some(lv_hwnd) = find_desktop_folder_view_hwnd() else {
        return Vec::new();
    };

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: Paired with successful `CoInitializeEx` on this call.
                unsafe { CoUninitialize() };
            }
        }
    }

    // SAFETY: Standard Win32 COM + OLEACC `AccessibleObjectFromWindow` on Explorer `FolderView`.
    unsafe {
        let hr_com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if hr_com.is_err() && hr_com != RPC_E_CHANGED_MODE {
            return Vec::new();
        }
        let _com = ComGuard(hr_com.is_ok());

        let mut acc_opt: Option<IAccessible> = None;
        let hr = AccessibleObjectFromWindow(
            lv_hwnd,
            OBJID_CLIENT.0 as u32,
            &IAccessible::IID,
            (&raw mut acc_opt).cast(),
        );
        if hr.is_err() {
            return Vec::new();
        }
        let Some(acc) = acc_opt else {
            return Vec::new();
        };
        let Ok(count) = acc.accChildCount() else {
            return Vec::new();
        };
        let cap = usize::try_from(count).unwrap_or(0).min(64);
        let mut icons = Vec::with_capacity(cap);
        for child_idx in 1..=cap {
            let child_var = VARIANT::from(child_idx as i32);
            let Ok(name_bstr) = acc.get_accName(&child_var) else {
                continue;
            };
            let name = String::from_utf16_lossy(&name_bstr).trim().to_string();
            if name.is_empty() {
                continue;
            }
            let (mut x, mut y, mut w, mut h) = (0i32, 0i32, 0i32, 0i32);
            if acc
                .accLocation(&mut x, &mut y, &mut w, &mut h, &child_var)
                .is_err()
                || w <= 0
                || h <= 0
            {
                continue;
            }
            icons.push(DesktopIconInfo {
                name,
                rect: Rect {
                    left: x,
                    top: y,
                    right: x.saturating_add(w),
                    bottom: y.saturating_add(h),
                },
            });
        }
        icons
    }
}

/// Returns the Windows taskbar top-level window handle (`Shell_TrayWnd`) if present.
#[must_use]
pub fn find_taskbar_window() -> Option<WindowId> {
    // SAFETY: Standard Win32 lookup for `Shell_TrayWnd`.
    let hwnd = unsafe { FindWindowExW(None, None, w!("Shell_TrayWnd"), PCWSTR::null()) }.ok()?;
    if hwnd.is_invalid() {
        None
    } else {
        Some(WindowId(hwnd.0 as isize))
    }
}

/// Returns the current Windows virtual-desktop cursor position.
pub fn cursor_position() -> Result<ScreenPoint, DesktopError> {
    let mut pt = POINT::default();
    // SAFETY: `pt` is valid stack storage for `GetCursorPos`.
    unsafe { GetCursorPos(&mut pt) }.map_err(|e| DesktopError::PlatformError {
        operation: "GetCursorPos",
        detail: format!("GetCursorPos failed: {e}"),
    })?;
    Ok(ScreenPoint { x: pt.x, y: pt.y })
}

std::thread_local! {
    static WIN_EVENT_FIRED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

unsafe extern "system" fn window_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _id_event_thread: u32,
    _event_time: u32,
) {
    // Only wake on top-level window show/foreground events (OBJID_WINDOW == 0, CHILDID_SELF == 0).
    if id_object == 0 && id_child == 0 {
        WIN_EVENT_FIRED.with(|flag| flag.set(true));
    }
}

struct HookGuard(HWINEVENTHOOK);

impl Drop for HookGuard {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: Unhooks the hook registered on this thread by `SetWinEventHook`.
            unsafe {
                let _ = UnhookWinEvent(self.0);
            }
        }
    }
}

/// Blocks up to `timeout` until Windows signals a top-level window foreground or show event
/// (`SetWinEventHook` out-of-context), avoiding blind sleep polling after launching apps.
/// Returns `true` when an OS window event arrived before timeout.
pub fn wait_for_window_event(timeout: std::time::Duration) -> bool {
    const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
    const EVENT_OBJECT_SHOW: u32 = 0x8002;
    const WAIT_TIMEOUT_RC: u32 = 258;

    let deadline = std::time::Instant::now() + timeout;
    WIN_EVENT_FIRED.with(|flag| flag.set(false));

    // SAFETY: Registers thread-local out-of-context WinEvent hooks; `HookGuard` unhooks on drop.
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    let fg_hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(window_event_proc),
            0,
            0,
            flags,
        )
    };
    let show_hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_SHOW,
            None,
            Some(window_event_proc),
            0,
            0,
            flags,
        )
    };
    let _fg_guard = HookGuard(fg_hook);
    let _show_guard = HookGuard(show_hook);

    if fg_hook.0.is_null() && show_hook.0.is_null() {
        std::thread::sleep(timeout.min(std::time::Duration::from_millis(25)));
        return false;
    }

    loop {
        if WIN_EVENT_FIRED.with(std::cell::Cell::get) {
            return true;
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return false;
        }
        let wait_ms = remaining.as_millis().clamp(1, 500) as u32;
        // SAFETY: Waits for queued WinEvent messages on this thread without busy spinning.
        let rc = unsafe { MsgWaitForMultipleObjects(None, false, wait_ms, QS_ALLINPUT) };
        let mut msg = MSG::default();
        // SAFETY: Drains queued messages so WinEvent callbacks fire synchronously.
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if WIN_EVENT_FIRED.with(std::cell::Cell::get) {
            return true;
        }
        if rc.0 == WAIT_TIMEOUT_RC {
            return false;
        }
    }
}

/// Top-level window event emitted by [`WinEventWatcher`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinEventKind {
    Foreground,
    Shown,
    Destroyed,
}

type WinEventCallback = Box<dyn Fn(WinEventKind) + Send + 'static>;

std::thread_local! {
    static WATCHER_CB: std::cell::RefCell<Option<WinEventCallback>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn watcher_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    _hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _id_event_thread: u32,
    _event_time: u32,
) {
    // Only emit top-level window lifecycle transitions (OBJID_WINDOW == 0, CHILDID_SELF == 0).
    if id_object != 0 || id_child != 0 {
        return;
    }
    let kind = match event {
        0x0003 => WinEventKind::Foreground,
        0x8002 => WinEventKind::Shown,
        0x8001 => WinEventKind::Destroyed,
        _ => return,
    };
    WATCHER_CB.with(|slot| {
        if let Ok(guard) = slot.try_borrow()
            && let Some(cb) = guard.as_ref()
        {
            cb(kind);
        }
    });
}

/// Task-scoped out-of-context `SetWinEventHook` listener. Spawns zero threads when unused and
/// unhooks/joins immediately on drop so idle CPU remains 0%.
pub struct WinEventWatcher {
    thread_id: u32,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl WinEventWatcher {
    /// Starts listening for top-level foreground, show, and destroy events until dropped.
    pub fn start<F>(on_event: F) -> Result<Self, DesktopError>
    where
        F: Fn(WinEventKind) + Send + 'static,
    {
        const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
        const EVENT_OBJECT_DESTROY: u32 = 0x8001;
        const EVENT_OBJECT_SHOW: u32 = 0x8002;

        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<u32, String>>(1);
        let worker = std::thread::Builder::new()
            .name("seadive-winevent".to_string())
            .spawn(move || {
                // SAFETY: Calling `GetCurrentThreadId` and initializing a message queue before signaling ready.
                let tid = unsafe { GetCurrentThreadId() };
                let mut init_msg = MSG::default();
                unsafe {
                    let _ = PeekMessageW(&mut init_msg, None, 0, 0, PM_NOREMOVE);
                }

                WATCHER_CB.with(|slot| {
                    *slot.borrow_mut() = Some(Box::new(on_event));
                });

                let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
                // SAFETY: Out-of-context hooks on this thread's message loop; `HookGuard` unhooks before callback drop.
                let fg_hook = unsafe {
                    SetWinEventHook(
                        EVENT_SYSTEM_FOREGROUND,
                        EVENT_SYSTEM_FOREGROUND,
                        None,
                        Some(watcher_event_proc),
                        0,
                        0,
                        flags,
                    )
                };
                let obj_hook = unsafe {
                    SetWinEventHook(
                        EVENT_OBJECT_DESTROY,
                        EVENT_OBJECT_SHOW,
                        None,
                        Some(watcher_event_proc),
                        0,
                        0,
                        flags,
                    )
                };
                let _fg_guard = HookGuard(fg_hook);
                let _obj_guard = HookGuard(obj_hook);

                if fg_hook.0.is_null() && obj_hook.0.is_null() {
                    WATCHER_CB.with(|slot| {
                        *slot.borrow_mut() = None;
                    });
                    let _ = ready_tx.send(Err("SetWinEventHook returned null".to_string()));
                    return;
                }
                let _ = ready_tx.send(Ok(tid));

                let mut msg = MSG::default();
                // SAFETY: Blocks cleanly until `WM_QUIT` arrives on drop (0% idle CPU).
                while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                drop(_obj_guard);
                drop(_fg_guard);
                WATCHER_CB.with(|slot| {
                    *slot.borrow_mut() = None;
                });
            })
            .map_err(|err| DesktopError::PlatformError {
                operation: "WinEventWatcher::start",
                detail: err.to_string(),
            })?;

        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                thread_id,
                worker: Some(worker),
            }),
            Ok(Err(detail)) => {
                let _ = worker.join();
                Err(DesktopError::PlatformError {
                    operation: "WinEventWatcher::start",
                    detail,
                })
            }
            Err(_) => {
                let _ = worker.join();
                Err(DesktopError::PlatformError {
                    operation: "WinEventWatcher::start",
                    detail: "winevent watcher exited before initialization".to_string(),
                })
            }
        }
    }
}

impl Drop for WinEventWatcher {
    fn drop(&mut self) {
        if self.thread_id != 0 {
            // SAFETY: Posts `WM_QUIT` to the watcher thread's message loop so `GetMessageW` exits immediately.
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::enumerate_desktop_icons;

    #[test]
    fn desktop_icon_enumeration_returns_valid_rectangles() {
        let icons = enumerate_desktop_icons();
        for icon in icons {
            assert!(!icon.name.is_empty());
            assert!(icon.rect.is_valid(), "invalid icon rect: {icon:?}");
        }
    }

    #[test]
    fn wait_for_window_event_returns_boundedly_on_timeout() {
        let t0 = std::time::Instant::now();
        let _ = super::wait_for_window_event(std::time::Duration::from_millis(30));
        assert!(t0.elapsed() < std::time::Duration::from_millis(500));
    }

    #[test]
    fn win_event_watcher_starts_and_drops_immediately() {
        let t0 = std::time::Instant::now();
        let watcher = super::WinEventWatcher::start(|_| {});
        assert!(
            watcher.is_ok(),
            "watcher failed to start: {:?}",
            watcher.err()
        );
        drop(watcher);
        assert!(t0.elapsed() < std::time::Duration::from_millis(300));
    }
}
