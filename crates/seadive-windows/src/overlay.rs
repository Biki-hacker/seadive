//! Pure-Win32 + CPU `Direct2D`/`DirectWrite` click-through overlays for Guide steps & questions.

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use seadive_core::{DesktopError, Rect, ScreenPoint, VirtualScreenBounds};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_END_CLOSED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1CreateFactory, ID2D1DCRenderTarget,
    ID2D1Factory, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory,
    IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SelectObject,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, TME_LEAVE,
    TRACKMOUSEEVENT, TrackMouseEvent, UnregisterHotKey, VK_LBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetCursorPos, GetMessageW, GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, IDC_HAND, KillTimer,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW, SPI_GETWORKAREA, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetCursor, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage,
    ULW_ALPHA, UpdateLayeredWindow, WM_APP, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_HOTKEY,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::dpi::virtual_screen_bounds;
use crate::window::primary_monitor_rect;

const WM_APP_UPDATE_CUE: u32 = WM_APP + 1;
const WM_APP_CLEAR: u32 = WM_APP + 2;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const HOTKEY_DISMISS_ID: i32 = 1;
const HOTKEY_APPROVE_ID: i32 = 2;
const HOTKEY_DENY_ID: i32 = 3;
const TIMER_TYPEWRITER_ID: usize = 1;
const TIMER_TYPEWRITER_MS: u32 = 24;
const CHARS_PER_TICK: usize = 2;
const CARD_MAX_WIDTH: f32 = 360.0;
const CARD_MIN_WIDTH: f32 = 190.0;
const ACTION_BAR_H: f32 = 38.0;

/// Highlight shape drawn over a target desktop/browser region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HighlightShape {
    RoundedBox,
    Circle,
    Text,
}

/// Semantic accent palette for overlay shapes, arrows, badges, and cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayIntent {
    GuideInstruction,
    UserQuestion,
    Completed,
    Warning,
}

/// Single highlighted target control/region rendered on the screen overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayTarget {
    pub rect: Rect,
    pub shape: HighlightShape,
    pub intent: OverlayIntent,
    pub step_number: Option<u32>,
    pub label: Option<String>,
}

/// Explicit directional arrow drawn between two screen points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayArrow {
    pub from: ScreenPoint,
    pub to: ScreenPoint,
    pub intent: OverlayIntent,
    pub label: Option<String>,
}

/// Action emitted when the user clicks an overlay button or presses its global hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayAction {
    Dismiss,
    Approve,
    Deny,
}

/// Interactive controls attached to an overlay card (or compact pill when card-less).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OverlayActions {
    #[default]
    None,
    Dismiss,
    ConfirmYesNo,
}

/// Complete instruction, annotation, or user-question cue pushed to [`OverlayHandle`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayCue {
    pub title: String,
    pub message: String,
    pub hint: Option<String>,
    pub intent: OverlayIntent,
    pub step_progress: Option<(u32, u32)>,
    pub targets: Vec<OverlayTarget>,
    pub arrows: Vec<OverlayArrow>,
    pub animate_typing: bool,
    pub centered: bool,
    pub actions: OverlayActions,
}

/// Incremental UTF-8 typewriter text animation state (`0%` CPU once complete).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypewriterReveal {
    full_text: String,
    total_chars: usize,
    visible_chars: usize,
}

impl TypewriterReveal {
    /// Initializes typing state (empty when `animate == true`, full text otherwise).
    #[must_use]
    pub fn new(text: impl Into<String>, animate: bool) -> Self {
        let full_text = text.into();
        let total_chars = full_text.chars().count();
        Self {
            full_text,
            total_chars,
            visible_chars: if animate { 0 } else { total_chars },
        }
    }

    /// Advances reveal by `delta_chars`; returns `true` when additional characters became visible.
    pub fn advance(&mut self, delta_chars: usize) -> bool {
        if self.visible_chars >= self.total_chars || delta_chars == 0 {
            return false;
        }
        self.visible_chars = self
            .visible_chars
            .saturating_add(delta_chars)
            .min(self.total_chars);
        true
    }

    /// Returns the currently revealed UTF-8 slice without ever splitting a code point.
    #[must_use]
    pub fn visible_slice(&self) -> &str {
        if self.visible_chars >= self.total_chars {
            return &self.full_text;
        }
        match self.full_text.char_indices().nth(self.visible_chars) {
            Some((byte_idx, _)) => &self.full_text[..byte_idx],
            None => &self.full_text,
        }
    }

    /// Returns `true` when all characters are visible and animation ticks can stop.
    #[must_use]
    pub const fn is_finished(&self) -> bool {
        self.visible_chars >= self.total_chars
    }
}

/// Picks `Circle` for compact/square controls (`<= 52 px`) and `RoundedBox` for wider fields.
#[must_use]
pub const fn choose_highlight_shape(rect: Rect) -> HighlightShape {
    let w = rect.width();
    let h = rect.height();
    if w > 0 && h > 0 && w <= 52 && h <= 52 && (w - h).abs() <= 20 {
        HighlightShape::Circle
    } else {
        HighlightShape::RoundedBox
    }
}

/// Computes compact screen-clamped coordinates for a floating rounded text box avoiding `target`.
#[must_use]
pub fn compute_compact_callout_rect(
    bounds: VirtualScreenBounds,
    target: Option<Rect>,
    content_w: i32,
    content_h: i32,
) -> Rect {
    let margin = 12i32;
    let gap = 18i32;
    let w = content_w.clamp(120, (bounds.width - margin * 2).max(120));
    let h = content_h.clamp(48, (bounds.height - margin * 2).max(48));

    let min_x = bounds.left + margin;
    let max_x = (bounds.left + bounds.width - w - margin).max(min_x);
    let min_y = bounds.top + margin;
    let max_y = (bounds.top + bounds.height - h - margin).max(min_y);

    let Some(t) = target else {
        let right_dock_x = (bounds.left + bounds.width - w - 28).clamp(min_x, max_x);
        let top_dock_y = (bounds.top + 36).clamp(min_y, max_y);
        return Rect {
            left: right_dock_x,
            top: top_dock_y,
            right: right_dock_x + w,
            bottom: top_dock_y + h,
        };
    };

    let t_center_x = t.left + t.width() / 2;
    let pref_x = (t_center_x - w / 2).clamp(min_x, max_x);

    // Prefer below target; if insufficient space below, flip above; else dock aside.
    let below_y = t.bottom + gap;
    let above_y = t.top - gap - h;
    let top = if below_y + h <= bounds.top + bounds.height - margin {
        below_y
    } else if above_y >= min_y {
        above_y
    } else {
        (t.top + t.height() / 2 - h / 2).clamp(min_y, max_y)
    };

    Rect {
        left: pref_x,
        top,
        right: pref_x + w,
        bottom: top + h,
    }
}

/// Computes directional leader arrow endpoints from `callout` edge toward `target` edge.
#[must_use]
pub fn compute_arrow_endpoints(callout: Rect, target: Rect) -> (ScreenPoint, ScreenPoint) {
    let call_cx = callout.left + callout.width() / 2;
    let call_cy = callout.top + callout.height() / 2;
    let targ_cx = target.left + target.width() / 2;
    let targ_cy = target.top + target.height() / 2;

    if callout.bottom <= target.top {
        (
            ScreenPoint {
                x: call_cx,
                y: callout.bottom,
            },
            ScreenPoint {
                x: targ_cx,
                y: target.top,
            },
        )
    } else if callout.top >= target.bottom {
        (
            ScreenPoint {
                x: call_cx,
                y: callout.top,
            },
            ScreenPoint {
                x: targ_cx,
                y: target.bottom,
            },
        )
    } else if callout.right <= target.left {
        (
            ScreenPoint {
                x: callout.right,
                y: call_cy,
            },
            ScreenPoint {
                x: target.left,
                y: targ_cy,
            },
        )
    } else {
        (
            ScreenPoint {
                x: callout.left,
                y: call_cy,
            },
            ScreenPoint {
                x: target.right,
                y: targ_cy,
            },
        )
    }
}

/// Non-blocking edge check for left mouse clicks inside padded `target` (used by `Guide` mode).
#[must_use]
pub fn poll_left_click_inside_rect(target: Rect, was_down: &mut bool) -> bool {
    // SAFETY: Standard virtual-key poll requiring no pointers.
    let is_down = unsafe { (GetAsyncKeyState(i32::from(VK_LBUTTON.0)) as u16 & 0x8000) != 0 };
    let rising_edge = is_down && !*was_down;
    *was_down = is_down;
    if !rising_edge {
        return false;
    }

    let mut pt = POINT::default();
    // SAFETY: `pt` is valid stack storage for `GetCursorPos`.
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return false;
    }
    if !target.is_valid() {
        return false;
    }
    let pad = 10;
    let padded = Rect {
        left: target.left.saturating_sub(pad),
        top: target.top.saturating_sub(pad),
        right: target.right.saturating_add(pad),
        bottom: target.bottom.saturating_add(pad),
    };
    padded.contains(pt.x, pt.y)
}

/// Thread-safe handle driving an isolated click-through `Direct2D` layered overlay window.
pub struct OverlayHandle {
    hwnd_raw: isize,
    alive: Arc<AtomicBool>,
    shared_cue: Arc<Mutex<Option<OverlayCue>>>,
    worker: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for OverlayHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OverlayHandle")
            .field("hwnd_raw", &self.hwnd_raw)
            .finish_non_exhaustive()
    }
}

/// Computes a centered callout rect inside `work_area` (used for Yes/No confirmation overlays).
#[must_use]
pub fn compute_centered_callout_rect(work_area: Rect, content_w: i32, content_h: i32) -> Rect {
    let margin = 16i32;
    let max_w = (work_area.width() - margin * 2).max(160);
    let max_h = (work_area.height() - margin * 2).max(80);
    let w = content_w.clamp(160, max_w);
    let h = content_h.clamp(80, max_h);
    let left = work_area.left + (work_area.width() - w) / 2;
    let top = work_area.top + (work_area.height() - h) / 2;
    Rect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn overlay_work_area() -> Rect {
    let mut rc = RECT::default();
    // SAFETY: Standard Win32 query writing into valid stack `RECT`.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&raw mut rc).cast()),
            Default::default(),
        )
    };
    if ok.is_ok() && rc.right > rc.left && rc.bottom > rc.top {
        return Rect {
            left: rc.left,
            top: rc.top,
            right: rc.right,
            bottom: rc.bottom,
        };
    }
    let primary = primary_monitor_rect();
    if primary.right > primary.left && primary.bottom > primary.top {
        return primary;
    }
    let b = virtual_screen_bounds().unwrap_or(VirtualScreenBounds {
        left: 0,
        top: 0,
        width: 1920,
        height: 1080,
    });
    Rect {
        left: b.left,
        top: b.top,
        right: b.left + b.width,
        bottom: b.top + b.height,
    }
}

impl OverlayHandle {
    /// Spawns the `seadive-overlay` Win32 message-loop thread (`SW_HIDE` until first cue).
    pub fn spawn() -> Result<Self, DesktopError> {
        Self::spawn_with_actions(|_| {})
    }

    /// Spawns the `seadive-overlay` thread with a callback receiving button clicks & global hotkeys.
    pub fn spawn_with_actions(
        on_action: impl Fn(OverlayAction) + Send + 'static,
    ) -> Result<Self, DesktopError> {
        crate::dpi::enable_per_monitor_v2_dpi();
        let alive = Arc::new(AtomicBool::new(true));
        let worker_alive = Arc::clone(&alive);
        let shared_cue: Arc<Mutex<Option<OverlayCue>>> = Arc::new(Mutex::new(None));
        let worker_cue = Arc::clone(&shared_cue);
        let action_cb: Arc<dyn Fn(OverlayAction) + Send + Sync> = {
            let guarded = Mutex::new(on_action);
            Arc::new(move |action| {
                let cb = guarded
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                cb(action);
            })
        };
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<isize, DesktopError>>(1);

        let worker = std::thread::Builder::new()
            .name("seadive-overlay".to_string())
            .spawn(move || run_overlay_thread(worker_alive, worker_cue, action_cb, init_tx))
            .map_err(|err| DesktopError::PlatformError {
                operation: "OverlayHandle::spawn",
                detail: err.to_string(),
            })?;

        match init_rx.recv() {
            Ok(Ok(hwnd_raw)) => Ok(Self {
                hwnd_raw,
                alive,
                shared_cue,
                worker: Some(worker),
            }),
            Ok(Err(err)) => {
                let _ = worker.join();
                Err(err)
            }
            Err(_) => {
                let _ = worker.join();
                Err(DesktopError::PlatformError {
                    operation: "OverlayHandle::spawn",
                    detail: "seadive-overlay thread exited before initializing HWND".to_string(),
                })
            }
        }
    }

    /// Displays or updates the active click-through instruction / user-question cue.
    pub fn show(&self, cue: OverlayCue) -> Result<(), DesktopError> {
        if let Ok(mut guard) = self.shared_cue.lock() {
            *guard = Some(cue);
        }
        if !self.alive.load(Ordering::Acquire) {
            return Ok(());
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        // SAFETY: `hwnd` belongs to our live `seadive-overlay` thread until `WM_NCDESTROY` clears `alive`.
        unsafe { PostMessageW(Some(hwnd), WM_APP_UPDATE_CUE, WPARAM(0), LPARAM(0)) }.map_err(
            |err| DesktopError::PlatformError {
                operation: "OverlayHandle::show",
                detail: err.to_string(),
            },
        )
    }

    /// Hides the overlay immediately and stops any animation timer (`0%` idle CPU).
    pub fn clear(&self) -> Result<(), DesktopError> {
        if let Ok(mut guard) = self.shared_cue.lock() {
            *guard = None;
        }
        if !self.alive.load(Ordering::Acquire) {
            return Ok(());
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        // SAFETY: `hwnd` belongs to our live `seadive-overlay` thread until `WM_NCDESTROY` clears `alive`.
        unsafe { PostMessageW(Some(hwnd), WM_APP_CLEAR, WPARAM(0), LPARAM(0)) }.map_err(|err| {
            DesktopError::PlatformError {
                operation: "OverlayHandle::clear",
                detail: err.to_string(),
            }
        })
    }
}

impl Drop for OverlayHandle {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.shared_cue.lock() {
            *guard = None;
        }
        if self.alive.load(Ordering::Acquire) {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            // SAFETY: Signals the dedicated overlay window to close cleanly before joining its thread.
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct CachedDib {
    hdc: HDC,
    hbmp: HBITMAP,
    prev_bmp: HGDIOBJ,
    width: i32,
    height: i32,
}

impl Drop for CachedDib {
    fn drop(&mut self) {
        // SAFETY: Restores prior bitmap, deletes owned DIB section, then deletes memory DC.
        unsafe {
            let _ = SelectObject(self.hdc, self.prev_bmp);
            let _ = DeleteObject(self.hbmp.into());
            let _ = DeleteDC(self.hdc);
        }
    }
}

struct OverlayBrushes {
    bg_pill: ID2D1SolidColorBrush,
    fg_light: ID2D1SolidColorBrush,
    white: ID2D1SolidColorBrush,
    dark: ID2D1SolidColorBrush,
    halo: ID2D1SolidColorBrush,
    card_bg: ID2D1SolidColorBrush,
    hint_fg: ID2D1SolidColorBrush,
    accent: ID2D1SolidColorBrush,
    glow: ID2D1SolidColorBrush,
}

unsafe fn make_brush(
    dc_target: &ID2D1DCRenderTarget,
    color: D2D1_COLOR_F,
    operation: &'static str,
) -> Result<ID2D1SolidColorBrush, DesktopError> {
    // SAFETY: Caller initializes brushes on a valid `ID2D1DCRenderTarget`.
    unsafe { dc_target.CreateSolidColorBrush(&color, None) }.map_err(|e| {
        DesktopError::PlatformError {
            operation,
            detail: e.to_string(),
        }
    })
}

struct RendererResources {
    d2d_factory: ID2D1Factory,
    dc_target: ID2D1DCRenderTarget,
    dwrite_factory: IDWriteFactory,
    title_format: IDWriteTextFormat,
    body_format: IDWriteTextFormat,
    hint_format: IDWriteTextFormat,
    badge_format: IDWriteTextFormat,
    brushes: OverlayBrushes,
    cached_dib: Option<CachedDib>,
}

impl RendererResources {
    fn ensure_dib(&mut self, dw: i32, dh: i32) -> Option<HDC> {
        if let Some(existing) = &self.cached_dib
            && existing.width == dw
            && existing.height == dh
        {
            return Some(existing.hdc);
        }
        self.cached_dib = None;
        // SAFETY: Allocates a top-down 32bpp BGRA DIB section selected into a compatible DC.
        unsafe {
            let hdc = CreateCompatibleDC(None);
            if hdc.is_invalid() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: dw,
                    biHeight: -dh,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let hbmp = match CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(b) => b,
                Err(_) => {
                    let _ = DeleteDC(hdc);
                    return None;
                }
            };
            let prev_bmp = SelectObject(hdc, hbmp.into());
            self.cached_dib = Some(CachedDib {
                hdc,
                hbmp,
                prev_bmp,
                width: dw,
                height: dh,
            });
            Some(hdc)
        }
    }

    fn create() -> Result<Self, DesktopError> {
        // SAFETY: Single-threaded CPU Direct2D & shared DirectWrite initialization on overlay thread.
        unsafe {
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).map_err(|e| {
                    DesktopError::PlatformError {
                        operation: "D2D1CreateFactory",
                        detail: e.to_string(),
                    }
                })?;

            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let dc_target = d2d_factory.CreateDCRenderTarget(&rt_props).map_err(|e| {
                DesktopError::PlatformError {
                    operation: "ID2D1Factory::CreateDCRenderTarget",
                    detail: e.to_string(),
                }
            })?;

            let brushes = OverlayBrushes {
                bg_pill: make_brush(
                    &dc_target,
                    d2d_color(0.06, 0.09, 0.16, 0.94),
                    "CreateSolidColorBrush(bg_pill)",
                )?,
                fg_light: make_brush(
                    &dc_target,
                    d2d_color(0.95, 0.97, 0.99, 1.0),
                    "CreateSolidColorBrush(fg_light)",
                )?,
                white: make_brush(
                    &dc_target,
                    d2d_color(1.0, 1.0, 1.0, 1.0),
                    "CreateSolidColorBrush(white)",
                )?,
                dark: make_brush(
                    &dc_target,
                    d2d_color(0.06, 0.09, 0.16, 0.96),
                    "CreateSolidColorBrush(dark)",
                )?,
                halo: make_brush(
                    &dc_target,
                    d2d_color(0.03, 0.05, 0.10, 0.88),
                    "CreateSolidColorBrush(halo)",
                )?,
                card_bg: make_brush(
                    &dc_target,
                    d2d_color(0.06, 0.09, 0.16, 0.92),
                    "CreateSolidColorBrush(card_bg)",
                )?,
                hint_fg: make_brush(
                    &dc_target,
                    d2d_color(0.65, 0.72, 0.82, 1.0),
                    "CreateSolidColorBrush(hint_fg)",
                )?,
                accent: make_brush(
                    &dc_target,
                    d2d_color(0.22, 0.74, 0.97, 1.0),
                    "CreateSolidColorBrush(accent)",
                )?,
                glow: make_brush(
                    &dc_target,
                    d2d_color(0.22, 0.74, 0.97, 0.25),
                    "CreateSolidColorBrush(glow)",
                )?,
            };

            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| DesktopError::PlatformError {
                    operation: "DWriteCreateFactory",
                    detail: e.to_string(),
                })?;

            let title_format = dwrite_factory
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    13.0,
                    w!("en-US"),
                )
                .map_err(|e| DesktopError::PlatformError {
                    operation: "CreateTextFormat(title)",
                    detail: e.to_string(),
                })?;

            let body_format = dwrite_factory
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    15.0,
                    w!("en-US"),
                )
                .map_err(|e| DesktopError::PlatformError {
                    operation: "CreateTextFormat(body)",
                    detail: e.to_string(),
                })?;
            let _ = body_format.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);

            let hint_format = dwrite_factory
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    12.0,
                    w!("en-US"),
                )
                .map_err(|e| DesktopError::PlatformError {
                    operation: "CreateTextFormat(hint)",
                    detail: e.to_string(),
                })?;

            let badge_format = dwrite_factory
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    13.0,
                    w!("en-US"),
                )
                .map_err(|e| DesktopError::PlatformError {
                    operation: "CreateTextFormat(badge)",
                    detail: e.to_string(),
                })?;
            let _ = badge_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);

            Ok(Self {
                d2d_factory,
                dc_target,
                dwrite_factory,
                title_format,
                body_format,
                hint_format,
                badge_format,
                brushes,
                cached_dib: None,
            })
        }
    }
}

struct WindowState {
    alive: Arc<AtomicBool>,
    ncdestroy_freed: Arc<AtomicBool>,
    shared_cue: Arc<Mutex<Option<OverlayCue>>>,
    on_action: Arc<dyn Fn(OverlayAction) + Send + Sync>,
    active_cue: Option<OverlayCue>,
    typewriter: Option<TypewriterReveal>,
    hwnd_shown: bool,
    parent_hwnd: HWND,
    ctrl_hwnd: HWND,
    ctrl_shown: bool,
    ctrl_buttons: Vec<(Rect, OverlayAction, &'static str)>,
    ctrl_hover: Option<usize>,
    ctrl_pressed: Option<usize>,
    ctrl_tracking_leave: bool,
    ctrl_dib: Option<CachedDib>,
    ctrl_renderer: Option<ID2D1DCRenderTarget>,
    ctrl_brush: Option<ID2D1SolidColorBrush>,
    registered_actions: OverlayActions,
    renderer: RendererResources,
}

const fn d2d_color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

const fn intent_accent(intent: OverlayIntent) -> D2D1_COLOR_F {
    match intent {
        OverlayIntent::GuideInstruction => d2d_color(0.22, 0.74, 0.97, 1.0), // Cyan #38BDF8
        OverlayIntent::UserQuestion => d2d_color(0.98, 0.75, 0.14, 1.0),     // Amber #FBBF24
        OverlayIntent::Completed => d2d_color(0.20, 0.83, 0.60, 1.0),        // Emerald #34D399
        OverlayIntent::Warning => d2d_color(0.98, 0.44, 0.52, 1.0),          // Coral #FB7185
    }
}

fn d2d_pt(x: f32, y: f32) -> impl Into<D2D1_ELLIPSE> {
    let mut e = D2D1_ELLIPSE::default();
    e.point.x = x;
    e.point.y = y;
    e
}

struct MeasuredPill {
    layout: windows::Win32::Graphics::DirectWrite::IDWriteTextLayout,
    rect: Rect,
    accent: D2D1_COLOR_F,
}

unsafe fn prepare_label_pill(
    dwrite: &IDWriteFactory,
    font: &IDWriteTextFormat,
    text: &str,
    anchor: ScreenPoint,
    prefer_above: bool,
    accent: D2D1_COLOR_F,
    bounds: VirtualScreenBounds,
) -> Option<MeasuredPill> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let wide: Vec<u16> = trimmed.encode_utf16().collect();
    // SAFETY: Caller holds valid DirectWrite factory & text format on overlay thread.
    let layout = unsafe { dwrite.CreateTextLayout(&wide, font, 240.0, 64.0) }.ok()?;
    let mut metrics = DWRITE_TEXT_METRICS::default();
    // SAFETY: `metrics` is valid out-param storage.
    unsafe { layout.GetMetrics(&mut metrics) }.ok()?;

    let w = (metrics.widthIncludingTrailingWhitespace + 18.0)
        .ceil()
        .clamp(44.0, 256.0) as i32;
    let h = (metrics.height + 10.0).ceil().clamp(24.0, 74.0) as i32;
    let margin = 8i32;
    let min_x = bounds.left + margin;
    let max_x = (bounds.left + bounds.width - w - margin).max(min_x);
    let min_y = bounds.top + margin;
    let max_y = (bounds.top + bounds.height - h - margin).max(min_y);

    let left = (anchor.x - w / 2).clamp(min_x, max_x);
    let top = if prefer_above {
        let candidate = anchor.y - h - 8;
        if candidate >= min_y {
            candidate
        } else {
            (anchor.y + 8).clamp(min_y, max_y)
        }
    } else {
        (anchor.y - h / 2).clamp(min_y, max_y)
    };
    Some(MeasuredPill {
        layout,
        rect: Rect {
            left,
            top,
            right: left + w,
            bottom: top + h,
        },
        accent,
    })
}

unsafe fn draw_pill(renderer: &RendererResources, pill: &MeasuredPill, dirty: Rect) {
    let to_x = |sx: i32| (sx - dirty.left) as f32;
    let to_y = |sy: i32| (sy - dirty.top) as f32;
    // SAFETY: Valid active BeginDraw render target & cached brushes owned by `renderer`.
    unsafe {
        renderer.brushes.accent.SetColor(&pill.accent);
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: to_x(pill.rect.left),
                top: to_y(pill.rect.top),
                right: to_x(pill.rect.right),
                bottom: to_y(pill.rect.bottom),
            },
            radiusX: 7.0,
            radiusY: 7.0,
        };
        renderer
            .dc_target
            .FillRoundedRectangle(&rr, &renderer.brushes.bg_pill);
        renderer
            .dc_target
            .DrawRoundedRectangle(&rr, &renderer.brushes.accent, 1.5, None);
        let org = d2d_pt(to_x(pill.rect.left) + 9.0, to_y(pill.rect.top) + 5.0).into();
        renderer.dc_target.DrawTextLayout(
            org.point,
            &pill.layout,
            &renderer.brushes.fg_light,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
    }
}

unsafe fn draw_arrow_segment(
    renderer: &RendererResources,
    from: ScreenPoint,
    to: ScreenPoint,
    accent: D2D1_COLOR_F,
    dirty: Rect,
) {
    let to_x = |sx: i32| (sx - dirty.left) as f32;
    let to_y = |sy: i32| (sy - dirty.top) as f32;
    // SAFETY: Valid active BeginDraw render target & cached brushes owned by `renderer`.
    unsafe {
        let mut glow = accent;
        glow.a = 0.28;
        renderer.brushes.accent.SetColor(&accent);
        renderer.brushes.glow.SetColor(&glow);
        let p0 = d2d_pt(to_x(from.x), to_y(from.y)).into();
        let p1 = d2d_pt(to_x(to.x), to_y(to.y)).into();
        renderer
            .dc_target
            .DrawLine(p0.point, p1.point, &renderer.brushes.glow, 9.0, None);
        renderer
            .dc_target
            .DrawLine(p0.point, p1.point, &renderer.brushes.halo, 6.0, None);
        renderer
            .dc_target
            .DrawLine(p0.point, p1.point, &renderer.brushes.accent, 3.0, None);

        let dx = p1.point.x - p0.point.x;
        let dy = p1.point.y - p0.point.y;
        let len = (dx * dx + dy * dy).sqrt().max(1.0);
        let ux = dx / len;
        let uy = dy / len;
        let px = -uy;
        let py = ux;
        let tip = p1.point;
        let left_wing = d2d_pt(tip.x - ux * 12.0 + px * 6.5, tip.y - uy * 12.0 + py * 6.5).into();
        let right_wing = d2d_pt(tip.x - ux * 12.0 - px * 6.5, tip.y - uy * 12.0 - py * 6.5).into();

        if let Ok(path) = renderer.d2d_factory.CreatePathGeometry()
            && let Ok(sink) = path.Open()
        {
            sink.BeginFigure(tip, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLines(&[left_wing.point, right_wing.point]);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                renderer
                    .dc_target
                    .FillGeometry(&path, &renderer.brushes.accent, None);
            }
        }
    }
}

fn circle_radii(rect: Rect) -> (f32, f32) {
    let w = rect.width().max(1) as f32;
    let h = rect.height().max(1) as f32;
    if (w - h).abs() <= 24.0 {
        let r = w.max(h) * 0.62 + 6.0;
        (r, r)
    } else {
        (w * 0.58 + 8.0, h * 0.60 + 8.0)
    }
}

fn expand_union(union: &mut Option<Rect>, r: Rect) {
    *union = Some(match *union {
        Some(u) => Rect {
            left: u.left.min(r.left),
            top: u.top.min(r.top),
            right: u.right.max(r.right),
            bottom: u.bottom.max(r.bottom),
        },
        None => r,
    });
}

fn sync_overlay_hotkeys(hwnd: HWND, state: &mut WindowState, next: OverlayActions) {
    if state.registered_actions == next {
        return;
    }
    // SAFETY: Manages hotkeys registered on our own overlay HWND.
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), HOTKEY_DISMISS_ID);
        let _ = UnregisterHotKey(Some(hwnd), HOTKEY_APPROVE_ID);
        let _ = UnregisterHotKey(Some(hwnd), HOTKEY_DENY_ID);
        match next {
            OverlayActions::None => {}
            OverlayActions::Dismiss => {
                let _ = RegisterHotKey(
                    Some(hwnd),
                    HOTKEY_DISMISS_ID,
                    MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                    u32::from(b'X'),
                );
            }
            OverlayActions::ConfirmYesNo => {
                let _ = RegisterHotKey(
                    Some(hwnd),
                    HOTKEY_APPROVE_ID,
                    MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                    u32::from(b'Y'),
                );
                let _ = RegisterHotKey(
                    Some(hwnd),
                    HOTKEY_DENY_ID,
                    MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                    u32::from(b'N'),
                );
            }
        }
    }
    state.registered_actions = next;
}

fn ensure_ctrl_dib(slot: &mut Option<CachedDib>, dw: i32, dh: i32) -> Option<HDC> {
    if let Some(existing) = slot.as_ref()
        && existing.width == dw
        && existing.height == dh
    {
        return Some(existing.hdc);
    }
    *slot = None;
    // SAFETY: Allocates a top-down 32bpp BGRA DIB for the clickable overlay buttons bar.
    unsafe {
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: dw,
                biHeight: -dh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let hbmp = match CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) => b,
            Err(_) => {
                let _ = DeleteDC(hdc);
                return None;
            }
        };
        let prev_bmp = SelectObject(hdc, hbmp.into());
        *slot = Some(CachedDib {
            hdc,
            hbmp,
            prev_bmp,
            width: dw,
            height: dh,
        });
        Some(hdc)
    }
}

fn hide_ctrl_window(state: &mut WindowState) {
    state.ctrl_shown = false;
    state.ctrl_buttons.clear();
    state.ctrl_hover = None;
    state.ctrl_pressed = None;
    state.ctrl_tracking_leave = false;
    state.ctrl_dib = None;
    if !state.ctrl_hwnd.0.is_null() {
        // SAFETY: Hides sibling interactive buttons bar cleanly.
        unsafe {
            let _ = ShowWindow(state.ctrl_hwnd, SW_HIDE);
        }
    }
}

fn render_ctrl_bar(
    state: &mut WindowState,
    bar_screen_x: i32,
    bar_screen_y: i32,
    bar_w: i32,
    bar_h: i32,
) {
    if state.ctrl_hwnd.0.is_null() || state.ctrl_buttons.is_empty() || bar_w <= 0 || bar_h <= 0 {
        hide_ctrl_window(state);
        return;
    }
    let Some(hdc_mem) = ensure_ctrl_dib(&mut state.ctrl_dib, bar_w, bar_h) else {
        return;
    };
    let (Some(rt), Some(brush)) = (state.ctrl_renderer.as_ref(), state.ctrl_brush.as_ref()) else {
        return;
    };
    let local_rc = RECT {
        left: 0,
        top: 0,
        right: bar_w,
        bottom: bar_h,
    };
    // SAFETY: Draws crisp Direct2D interactive buttons on our sibling non-click-through layered HWND.
    unsafe {
        if rt.BindDC(hdc_mem, &local_rc).is_ok() {
            rt.BeginDraw();
            rt.Clear(Some(&d2d_color(0.0, 0.0, 0.0, 0.0)));
            for (idx, (rect, action, label)) in state.ctrl_buttons.iter().enumerate() {
                let hovered = state.ctrl_hover == Some(idx);
                let pressed = state.ctrl_pressed == Some(idx);
                let accent = match action {
                    OverlayAction::Approve => d2d_color(0.20, 0.83, 0.60, 1.0), // Emerald
                    OverlayAction::Deny => d2d_color(0.98, 0.44, 0.52, 1.0),    // Coral
                    OverlayAction::Dismiss => d2d_color(0.22, 0.74, 0.97, 1.0), // Cyan
                };
                let bg_alpha = if pressed {
                    0.96
                } else if hovered {
                    0.94
                } else {
                    0.88
                };
                let tint = if pressed {
                    0.34
                } else if hovered {
                    0.26
                } else {
                    0.16
                };
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: rect.left as f32,
                        top: rect.top as f32,
                        right: rect.right as f32,
                        bottom: rect.bottom as f32,
                    },
                    radiusX: (rect.height() as f32 * 0.5).min(14.0),
                    radiusY: (rect.height() as f32 * 0.5).min(14.0),
                };
                brush.SetColor(&d2d_color(
                    0.06 + accent.r * tint,
                    0.09 + accent.g * tint,
                    0.16 + accent.b * tint,
                    bg_alpha,
                ));
                rt.FillRoundedRectangle(&rr, brush);
                brush.SetColor(&d2d_color(
                    accent.r,
                    accent.g,
                    accent.b,
                    if hovered { 0.95 } else { 0.72 },
                ));
                rt.DrawRoundedRectangle(&rr, brush, 1.4, None);

                let wide: Vec<u16> = label.encode_utf16().collect();
                if let Ok(layout) = state.renderer.dwrite_factory.CreateTextLayout(
                    &wide,
                    &state.renderer.badge_format,
                    rect.width().max(24) as f32,
                    rect.height().max(18) as f32,
                ) {
                    let mut m = DWRITE_TEXT_METRICS::default();
                    let th = layout.GetMetrics(&mut m).ok().map_or(14.0, |()| m.height);
                    let org = d2d_pt(
                        rect.left as f32,
                        rect.top as f32 + (rect.height() as f32 - th) * 0.5 - 0.5,
                    )
                    .into();
                    brush.SetColor(&d2d_color(0.97, 0.99, 1.0, 1.0));
                    rt.DrawTextLayout(org.point, &layout, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
            }
            if rt.EndDraw(None, None).is_err() {
                return;
            }
        }
        let wnd_pos = POINT {
            x: bar_screen_x,
            y: bar_screen_y,
        };
        let wnd_size = SIZE {
            cx: bar_w,
            cy: bar_h,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            state.ctrl_hwnd,
            None,
            Some(&wnd_pos),
            Some(&wnd_size),
            Some(hdc_mem),
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        if !state.ctrl_shown {
            state.ctrl_shown = true;
            let _ = ShowWindow(state.ctrl_hwnd, SW_SHOWNOACTIVATE);
        }
        let _ = SetWindowPos(
            state.ctrl_hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

fn run_overlay_thread(
    alive: Arc<AtomicBool>,
    shared_cue: Arc<Mutex<Option<OverlayCue>>>,
    on_action: Arc<dyn Fn(OverlayAction) + Send + Sync>,
    init_tx: mpsc::SyncSender<Result<isize, DesktopError>>,
) {
    // SAFETY: Standard Win32 STA COM + HWND message loop isolated to `seadive-overlay`.
    unsafe {
        let com_initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let renderer = match RendererResources::create() {
            Ok(r) => r,
            Err(err) => {
                let _ = init_tx.send(Err(err));
                if com_initialized {
                    CoUninitialize();
                }
                return;
            }
        };
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let ctrl_renderer = renderer.d2d_factory.CreateDCRenderTarget(&rt_props).ok();
        let ctrl_brush = ctrl_renderer
            .as_ref()
            .and_then(|rt| make_brush(rt, d2d_color(1.0, 1.0, 1.0, 1.0), "ctrl_brush").ok());

        let hinstance = match GetModuleHandleW(None) {
            Ok(m) => m,
            Err(err) => {
                let _ = init_tx.send(Err(DesktopError::PlatformError {
                    operation: "GetModuleHandleW",
                    detail: err.to_string(),
                }));
                if com_initialized {
                    CoUninitialize();
                }
                return;
            }
        };

        let class_name = w!("SeadiveOverlayClass");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(overlay_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let ctrl_class = w!("SeadiveOverlayControlsClass");
        let ctrl_wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(overlay_ctrl_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(ctrl_class.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&ctrl_wc);

        let ncdestroy_freed = Arc::new(AtomicBool::new(false));
        let boxed_state = Box::new(RefCell::new(WindowState {
            alive: Arc::clone(&alive),
            ncdestroy_freed: Arc::clone(&ncdestroy_freed),
            shared_cue,
            on_action,
            active_cue: None,
            typewriter: None,
            hwnd_shown: false,
            parent_hwnd: HWND::default(),
            ctrl_hwnd: HWND::default(),
            ctrl_shown: false,
            ctrl_buttons: Vec::new(),
            ctrl_hover: None,
            ctrl_pressed: None,
            ctrl_tracking_leave: false,
            ctrl_dib: None,
            ctrl_renderer,
            ctrl_brush,
            registered_actions: OverlayActions::None,
            renderer,
        }));
        let raw_ptr = Box::into_raw(boxed_state);

        let hwnd = match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class_name,
            w!("Seadive Guide Overlay"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(hinstance.into()),
            Some(raw_ptr.cast::<c_void>()),
        ) {
            Ok(h) => h,
            Err(err) => {
                alive.store(false, Ordering::Release);
                if !ncdestroy_freed.load(Ordering::Acquire) {
                    drop(Box::from_raw(raw_ptr));
                }
                let _ = init_tx.send(Err(DesktopError::PlatformError {
                    operation: "CreateWindowExW",
                    detail: err.to_string(),
                }));
                if com_initialized {
                    CoUninitialize();
                }
                return;
            }
        };

        // Sibling non-click-through window hosting ONLY the clickable Turn Off / Yes / No buttons.
        crate::window::exclude_window_from_capture(hwnd);
        if let Ok(mut state) = (*raw_ptr).try_borrow_mut() {
            state.parent_hwnd = hwnd;
        }
        if let Ok(ctrl_hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            ctrl_class,
            w!("Seadive Overlay Controls"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(hinstance.into()),
            Some(raw_ptr.cast::<c_void>()),
        ) && let Ok(mut state) = (*raw_ptr).try_borrow_mut()
        {
            crate::window::exclude_window_from_capture(ctrl_hwnd);
            state.ctrl_hwnd = ctrl_hwnd;
        }

        let _ = init_tx.send(Ok(hwnd.0 as isize));

        let mut msg = Default::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if com_initialized {
            CoUninitialize();
        }
    }
}

unsafe extern "system" fn overlay_ctrl_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        unsafe {
            let cs = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return LRESULT(0);
    }
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RefCell<WindowState> };
    if !state_ptr.is_null() {
        let cell = unsafe { &*state_ptr };
        match msg {
            WM_SETCURSOR => {
                let over_btn = cell.try_borrow().is_ok_and(|s| s.ctrl_hover.is_some());
                let cursor_id = if over_btn { IDC_HAND } else { IDC_ARROW };
                unsafe {
                    if let Ok(cur) = LoadCursorW(None, cursor_id) {
                        let _ = SetCursor(Some(cur));
                    }
                }
                return LRESULT(1);
            }
            WM_MOUSEMOVE => {
                let lx = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
                let ly = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
                if let Ok(mut state) = cell.try_borrow_mut() {
                    if !state.ctrl_tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        if unsafe { TrackMouseEvent(&mut tme) }.is_ok() {
                            state.ctrl_tracking_leave = true;
                        }
                    }
                    let next = state
                        .ctrl_buttons
                        .iter()
                        .position(|(r, _, _)| r.contains(lx, ly));
                    if next != state.ctrl_hover {
                        state.ctrl_hover = next;
                        let mut wr = RECT::default();
                        if unsafe {
                            windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut wr)
                        }
                        .is_ok()
                        {
                            render_ctrl_bar(
                                &mut state,
                                wr.left,
                                wr.top,
                                wr.right - wr.left,
                                wr.bottom - wr.top,
                            );
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_MOUSELEAVE_MSG => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    state.ctrl_tracking_leave = false;
                    if state.ctrl_hover.take().is_some() {
                        state.ctrl_pressed = None;
                        let mut wr = RECT::default();
                        if unsafe {
                            windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut wr)
                        }
                        .is_ok()
                        {
                            render_ctrl_bar(
                                &mut state,
                                wr.left,
                                wr.top,
                                wr.right - wr.left,
                                wr.bottom - wr.top,
                            );
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let lx = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
                let ly = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
                if let Ok(mut state) = cell.try_borrow_mut() {
                    state.ctrl_pressed = state
                        .ctrl_buttons
                        .iter()
                        .position(|(r, _, _)| r.contains(lx, ly));
                    let mut wr = RECT::default();
                    if unsafe {
                        windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut wr)
                    }
                    .is_ok()
                    {
                        render_ctrl_bar(
                            &mut state,
                            wr.left,
                            wr.top,
                            wr.right - wr.left,
                            wr.bottom - wr.top,
                        );
                    }
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let lx = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
                let ly = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
                let triggered = {
                    let Ok(mut state) = cell.try_borrow_mut() else {
                        return LRESULT(0);
                    };
                    let pressed = state.ctrl_pressed.take();
                    let hit = state
                        .ctrl_buttons
                        .iter()
                        .position(|(r, _, _)| r.contains(lx, ly));
                    if let Some(idx) = pressed
                        && hit == Some(idx)
                        && let Some((_, act, _)) = state.ctrl_buttons.get(idx).copied()
                    {
                        Some((act, Arc::clone(&state.on_action)))
                    } else {
                        None
                    }
                };
                if let Some((act, cb)) = triggered {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Ok(mut g) = state.shared_cue.lock() {
                            *g = None;
                        }
                        let parent = state.parent_hwnd;
                        if !parent.0.is_null() {
                            clear_overlay_window(parent, &mut state);
                        } else {
                            hide_ctrl_window(&mut state);
                        }
                    }
                    cb(act);
                }
                return LRESULT(0);
            }
            WM_NCDESTROY => {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn overlay_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        // SAFETY: `lparam` points to `CREATESTRUCTW` passed from `CreateWindowExW`.
        unsafe {
            let cs = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return LRESULT(0);
    }

    // SAFETY: `GWLP_USERDATA` holds `*mut RefCell<WindowState>` initialized in `WM_CREATE` until `WM_NCDESTROY`.
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RefCell<WindowState> };
    if !state_ptr.is_null() {
        let cell = unsafe { &*state_ptr };
        match msg {
            WM_APP_UPDATE_CUE | WM_APP_CLEAR => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    let cue = state.shared_cue.lock().ok().and_then(|g| g.clone());
                    match cue {
                        Some(c) => {
                            let anim = TypewriterReveal::new(c.message.clone(), c.animate_typing);
                            let needs_timer = !anim.is_finished();
                            let actions = c.actions;
                            state.active_cue = Some(c);
                            state.typewriter = Some(anim);
                            sync_overlay_hotkeys(hwnd, &mut state, actions);
                            render_overlay_window(hwnd, &mut state);
                            if needs_timer {
                                unsafe {
                                    let _ = SetTimer(
                                        Some(hwnd),
                                        TIMER_TYPEWRITER_ID,
                                        TIMER_TYPEWRITER_MS,
                                        None,
                                    );
                                }
                            } else {
                                unsafe {
                                    let _ = KillTimer(Some(hwnd), TIMER_TYPEWRITER_ID);
                                }
                            }
                        }
                        None => clear_overlay_window(hwnd, &mut state),
                    }
                }
                return LRESULT(0);
            }
            WM_HOTKEY => {
                let triggered = match wparam.0 as i32 {
                    HOTKEY_DISMISS_ID => Some(OverlayAction::Dismiss),
                    HOTKEY_APPROVE_ID => Some(OverlayAction::Approve),
                    HOTKEY_DENY_ID => Some(OverlayAction::Deny),
                    _ => None,
                };
                if let Some(act) = triggered {
                    let cb = if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Ok(mut g) = state.shared_cue.lock() {
                            *g = None;
                        }
                        let cb = Arc::clone(&state.on_action);
                        clear_overlay_window(hwnd, &mut state);
                        Some(cb)
                    } else {
                        None
                    };
                    if let Some(cb) = cb {
                        cb(act);
                    }
                }
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == TIMER_TYPEWRITER_ID => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    let changed = state
                        .typewriter
                        .as_mut()
                        .is_some_and(|tw| tw.advance(CHARS_PER_TICK));
                    if changed {
                        render_overlay_window(hwnd, &mut state);
                    }
                    if state
                        .typewriter
                        .as_ref()
                        .is_none_or(TypewriterReveal::is_finished)
                    {
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_TYPEWRITER_ID);
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_CLOSE => {
                let ctrl = if let Ok(mut state) = cell.try_borrow_mut() {
                    clear_overlay_window(hwnd, &mut state);
                    let c = state.ctrl_hwnd;
                    state.ctrl_hwnd = HWND::default();
                    c
                } else {
                    HWND::default()
                };
                unsafe {
                    if !ctrl.0.is_null() {
                        let _ = DestroyWindow(ctrl);
                    }
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                unsafe {
                    let _ = UnregisterHotKey(Some(hwnd), HOTKEY_DISMISS_ID);
                    let _ = UnregisterHotKey(Some(hwnd), HOTKEY_APPROVE_ID);
                    let _ = UnregisterHotKey(Some(hwnd), HOTKEY_DENY_ID);
                    let _ = KillTimer(Some(hwnd), TIMER_TYPEWRITER_ID);
                    PostQuitMessage(0);
                }
                return LRESULT(0);
            }
            WM_NCDESTROY => {
                if let Ok(state) = cell.try_borrow() {
                    state.alive.store(false, Ordering::Release);
                    state.ncdestroy_freed.store(true, Ordering::Release);
                }
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(state_ptr));
                }
                return LRESULT(0);
            }
            _ => {}
        }
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn clear_overlay_window(hwnd: HWND, state: &mut WindowState) {
    sync_overlay_hotkeys(hwnd, state, OverlayActions::None);
    hide_ctrl_window(state);
    state.active_cue = None;
    state.typewriter = None;
    state.hwnd_shown = false;
    state.renderer.cached_dib = None;
    // SAFETY: Stops timer and hides overlay cleanly without taking focus.
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_TYPEWRITER_ID);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

fn render_overlay_window(hwnd: HWND, state: &mut WindowState) {
    let Some(cue) = &state.active_cue else {
        return;
    };
    let bounds = virtual_screen_bounds().unwrap_or(VirtualScreenBounds {
        left: 0,
        top: 0,
        width: 1920,
        height: 1080,
    });

    // Measure compact card only when title, message, or hint has visible content.
    let has_card = !cue.title.trim().is_empty()
        || !cue.message.trim().is_empty()
        || cue.hint.as_deref().is_some_and(|h| !h.trim().is_empty());
    let title_str = if let Some((cur, total)) = cue.step_progress {
        if cue.title.trim().is_empty() {
            format!("Step {cur}/{total}")
        } else {
            format!("Step {cur}/{total} · {}", cue.title)
        }
    } else {
        cue.title.clone()
    };
    let full_wide: Vec<u16> = cue.message.encode_utf16().collect();
    let visible_text = state
        .typewriter
        .as_ref()
        .map_or(cue.message.as_str(), TypewriterReveal::visible_slice);
    let visible_wide: Vec<u16> = visible_text.encode_utf16().collect();
    let title_wide: Vec<u16> = title_str.encode_utf16().collect();
    let hint_wide: Option<Vec<u16>> = cue
        .hint
        .as_deref()
        .filter(|h| !h.trim().is_empty())
        .map(|h| h.encode_utf16().collect());

    // SAFETY: Standard DirectWrite measurement & software ID2D1DCRenderTarget DIB rendering.
    unsafe {
        let body_full_layout = match state.renderer.dwrite_factory.CreateTextLayout(
            &full_wide,
            &state.renderer.body_format,
            CARD_MAX_WIDTH - 28.0,
            260.0,
        ) {
            Ok(l) => l,
            Err(_) => return,
        };
        let mut body_metrics = DWRITE_TEXT_METRICS::default();
        if body_full_layout.GetMetrics(&mut body_metrics).is_err() {
            return;
        }

        let title_layout = match state.renderer.dwrite_factory.CreateTextLayout(
            &title_wide,
            &state.renderer.title_format,
            CARD_MAX_WIDTH - 28.0,
            40.0,
        ) {
            Ok(l) => l,
            Err(_) => return,
        };
        let mut title_metrics = DWRITE_TEXT_METRICS::default();
        let _ = title_layout.GetMetrics(&mut title_metrics);

        let (hint_layout, hint_metrics) = match &hint_wide {
            Some(hw) => match state.renderer.dwrite_factory.CreateTextLayout(
                hw,
                &state.renderer.hint_format,
                CARD_MAX_WIDTH - 28.0,
                40.0,
            ) {
                Ok(hl) => {
                    let mut hm = DWRITE_TEXT_METRICS::default();
                    let _ = hl.GetMetrics(&mut hm);
                    (Some(hl), hm)
                }
                Err(_) => (None, DWRITE_TEXT_METRICS::default()),
            },
            None => (None, DWRITE_TEXT_METRICS::default()),
        };

        let actions_mode = cue.actions;
        let centered = cue.centered;
        let min_actions_w = match actions_mode {
            OverlayActions::None => 0.0,
            OverlayActions::Dismiss => 190.0,
            OverlayActions::ConfirmYesNo => 316.0,
        };
        let measured_w = title_metrics
            .widthIncludingTrailingWhitespace
            .max(body_metrics.widthIncludingTrailingWhitespace)
            .max(hint_metrics.widthIncludingTrailingWhitespace)
            .max(min_actions_w - 32.0);
        let card_w = (measured_w + 32.0)
            .clamp(CARD_MIN_WIDTH.max(min_actions_w), CARD_MAX_WIDTH)
            .ceil() as i32;
        let hint_extra = if hint_layout.is_some() {
            hint_metrics.height + 6.0
        } else {
            0.0
        };
        let title_extra = if title_str.trim().is_empty() {
            0.0
        } else {
            title_metrics.height + 6.0
        };
        let actions_extra = if actions_mode != OverlayActions::None {
            ACTION_BAR_H
        } else {
            0.0
        };
        let card_h = (12.0
            + title_extra
            + body_metrics.height.min(260.0)
            + hint_extra
            + actions_extra
            + 14.0)
            .ceil()
            .max(58.0) as i32;

        let primary_target = cue
            .targets
            .iter()
            .find(|t| t.shape != HighlightShape::Text)
            .or_else(|| cue.targets.first())
            .map(|t| t.rect)
            .or_else(|| {
                cue.arrows.first().map(|a| Rect {
                    left: a.to.x.saturating_sub(12),
                    top: a.to.y.saturating_sub(12),
                    right: a.to.x.saturating_add(12),
                    bottom: a.to.y.saturating_add(12),
                })
            });
        let mut callout = has_card.then(|| {
            if centered {
                compute_centered_callout_rect(overlay_work_area(), card_w, card_h)
            } else {
                compute_compact_callout_rect(bounds, primary_target, card_w, card_h)
            }
        });

        let mut pills: Vec<(MeasuredPill, String)> = Vec::new();
        for t in &cue.targets {
            if let Some(label) = &t.label {
                let (anchor, above) = if t.shape == HighlightShape::Text {
                    (
                        ScreenPoint {
                            x: t.rect.left + t.rect.width() / 2,
                            y: t.rect.top + t.rect.height() / 2,
                        },
                        false,
                    )
                } else {
                    (
                        ScreenPoint {
                            x: t.rect.left + t.rect.width() / 2,
                            y: t.rect.top,
                        },
                        true,
                    )
                };
                if let Some(mut pill) = prepare_label_pill(
                    &state.renderer.dwrite_factory,
                    &state.renderer.hint_format,
                    label,
                    anchor,
                    above,
                    intent_accent(t.intent),
                    bounds,
                ) {
                    // Nudge vertically if overlapping an earlier pill so stacked labels stay readable.
                    let min_y = bounds.top + 8;
                    for (existing, _) in &pills {
                        let overlap_x = pill.rect.left < existing.rect.right
                            && pill.rect.right > existing.rect.left;
                        let overlap_y = pill.rect.top < existing.rect.bottom
                            && pill.rect.bottom > existing.rect.top;
                        if overlap_x && overlap_y {
                            let h = pill.rect.height();
                            pill.rect.top = (existing.rect.top - h - 6).max(min_y);
                            pill.rect.bottom = pill.rect.top + h;
                        }
                    }
                    pills.push((pill, label.trim().to_ascii_lowercase()));
                }
            }
        }
        for a in &cue.arrows {
            if let Some(label) = &a.label {
                let norm = label.trim().to_ascii_lowercase();
                let duplicate_near = pills.iter().any(|(existing, ex_label)| {
                    if ex_label != &norm {
                        return false;
                    }
                    let ecx = existing.rect.left + existing.rect.width() / 2;
                    let ecy = existing.rect.top + existing.rect.height() / 2;
                    let dx = (a.to.x - ecx).abs();
                    let dy = (a.to.y - ecy).abs();
                    dx < 160 && dy < 160
                });
                if duplicate_near {
                    continue;
                }
                let anchor = ScreenPoint {
                    x: a.from.x + (a.to.x - a.from.x) / 3,
                    y: a.from.y + (a.to.y - a.from.y) / 3,
                };
                if let Some(pill) = prepare_label_pill(
                    &state.renderer.dwrite_factory,
                    &state.renderer.hint_format,
                    label,
                    anchor,
                    true,
                    intent_accent(a.intent),
                    bounds,
                ) {
                    pills.push((pill, norm));
                }
            }
        }
        if let Some(ref mut card) = callout {
            let min_y = bounds.top + 12;
            let mut max_pill_conflict_top: Option<i32> = None;
            for (p, _) in &pills {
                let ox = card.left < p.rect.right + 8 && card.right > p.rect.left - 8;
                let oy = card.top < p.rect.bottom + 8 && card.bottom > p.rect.top - 8;
                if ox && oy {
                    max_pill_conflict_top = Some(match max_pill_conflict_top {
                        Some(cur) => cur.min(p.rect.top),
                        None => p.rect.top,
                    });
                }
            }
            if let Some(top_limit) = max_pill_conflict_top {
                let ch = card.height();
                let shifted_top = (top_limit - 12 - ch).max(min_y);
                card.top = shifted_top;
                card.bottom = shifted_top + ch;
            }
        }
        let pills: Vec<MeasuredPill> = pills.into_iter().map(|(p, _)| p).collect();

        // Compute tight bounding region across card, targets, arrows, and label pills.
        let mut union: Option<Rect> = callout;
        for t in &cue.targets {
            if t.shape != HighlightShape::Text {
                if t.shape == HighlightShape::Circle {
                    let (rx, ry) = circle_radii(t.rect);
                    let cx = t.rect.left + t.rect.width() / 2;
                    let cy = t.rect.top + t.rect.height() / 2;
                    let pad_x = rx.ceil() as i32 + 8;
                    let pad_y = ry.ceil() as i32 + 8;
                    expand_union(
                        &mut union,
                        Rect {
                            left: cx.saturating_sub(pad_x),
                            top: cy.saturating_sub(pad_y),
                            right: cx.saturating_add(pad_x),
                            bottom: cy.saturating_add(pad_y),
                        },
                    );
                } else {
                    expand_union(
                        &mut union,
                        Rect {
                            left: t.rect.left.saturating_sub(8),
                            top: t.rect.top.saturating_sub(8),
                            right: t.rect.right.saturating_add(8),
                            bottom: t.rect.bottom.saturating_add(8),
                        },
                    );
                }
            }
        }
        for a in &cue.arrows {
            expand_union(
                &mut union,
                Rect {
                    left: a.from.x.min(a.to.x),
                    top: a.from.y.min(a.to.y),
                    right: a.from.x.max(a.to.x),
                    bottom: a.from.y.max(a.to.y),
                },
            );
        }
        for p in &pills {
            expand_union(&mut union, p.rect);
        }
        let Some(union_rect) = union else {
            clear_overlay_window(hwnd, state);
            return;
        };
        let pad = 32i32;
        let dirty = Rect {
            left: union_rect.left.saturating_sub(pad).max(bounds.left),
            top: union_rect.top.saturating_sub(pad).max(bounds.top),
            right: union_rect
                .right
                .saturating_add(pad)
                .min(bounds.left.saturating_add(bounds.width)),
            bottom: union_rect
                .bottom
                .saturating_add(pad)
                .min(bounds.top.saturating_add(bounds.height)),
        };
        let dw = dirty.width();
        let dh = dirty.height();
        if dw <= 0 || dh <= 0 {
            return;
        }

        let Some(hdc_mem) = state.renderer.ensure_dib(dw, dh) else {
            return;
        };

        let local_rc = RECT {
            left: 0,
            top: 0,
            right: dw,
            bottom: dh,
        };
        if state.renderer.dc_target.BindDC(hdc_mem, &local_rc).is_ok() {
            state.renderer.dc_target.BeginDraw();
            state
                .renderer
                .dc_target
                .Clear(Some(&d2d_color(0.0, 0.0, 0.0, 0.0)));

            let to_x = |sx: i32| (sx - dirty.left) as f32;
            let to_y = |sy: i32| (sy - dirty.top) as f32;

            // 1. Colored targets (circles or rounded boxes) + glowing halo + step badges.
            for t in &cue.targets {
                if t.shape == HighlightShape::Text {
                    continue;
                }
                let mut glow = intent_accent(t.intent);
                glow.a = 0.25;
                let accent = intent_accent(t.intent);
                state.renderer.brushes.glow.SetColor(&glow);
                state.renderer.brushes.accent.SetColor(&accent);
                match t.shape {
                    HighlightShape::Circle => {
                        let cx = to_x(t.rect.left) + (t.rect.width() as f32) * 0.5;
                        let cy = to_y(t.rect.top) + (t.rect.height() as f32) * 0.5;
                        let (rx, ry) = circle_radii(t.rect);
                        let mut ell = d2d_pt(cx, cy).into();
                        ell.radiusX = rx;
                        ell.radiusY = ry;
                        state.renderer.dc_target.DrawEllipse(
                            &ell,
                            &state.renderer.brushes.glow,
                            9.0,
                            None,
                        );
                        state.renderer.dc_target.DrawEllipse(
                            &ell,
                            &state.renderer.brushes.dark,
                            6.0,
                            None,
                        );
                        state.renderer.dc_target.DrawEllipse(
                            &ell,
                            &state.renderer.brushes.accent,
                            3.0,
                            None,
                        );
                    }
                    HighlightShape::RoundedBox => {
                        let rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: to_x(t.rect.left) - 4.0,
                                top: to_y(t.rect.top) - 4.0,
                                right: to_x(t.rect.right) + 4.0,
                                bottom: to_y(t.rect.bottom) + 4.0,
                            },
                            radiusX: 8.0,
                            radiusY: 8.0,
                        };
                        state.renderer.dc_target.DrawRoundedRectangle(
                            &rr,
                            &state.renderer.brushes.glow,
                            9.0,
                            None,
                        );
                        state.renderer.dc_target.DrawRoundedRectangle(
                            &rr,
                            &state.renderer.brushes.dark,
                            6.0,
                            None,
                        );
                        state.renderer.dc_target.DrawRoundedRectangle(
                            &rr,
                            &state.renderer.brushes.accent,
                            3.0,
                            None,
                        );
                    }
                    HighlightShape::Text => {}
                }

                if let Some(num) = t.step_number {
                    let bx = to_x(t.rect.left) - 6.0;
                    let by = to_y(t.rect.top) - 6.0;
                    let mut badge = d2d_pt(bx, by).into();
                    badge.radiusX = 12.0;
                    badge.radiusY = 12.0;
                    state
                        .renderer
                        .dc_target
                        .FillEllipse(&badge, &state.renderer.brushes.accent);
                    state.renderer.dc_target.DrawEllipse(
                        &badge,
                        &state.renderer.brushes.dark,
                        1.5,
                        None,
                    );

                    let mut num_buf = [0u16; 12];
                    let mut pos = num_buf.len();
                    let mut v = num;
                    loop {
                        pos -= 1;
                        num_buf[pos] = u16::from(b'0' + (v % 10) as u8);
                        v /= 10;
                        if v == 0 {
                            break;
                        }
                    }
                    if let Ok(num_layout) = state.renderer.dwrite_factory.CreateTextLayout(
                        &num_buf[pos..],
                        &state.renderer.badge_format,
                        24.0,
                        20.0,
                    ) {
                        let org = d2d_pt(bx - 12.0, by - 9.0).into();
                        state.renderer.dc_target.DrawTextLayout(
                            org.point,
                            &num_layout,
                            &state.renderer.brushes.white,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }
                }
            }

            // 2. Explicit arrows + optional card leader arrow toward primary target.
            let card_accent = intent_accent(cue.intent);
            for arrow in &cue.arrows {
                draw_arrow_segment(
                    &state.renderer,
                    arrow.from,
                    arrow.to,
                    intent_accent(arrow.intent),
                    dirty,
                );
            }
            if let (Some(card_rect), Some(target_rect)) = (callout, primary_target)
                && cue.arrows.is_empty()
            {
                let (s, e) = compute_arrow_endpoints(card_rect, target_rect);
                draw_arrow_segment(&state.renderer, s, e, card_accent, dirty);
            }

            // 3. Per-target / free-floating label pills.
            for pill in &pills {
                draw_pill(&state.renderer, pill, dirty);
            }

            // 4. Compact rounded-corner glass card + animated typing text.
            if let Some(callout) = callout {
                state.renderer.brushes.accent.SetColor(&card_accent);
                let cx = to_x(callout.left);
                let cy = to_y(callout.top);
                let card_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx,
                        top: cy,
                        right: to_x(callout.right),
                        bottom: to_y(callout.bottom),
                    },
                    radiusX: 12.0,
                    radiusY: 12.0,
                };
                state
                    .renderer
                    .dc_target
                    .FillRoundedRectangle(&card_rr, &state.renderer.brushes.card_bg);
                state.renderer.dc_target.DrawRoundedRectangle(
                    &card_rr,
                    &state.renderer.brushes.accent,
                    1.75,
                    None,
                );

                let text_x = cx + 14.0;
                let mut text_y = cy + 10.0;
                if !title_str.trim().is_empty() {
                    let title_org = d2d_pt(text_x, text_y).into();
                    state.renderer.dc_target.DrawTextLayout(
                        title_org.point,
                        &title_layout,
                        &state.renderer.brushes.accent,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                    text_y += title_metrics.height + 5.0;
                }

                if let Ok(visible_layout) = state.renderer.dwrite_factory.CreateTextLayout(
                    &visible_wide,
                    &state.renderer.body_format,
                    (card_w as f32) - 28.0,
                    260.0,
                ) {
                    let body_org = d2d_pt(text_x, text_y).into();
                    state.renderer.dc_target.DrawTextLayout(
                        body_org.point,
                        &visible_layout,
                        &state.renderer.brushes.fg_light,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
                text_y += body_metrics.height + 5.0;

                if let Some(hl) = hint_layout {
                    let hint_org = d2d_pt(text_x, text_y).into();
                    state.renderer.dc_target.DrawTextLayout(
                        hint_org.point,
                        &hl,
                        &state.renderer.brushes.hint_fg,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }

            if state.renderer.dc_target.EndDraw(None, None).is_err() {
                return;
            }
        }

        let wnd_pos = POINT {
            x: dirty.left,
            y: dirty.top,
        };
        let wnd_size = SIZE { cx: dw, cy: dh };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&wnd_pos),
            Some(&wnd_size),
            Some(hdc_mem),
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        if !state.hwnd_shown {
            state.hwnd_shown = true;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        // Re-assert HWND_TOPMOST on every render so overlays always stay above other apps.
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );

        // Position & render sibling clickable button strip strictly above the overlay.
        match actions_mode {
            OverlayActions::None => hide_ctrl_window(state),
            OverlayActions::Dismiss => {
                let bw = 166i32;
                let bh = 28i32;
                let (bar_x, bar_y) = match callout {
                    Some(c) => (c.left + (c.width() - bw) / 2, c.bottom - bh - 10),
                    None => {
                        let wa = overlay_work_area();
                        (wa.right - bw - 20, wa.top + 20)
                    }
                };
                state.ctrl_buttons = vec![(
                    Rect {
                        left: 0,
                        top: 0,
                        right: bw,
                        bottom: bh,
                    },
                    OverlayAction::Dismiss,
                    "Turn Off  [Ctrl+Alt+X]",
                )];
                render_ctrl_bar(state, bar_x, bar_y, bw, bh);
            }
            OverlayActions::ConfirmYesNo => {
                let btn_w = 136i32;
                let gap = 10i32;
                let bh = 30i32;
                let total_w = btn_w * 2 + gap;
                let c = callout.unwrap_or_else(|| {
                    compute_centered_callout_rect(overlay_work_area(), total_w + 28, 96)
                });
                let bar_x = c.left + (c.width() - total_w) / 2;
                let bar_y = c.bottom - bh - 10;
                state.ctrl_buttons = vec![
                    (
                        Rect {
                            left: 0,
                            top: 0,
                            right: btn_w,
                            bottom: bh,
                        },
                        OverlayAction::Approve,
                        "Yes  [Ctrl+Alt+Y]",
                    ),
                    (
                        Rect {
                            left: btn_w + gap,
                            top: 0,
                            right: total_w,
                            bottom: bh,
                        },
                        OverlayAction::Deny,
                        "No  [Ctrl+Alt+N]",
                    ),
                ];
                render_ctrl_bar(state, bar_x, bar_y, total_w, bh);
            }
        }
    }
}
