//! Native Windows 11 DWM window chrome, system backdrop, theme detection, and motion preference.

use std::mem::size_of;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMSBT_MAINWINDOW, DWMSBT_NONE,
    DWMSBT_TABBEDWINDOW, DWMSBT_TRANSIENTWINDOW, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR,
    DWMWA_COLOR_DEFAULT, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_TEXT_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_ROUND,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindow, MB_ICONERROR, MB_OK, MessageBoxW, SPI_GETCLIENTAREAANIMATION,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{BOOL, PCWSTR, w};

/// Supported Windows 11 Desktop Window Manager system backdrop materials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowBackdrop {
    None,
    Mica,
    MicaAlt,
    Acrylic,
}

impl WindowBackdrop {
    const fn to_dwm(self) -> DWM_SYSTEMBACKDROP_TYPE {
        match self {
            Self::None => DWMSBT_NONE,
            Self::Mica => DWMSBT_MAINWINDOW,
            Self::MicaAlt => DWMSBT_TABBEDWINDOW,
            Self::Acrylic => DWMSBT_TRANSIENTWINDOW,
        }
    }
}

/// Declarative DWM non-client frame attributes synchronized with the active app theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowChromeOptions {
    pub dark: bool,
    pub caption_rgb: Option<(u8, u8, u8)>,
    pub border_rgb: Option<(u8, u8, u8)>,
    pub text_rgb: Option<(u8, u8, u8)>,
    pub backdrop: WindowBackdrop,
    pub round_corners: bool,
    pub extend_frame: bool,
}

const fn rgb_to_colorref(rgb: (u8, u8, u8)) -> u32 {
    (rgb.0 as u32) | ((rgb.1 as u32) << 8) | ((rgb.2 as u32) << 16)
}

/// Applies Windows 11 DWM frame styling (dark/light mode, rounded corners, caption/border/text
/// colors, and optional backdrop) to a top-level `HWND`.
///
/// Returns `true` if `hwnd_raw` referred to a live window and the primary dark-mode attribute
/// call was dispatched. Unsupported attributes on older Windows builds are ignored safely.
pub fn apply_window_chrome(hwnd_raw: isize, opts: &WindowChromeOptions) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    let hwnd = HWND(hwnd_raw as *mut _);
    // SAFETY: `IsWindow` safely validates whether `hwnd` currently refers to a live window.
    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }

    let dark = BOOL::from(opts.dark);
    // SAFETY: `dark` is a stack `BOOL` matching `DWMWA_USE_IMMERSIVE_DARK_MODE`.
    let primary_ok = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            size_of::<BOOL>() as u32,
        )
    }
    .is_ok();

    let corner: DWM_WINDOW_CORNER_PREFERENCE = if opts.round_corners {
        DWMWCP_ROUND
    } else {
        DWMWCP_DEFAULT
    };
    // SAFETY: `corner` is a stack `DWM_WINDOW_CORNER_PREFERENCE` (`i32` ABI).
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const corner).cast(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    };

    let caption = opts
        .caption_rgb
        .map_or(DWMWA_COLOR_DEFAULT, rgb_to_colorref);
    // SAFETY: `caption` is a stack `COLORREF` (`u32` ABI).
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&raw const caption).cast(),
            size_of::<u32>() as u32,
        )
    };

    let border = opts.border_rgb.map_or(DWMWA_COLOR_DEFAULT, rgb_to_colorref);
    // SAFETY: `border` is a stack `COLORREF` (`u32` ABI).
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const border).cast(),
            size_of::<u32>() as u32,
        )
    };

    let text = opts.text_rgb.map_or(DWMWA_COLOR_DEFAULT, rgb_to_colorref);
    // SAFETY: `text` is a stack `COLORREF` (`u32` ABI).
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&raw const text).cast(),
            size_of::<u32>() as u32,
        )
    };

    if opts.backdrop != WindowBackdrop::None {
        let backdrop = opts.backdrop.to_dwm();
        // SAFETY: `backdrop` is a stack `DWM_SYSTEMBACKDROP_TYPE` (`i32` ABI).
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&raw const backdrop).cast(),
                size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
            )
        };
    }

    if opts.extend_frame {
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        // SAFETY: `margins` is valid stack storage passed by pointer to `DwmExtendFrameIntoClientArea`.
        let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) };
    }

    primary_ok
}

/// Displays a modal Win32 error message box (useful for GUI builds without an attached console).
pub fn show_error_dialog(title: &str, message: &str) {
    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let msg_w: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: Both buffers are null-terminated UTF-16 slices alive for the synchronous dialog call.
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(msg_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// Reads the Windows per-user app theme preference (`AppsUseLightTheme`).
/// Returns `true` when dark mode is preferred (or when the registry value is absent).
#[must_use]
pub fn system_uses_dark_mode() -> bool {
    let mut value: u32 = 0;
    let mut size: u32 = size_of::<u32>() as u32;
    // SAFETY: `value` is a stack `u32` and `size` holds its exact byte capacity; `RRF_RT_REG_DWORD`
    // enforces a 4-byte DWORD read.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&raw mut size),
        )
    };
    if status.is_ok() { value == 0 } else { true }
}

/// Returns `true` on Windows 11 (build 22000+) where Mica system backdrop is supported.
#[must_use]
pub fn is_windows_11_or_newer() -> bool {
    let mut buf = [0u16; 32];
    let mut bytes = (buf.len() * size_of::<u16>()) as u32;
    // SAFETY: Reading `CurrentBuildNumber` into a fixed stack UTF-16 buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status.is_err() {
        return false;
    }
    let len = (bytes as usize / size_of::<u16>()).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..len]);
    s.trim_end_matches('\0')
        .trim()
        .parse::<u32>()
        .is_ok_and(|build| build >= 22_000)
}

/// Returns `true` when Windows reports that client-area animations are disabled
/// (`SPI_GETCLIENTAREAANIMATION == FALSE`).
#[must_use]
pub fn system_prefers_reduced_motion() -> bool {
    let mut enabled: u32 = 1;
    // SAFETY: `enabled` is a stack `BOOL`/`DWORD` matching `SPI_GETCLIENTAREAANIMATION`.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut enabled).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    ok && enabled == 0
}
