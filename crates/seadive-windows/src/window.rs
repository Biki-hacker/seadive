use std::mem::size_of;
use std::path::Path;

use seadive_core::{DesktopError, Rect, ScreenPoint, WindowId, WindowInfo};
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT, RPC_E_CHANGED_MODE,
};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, FindWindowExW, GWL_EXSTYLE, GetClassNameW, GetClientRect,
    GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowLongW, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, OBJID_CLIENT,
    SM_CXSCREEN, SM_CYSCREEN, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
    WS_EX_TRANSPARENT,
};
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

    // SAFETY: `IsWindowVisible` and `GetWindowLongW` probe window flags of `hwnd`.
    if !unsafe { IsWindowVisible(hwnd).as_bool() } || is_window_cloaked(hwnd) {
        return BOOL(1);
    }
    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    if (ex_style & WS_EX_TRANSPARENT.0) != 0 {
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
}
