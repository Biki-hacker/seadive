use std::sync::OnceLock;

use seadive_core::{DesktopError, VirtualScreenBounds, WindowId};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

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
