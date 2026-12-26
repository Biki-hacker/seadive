use std::sync::OnceLock;

use seadive_core::{DesktopError, Rect, VirtualScreenBounds, WindowId};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, GetDpiForWindow,
    MDT_EFFECTIVE_DPI, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};
use windows::core::BOOL;

const MONITORINFOF_PRIMARY_FLAG: u32 = 1;

/// Physical pixel bounds, work area, and effective DPI for a single active display monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorDisplayInfo {
    pub rect: Rect,
    pub work_area: Rect,
    pub dpi: u32,
    pub is_primary: bool,
}

unsafe extern "system" fn collect_monitor_cb(
    hmon: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let out = unsafe { &mut *(data.0 as *mut Vec<MonitorDisplayInfo>) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `hmon` comes from `EnumDisplayMonitors` and `info.cbSize` is initialized.
    if unsafe { GetMonitorInfoW(hmon, &mut info) }.as_bool() {
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let dpi = if unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }
            .is_ok()
            && dpi_x > 0
        {
            dpi_x
        } else {
            96
        };
        let rect = Rect {
            left: info.rcMonitor.left,
            top: info.rcMonitor.top,
            right: info.rcMonitor.right,
            bottom: info.rcMonitor.bottom,
        };
        let work_area = Rect {
            left: info.rcWork.left,
            top: info.rcWork.top,
            right: info.rcWork.right,
            bottom: info.rcWork.bottom,
        };
        if rect.is_valid() {
            out.push(MonitorDisplayInfo {
                rect,
                work_area: if work_area.is_valid() {
                    work_area
                } else {
                    rect
                },
                dpi,
                is_primary: (info.dwFlags & MONITORINFOF_PRIMARY_FLAG) != 0,
            });
        }
    }
    BOOL(1)
}

/// Enumerates connected monitors with physical pixel rects and Per-Monitor effective DPI.
#[must_use]
pub fn enumerate_monitors() -> Vec<MonitorDisplayInfo> {
    enable_per_monitor_v2_dpi();
    let mut list: Vec<MonitorDisplayInfo> = Vec::new();
    // SAFETY: `collect_monitor_cb` borrows `list` strictly during this synchronous enumeration.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor_cb),
            LPARAM((&raw mut list) as isize),
        );
    }
    if list.is_empty()
        && let Ok(b) = virtual_screen_bounds()
    {
        let fallback = Rect {
            left: b.left,
            top: b.top,
            right: b.left + b.width,
            bottom: b.top + b.height,
        };
        list.push(MonitorDisplayInfo {
            rect: fallback,
            work_area: fallback,
            dpi: 96,
            is_primary: true,
        });
    }
    list
}

static DPI_INIT: OnceLock<()> = OnceLock::new();

/// Enables Per-Monitor V2 DPI awareness for the current process idempotently.
pub fn enable_per_monitor_v2_dpi() {
    DPI_INIT.get_or_init(|| {
        // SAFETY: `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2` is a process-wide Win32 constant;
        // if awareness was already configured by a manifest or earlier call, Win32 returns an
        // error which we intentionally ignore because process awareness is already active.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
    });
}

/// Returns the DPI for `hwnd`, defaulting to `96` if the handle is invalid or reports `0`.
pub(crate) fn hwnd_dpi(hwnd: HWND) -> u32 {
    // SAFETY: `GetDpiForWindow` accepts any HWND and returns 0 when unavailable.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 { 96 } else { dpi }
}

/// Returns the DPI for `window`.
#[must_use]
pub fn window_dpi(window: WindowId) -> u32 {
    hwnd_dpi(HWND(window.0 as *mut _))
}

/// Returns the bounding rectangle of the full Windows virtual desktop across all monitors.
pub fn virtual_screen_bounds() -> Result<VirtualScreenBounds, DesktopError> {
    enable_per_monitor_v2_dpi();
    // SAFETY: `GetSystemMetrics` reads global display metrics without pointer arguments.
    let (left, top, width, height) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };

    if width <= 0 || height <= 0 {
        return Err(DesktopError::PlatformError {
            operation: "GetSystemMetrics",
            detail: format!("invalid virtual screen dimensions {width}x{height}"),
        });
    }

    Ok(VirtualScreenBounds {
        left,
        top,
        width,
        height,
    })
}
