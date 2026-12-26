//! Interactive Win32 + CPU `Direct2D`/`DirectWrite` floating glassmorphic notch overlay
//! for Hands-Free mode (draggable, resizable, animated status indicator, inline `Type` input,
//! and four quick-action buttons: `Mute`, `Pause`, `Stop`, `Type`).

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Instant;

use seadive_core::{DesktopError, Rect, VirtualScreenBounds};
use windows::Win32::Foundation::{
    COLORREF, HGLOBAL, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2,
    D2D1_LINE_JOIN_ROUND, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory,
    ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory,
    IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SelectObject,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, ReleaseCapture,
    SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, UnregisterHotKey, VK_BACK,
    VK_CONTROL, VK_DELETE, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWL_EXSTYLE,
    GWLP_USERDATA, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowLongPtrW,
    GetWindowRect, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW,
    IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IsWindow, KillTimer, LoadCursorW, MA_ACTIVATE,
    MA_NOACTIVATE, PostMessageW, PostQuitMessage, RegisterClassExW, SPI_GETWORKAREA, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    SystemParametersInfoW, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WM_APP,
    WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_HOTKEY, WM_KEYDOWN,
    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCDESTROY,
    WM_SETCURSOR, WM_SETFOCUS, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::dpi::virtual_screen_bounds;
use crate::overlay::TypewriterReveal;
use crate::window::primary_monitor_rect;

const WM_APP_UPDATE: u32 = WM_APP + 11;
const WM_APP_HIDE: u32 = WM_APP + 12;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const CF_UNICODETEXT_FMT: u32 = 13;

const HOTKEY_MUTE_ID: i32 = 101;
const HOTKEY_PAUSE_ID: i32 = 102;
const HOTKEY_STOP_ID: i32 = 103;
const HOTKEY_TYPE_ID: i32 = 104;

const TIMER_ANIM_ID: usize = 1;
const TIMER_FAST_MS: u32 = 16;
const TIMER_IDLE_MS: u32 = 66;
const TIMER_CARET_MS: u32 = 160;
const CHARS_PER_TICK: usize = 3;

const SHADOW_PAD: i32 = 18;
const BTN_GAP_Y: i32 = 8;
const BTN_ROW_H: i32 = 30;
const BTN_GAP_X: i32 = 6;
const DEFAULT_PILL_W: i32 = 420;
const DEFAULT_PILL_H: i32 = 72;
const MIN_PILL_W: i32 = 260;
const MIN_PILL_H: i32 = 58;
const INPUT_BAR_H: i32 = 32;
const INPUT_BAR_PAD_BOTTOM: i32 = 10;
const INPUT_BAR_EXTRA_H: i32 = 42;
const EDGE_ZONE: i32 = 7;
const CORNER_ZONE: i32 = 14;
const MAX_INPUT_CHARS: usize = 512;
const OPEN_ANIM_MS: f32 = 220.0;
const OPEN_SLIDE_PX: f32 = 14.0;
const TOP_MARGIN_PX: i32 = 12;

/// Visual state controlling the floating notch orb, equalizer, glow, and eyebrow label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotchStatus {
    Listening,
    Hearing,
    Thinking,
    Acting,
    Paused,
    Muted,
    Completed,
    Error,
}

/// Snapshot pushed into [`NotchHandle`] whenever Hands-Free or agent turn state changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotchSnapshot {
    pub text: String,
    pub status: NotchStatus,
    pub muted: bool,
    pub paused: bool,
    pub has_active_task: bool,
    pub animate_typing: bool,
}

/// Action emitted back to the runtime when the user interacts with the notch buttons or input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotchAction {
    ToggleMute,
    TogglePause,
    Stop,
    SubmitText(String),
}

/// The four quick action buttons floating beneath the notch pill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotchButton {
    Mute,
    Pause,
    Stop,
    Type,
}

/// Hit-test region inside the floating notch window in client-local pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotchHit {
    None,
    DragBody,
    InputBox,
    Button(NotchButton),
    ResizeLeft,
    ResizeRight,
    ResizeBottom,
    ResizeBottomLeft,
    ResizeBottomRight,
}

/// Shared geometry driving both Direct2D rendering and Win32 mouse hit-testing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotchLayout {
    pub win_w: i32,
    pub win_h: i32,
    pub pill: Rect,
    pub text_area: Rect,
    pub input_box: Option<Rect>,
    pub buttons: [(NotchButton, Rect); 4],
}

/// Computes the client-local geometry for the notch pill, text region, optional input box, and 4 buttons.
#[must_use]
pub fn compute_notch_layout(pill_w: i32, pill_h: i32, typing_open: bool) -> NotchLayout {
    let pw = pill_w.max(MIN_PILL_W);
    let ph = pill_h.max(MIN_PILL_H);
    let win_w = pw + SHADOW_PAD * 2;
    let win_h = SHADOW_PAD + ph + BTN_GAP_Y + BTN_ROW_H + SHADOW_PAD;

    let pill = Rect {
        left: SHADOW_PAD,
        top: SHADOW_PAD,
        right: SHADOW_PAD + pw,
        bottom: SHADOW_PAD + ph,
    };

    let input_box = typing_open.then(|| {
        let bottom = pill.bottom - INPUT_BAR_PAD_BOTTOM;
        let top = (bottom - INPUT_BAR_H).max(pill.top + 14);
        Rect {
            left: pill.left + 14,
            top,
            right: pill.right - 14,
            bottom,
        }
    });

    let text_bottom = input_box.map_or(pill.bottom - 10, |ib| (ib.top - 6).max(pill.top + 28));
    let text_area = Rect {
        left: pill.left + 58,
        top: pill.top + 12,
        right: (pill.right - 18).max(pill.left + 80),
        bottom: text_bottom,
    };

    let total_gaps = BTN_GAP_X * 3;
    let max_bar_w = (pw - 4).max(40);
    let btn_w = ((max_bar_w - total_gaps) / 4).clamp(48, 86);
    let actual_bar_w = btn_w * 4 + total_gaps;
    let bar_left = pill.left + (pw - actual_bar_w) / 2;
    let bar_top = pill.bottom + BTN_GAP_Y;
    let order = [
        NotchButton::Mute,
        NotchButton::Pause,
        NotchButton::Stop,
        NotchButton::Type,
    ];
    let buttons = std::array::from_fn(|i| {
        let left = bar_left + (i as i32) * (btn_w + BTN_GAP_X);
        (
            order[i],
            Rect {
                left,
                top: bar_top,
                right: left + btn_w,
                bottom: bar_top + BTN_ROW_H,
            },
        )
    });

    NotchLayout {
        win_w,
        win_h,
        pill,
        text_area,
        input_box,
        buttons,
    }
}

/// Computes the default top-middle window bounds anchored near the top center of `work_area`.
#[must_use]
pub fn default_notch_window_rect(
    work_area: Rect,
    pill_w: i32,
    pill_h: i32,
    typing_open: bool,
) -> Rect {
    let layout = compute_notch_layout(pill_w, pill_h, typing_open);
    let left = work_area.left + (work_area.width() - layout.win_w) / 2;
    let top = work_area.top + TOP_MARGIN_PX - SHADOW_PAD;
    Rect {
        left,
        top,
        right: left + layout.win_w,
        bottom: top + layout.win_h,
    }
}

/// Clamps a notch window position so the visible pill and quick-action bar remain reachable.
#[must_use]
pub fn clamp_notch_window_pos(
    x: i32,
    y: i32,
    win_w: i32,
    win_h: i32,
    bounds: VirtualScreenBounds,
) -> (i32, i32) {
    let min_x = bounds.left - SHADOW_PAD + 4;
    let max_x = (bounds.left + bounds.width - win_w + SHADOW_PAD - 4).max(min_x);
    let min_y = bounds.top - SHADOW_PAD + 2;
    let max_y = (bounds.top + bounds.height - win_h + SHADOW_PAD - 4).max(min_y);
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

/// Hit-tests client-local `(x, y)` against buttons, resize edges, input box, and drag body.
#[must_use]
pub fn hit_test_notch(layout: &NotchLayout, x: i32, y: i32) -> NotchHit {
    for (btn, r) in &layout.buttons {
        if r.contains(x, y) {
            return NotchHit::Button(*btn);
        }
    }
    let p = layout.pill;
    let near_left = x >= p.left - 3 && x <= p.left + EDGE_ZONE;
    let near_right = x <= p.right + 3 && x >= p.right - EDGE_ZONE;
    let near_bottom = y <= p.bottom + 3 && y >= p.bottom - EDGE_ZONE;
    let in_pill_y = y >= p.top && y <= p.bottom + 3;
    let in_pill_x = x >= p.left - 3 && x <= p.right + 3;

    if in_pill_x && in_pill_y {
        let bl_corner = x <= p.left + CORNER_ZONE && y >= p.bottom - CORNER_ZONE;
        let br_corner = x >= p.right - CORNER_ZONE && y >= p.bottom - CORNER_ZONE;
        if bl_corner {
            return NotchHit::ResizeBottomLeft;
        }
        if br_corner {
            return NotchHit::ResizeBottomRight;
        }
        if near_left {
            return NotchHit::ResizeLeft;
        }
        if near_right {
            return NotchHit::ResizeRight;
        }
        if near_bottom {
            return NotchHit::ResizeBottom;
        }
    }

    if let Some(input) = layout.input_box
        && input.contains(x, y)
    {
        return NotchHit::InputBox;
    }
    if p.contains(x, y) {
        return NotchHit::DragBody;
    }
    NotchHit::None
}

/// Computes `(new_x, new_y, new_pill_w, new_pill_h)` from a screen-space edge/corner resize drag.
#[must_use]
pub fn apply_resize_drag(
    start_win: Rect,
    start_pill_w: i32,
    start_pill_h: i32,
    hit: NotchHit,
    dx: i32,
    dy: i32,
    bounds: VirtualScreenBounds,
) -> (i32, i32, i32, i32) {
    let max_w = (bounds.width - 24).max(MIN_PILL_W);
    let max_h = (bounds.height - 96).max(MIN_PILL_H);
    let mut new_x = start_win.left;
    let mut new_w = start_pill_w;
    let mut new_h = start_pill_h;

    if matches!(hit, NotchHit::ResizeLeft | NotchHit::ResizeBottomLeft) {
        let min_x = bounds.left - SHADOW_PAD + 4;
        let right = start_win.left.saturating_add(start_pill_w);
        let max_left_w = (right - min_x).clamp(MIN_PILL_W, max_w);
        let clamped_w = (start_pill_w - dx).clamp(MIN_PILL_W, max_left_w);
        new_x = (right - clamped_w).max(min_x);
        new_w = (right - new_x).clamp(MIN_PILL_W, max_w);
    } else if matches!(hit, NotchHit::ResizeRight | NotchHit::ResizeBottomRight) {
        new_w = (start_pill_w + dx).clamp(MIN_PILL_W, max_w);
    }

    if matches!(
        hit,
        NotchHit::ResizeBottom | NotchHit::ResizeBottomLeft | NotchHit::ResizeBottomRight
    ) {
        new_h = (start_pill_h + dy).clamp(MIN_PILL_H, max_h);
    }

    let layout = compute_notch_layout(new_w, new_h, false);
    let (cx, cy) = clamp_notch_window_pos(new_x, start_win.top, layout.win_w, layout.win_h, bounds);
    (cx, cy, new_w, new_h)
}

/// Thread-safe handle driving the floating interactive Hands-Free glassmorphic notch window.
pub struct NotchHandle {
    hwnd_raw: isize,
    alive: Arc<AtomicBool>,
    shared_snapshot: Arc<Mutex<Option<NotchSnapshot>>>,
    worker: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for NotchHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NotchHandle")
            .field("hwnd_raw", &self.hwnd_raw)
            .finish_non_exhaustive()
    }
}

impl NotchHandle {
    /// Spawns the `seadive-notch` Win32 STA message-loop thread (`SW_HIDE` until first `update`).
    pub fn spawn(
        audio_level: Arc<AtomicU32>,
        on_action: impl Fn(NotchAction) + Send + 'static,
    ) -> Result<Self, DesktopError> {
        crate::dpi::enable_per_monitor_v2_dpi();
        let alive = Arc::new(AtomicBool::new(true));
        let worker_alive = Arc::clone(&alive);
        let shared_snapshot: Arc<Mutex<Option<NotchSnapshot>>> = Arc::new(Mutex::new(None));
        let worker_snapshot = Arc::clone(&shared_snapshot);
        let action_cb: Arc<dyn Fn(NotchAction) + Send + Sync> = {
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
            .name("seadive-notch".to_string())
            .spawn(move || {
                run_notch_thread(
                    worker_alive,
                    worker_snapshot,
                    audio_level,
                    action_cb,
                    init_tx,
                )
            })
            .map_err(|err| DesktopError::PlatformError {
                operation: "NotchHandle::spawn",
                detail: err.to_string(),
            })?;

        match init_rx.recv() {
            Ok(Ok(hwnd_raw)) => Ok(Self {
                hwnd_raw,
                alive,
                shared_snapshot,
                worker: Some(worker),
            }),
            Ok(Err(err)) => {
                let _ = worker.join();
                Err(err)
            }
            Err(_) => {
                let _ = worker.join();
                Err(DesktopError::PlatformError {
                    operation: "NotchHandle::spawn",
                    detail: "seadive-notch thread exited before initializing HWND".to_string(),
                })
            }
        }
    }

    /// Coalesces and displays the latest Hands-Free conversational snapshot without stealing focus.
    pub fn update(&self, snapshot: NotchSnapshot) -> Result<(), DesktopError> {
        if let Ok(mut guard) = self.shared_snapshot.lock() {
            *guard = Some(snapshot);
        }
        if !self.alive.load(Ordering::Acquire) {
            return Ok(());
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        // SAFETY: `hwnd` belongs to our live `seadive-notch` thread until `WM_NCDESTROY` clears `alive`.
        unsafe { PostMessageW(Some(hwnd), WM_APP_UPDATE, WPARAM(0), LPARAM(0)) }.map_err(|err| {
            DesktopError::PlatformError {
                operation: "NotchHandle::update",
                detail: err.to_string(),
            }
        })
    }

    /// Hides the notch immediately and stops its animation timer (`0%` idle CPU).
    pub fn hide(&self) -> Result<(), DesktopError> {
        if let Ok(mut guard) = self.shared_snapshot.lock() {
            *guard = None;
        }
        if !self.alive.load(Ordering::Acquire) {
            return Ok(());
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        // SAFETY: `hwnd` belongs to our live `seadive-notch` thread until `WM_NCDESTROY` clears `alive`.
        unsafe { PostMessageW(Some(hwnd), WM_APP_HIDE, WPARAM(0), LPARAM(0)) }.map_err(|err| {
            DesktopError::PlatformError {
                operation: "NotchHandle::hide",
                detail: err.to_string(),
            }
        })
    }
}

impl Drop for NotchHandle {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.shared_snapshot.lock() {
            *guard = None;
        }
        if self.alive.load(Ordering::Acquire) {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            // SAFETY: Signals the dedicated notch window to close cleanly before joining its thread.
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct NotchDib {
    hdc: HDC,
    hbmp: HBITMAP,
    prev_bmp: HGDIOBJ,
    width: i32,
    height: i32,
}

impl Drop for NotchDib {
    fn drop(&mut self) {
        // SAFETY: Restores prior bitmap, deletes owned DIB section, then deletes memory DC.
        unsafe {
            let _ = SelectObject(self.hdc, self.prev_bmp);
            let _ = DeleteObject(self.hbmp.into());
            let _ = DeleteDC(self.hdc);
        }
    }
}

struct NotchBrushes {
    solid: ID2D1SolidColorBrush,
}

struct NotchRenderer {
    d2d_factory: ID2D1Factory,
    dc_target: ID2D1DCRenderTarget,
    dwrite_factory: IDWriteFactory,
    eyebrow_format: IDWriteTextFormat,
    body_format: IDWriteTextFormat,
    btn_format: IDWriteTextFormat,
    input_format: IDWriteTextFormat,
    round_stroke: Option<ID2D1StrokeStyle>,
    brushes: NotchBrushes,
    cached_dib: Option<NotchDib>,
}

const fn d2d_color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn d2d_vec(x: f32, y: f32) -> impl Into<D2D1_ELLIPSE> {
    let mut e = D2D1_ELLIPSE::default();
    e.point.x = x;
    e.point.y = y;
    e
}

fn status_accent(status: NotchStatus) -> D2D1_COLOR_F {
    match status {
        NotchStatus::Listening => d2d_color(0.22, 0.80, 0.72, 1.0), // Soft aqua-emerald
        NotchStatus::Hearing => d2d_color(0.18, 0.84, 1.0, 1.0),    // Vibrant electric cyan
        NotchStatus::Thinking => d2d_color(0.55, 0.52, 0.99, 1.0),  // Indigo-violet
        NotchStatus::Acting => d2d_color(0.22, 0.74, 0.97, 1.0),    // Sky cyan
        NotchStatus::Paused => d2d_color(0.98, 0.75, 0.14, 1.0),    // Warm amber
        NotchStatus::Muted => d2d_color(0.98, 0.44, 0.52, 1.0),     // Coral rose
        NotchStatus::Completed => d2d_color(0.20, 0.83, 0.60, 1.0), // Emerald
        NotchStatus::Error => d2d_color(0.98, 0.36, 0.42, 1.0),     // Red-coral
    }
}

const fn status_label(status: NotchStatus) -> &'static str {
    match status {
        NotchStatus::Listening => "LISTENING",
        NotchStatus::Hearing => "HEARING YOU",
        NotchStatus::Thinking => "THINKING",
        NotchStatus::Acting => "WORKING",
        NotchStatus::Paused => "PAUSED",
        NotchStatus::Muted => "MUTED",
        NotchStatus::Completed => "DONE",
        NotchStatus::Error => "NOTICE",
    }
}

impl NotchRenderer {
    fn create() -> Result<Self, DesktopError> {
        // SAFETY: Single-threaded CPU Direct2D & shared DirectWrite initialization on notch thread.
        unsafe {
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).map_err(|e| {
                    DesktopError::PlatformError {
                        operation: "NotchRenderer::D2D1CreateFactory",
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
                    operation: "NotchRenderer::CreateDCRenderTarget",
                    detail: e.to_string(),
                }
            })?;

            let solid = dc_target
                .CreateSolidColorBrush(&d2d_color(1.0, 1.0, 1.0, 1.0), None)
                .map_err(|e| DesktopError::PlatformError {
                    operation: "NotchRenderer::CreateSolidColorBrush",
                    detail: e.to_string(),
                })?;

            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 2.0,
                ..Default::default()
            };
            let round_stroke = d2d_factory.CreateStrokeStyle(&stroke_props, None).ok();

            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| DesktopError::PlatformError {
                    operation: "NotchRenderer::DWriteCreateFactory",
                    detail: e.to_string(),
                })?;

            let eyebrow_format = dwrite_factory
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    9.5,
                    w!("en-US"),
                )
                .map_err(|e| DesktopError::PlatformError {
                    operation: "CreateTextFormat(eyebrow)",
                    detail: e.to_string(),
                })?;

            let body_format = dwrite_factory
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    14.0,
                    w!("en-US"),
                )
                .map_err(|e| DesktopError::PlatformError {
                    operation: "CreateTextFormat(body)",
                    detail: e.to_string(),
                })?;
            let _ = body_format.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);

            let btn_format = dwrite_factory
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    11.5,
                    w!("en-US"),
                )
                .map_err(|e| DesktopError::PlatformError {
                    operation: "CreateTextFormat(btn)",
                    detail: e.to_string(),
                })?;
            let _ = btn_format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = btn_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);

            let input_format = dwrite_factory
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    12.5,
                    w!("en-US"),
                )
                .map_err(|e| DesktopError::PlatformError {
                    operation: "CreateTextFormat(input)",
                    detail: e.to_string(),
                })?;
            let _ = input_format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = input_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);

            Ok(Self {
                d2d_factory,
                dc_target,
                dwrite_factory,
                eyebrow_format,
                body_format,
                btn_format,
                input_format,
                round_stroke,
                brushes: NotchBrushes { solid },
                cached_dib: None,
            })
        }
    }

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
            self.cached_dib = Some(NotchDib {
                hdc,
                hbmp,
                prev_bmp,
                width: dw,
                height: dh,
            });
            Some(hdc)
        }
    }

    unsafe fn fill_vertical_gradient(
        &self,
        rr: &D2D1_ROUNDED_RECT,
        top_color: D2D1_COLOR_F,
        bottom_color: D2D1_COLOR_F,
    ) {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: top_color,
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: bottom_color,
            },
        ];
        // SAFETY: Caller has active BeginDraw on `dc_target`.
        unsafe {
            if let Ok(coll) = self.dc_target.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) {
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: d2d_vec(rr.rect.left, rr.rect.top).into().point,
                    endPoint: d2d_vec(rr.rect.left, rr.rect.bottom).into().point,
                };
                if let Ok(brush) = self
                    .dc_target
                    .CreateLinearGradientBrush(&props, None, &coll)
                {
                    self.dc_target.FillRoundedRectangle(rr, &brush);
                }
            }
        }
    }

    unsafe fn stroke_vertical_gradient(
        &self,
        rr: &D2D1_ROUNDED_RECT,
        top_color: D2D1_COLOR_F,
        bottom_color: D2D1_COLOR_F,
        stroke_width: f32,
    ) {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: top_color,
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: bottom_color,
            },
        ];
        // SAFETY: Caller has active BeginDraw on `dc_target`.
        unsafe {
            if let Ok(coll) = self.dc_target.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) {
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: d2d_vec(rr.rect.left, rr.rect.top).into().point,
                    endPoint: d2d_vec(rr.rect.left, rr.rect.bottom).into().point,
                };
                if let Ok(brush) = self
                    .dc_target
                    .CreateLinearGradientBrush(&props, None, &coll)
                {
                    self.dc_target
                        .DrawRoundedRectangle(rr, &brush, stroke_width, None);
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragMode {
    None,
    Move {
        start_cursor: POINT,
        start_win_x: i32,
        start_win_y: i32,
    },
    Resize {
        hit: NotchHit,
        start_cursor: POINT,
        start_win: Rect,
        start_pill_w: i32,
        start_pill_h: i32,
    },
}

struct NotchWindowState {
    alive: Arc<AtomicBool>,
    ncdestroy_freed: Arc<AtomicBool>,
    shared_snapshot: Arc<Mutex<Option<NotchSnapshot>>>,
    audio_level: Arc<AtomicU32>,
    on_action: Arc<dyn Fn(NotchAction) + Send + Sync>,
    renderer: NotchRenderer,
    snapshot: Option<NotchSnapshot>,
    visible: bool,
    hwnd_shown: bool,
    positioned: bool,
    typewriter: Option<TypewriterReveal>,
    started_at: Instant,
    show_started_at: Instant,
    text_changed_at: Instant,
    timer_interval_ms: u32,
    cur_pill_w: f32,
    cur_pill_h: f32,
    target_pill_w: i32,
    target_pill_h: i32,
    base_pill_h: i32,
    user_resized: bool,
    smooth_audio: f32,
    hover_hit: NotchHit,
    pressed_button: Option<NotchButton>,
    tracking_leave: bool,
    drag: DragMode,
    typing_open: bool,
    input_focused: bool,
    input_text: String,
    caret_chars: usize,
    pending_surrogate: Option<u16>,
    prev_foreground: isize,
    win_x: i32,
    win_y: i32,
    hotkeys_registered: bool,
}

fn set_notch_hotkeys(hwnd: HWND, state: &mut NotchWindowState, enable: bool) {
    if state.hotkeys_registered == enable {
        return;
    }
    // SAFETY: Registers/unregisters the 4 global Hands-Free notch button shortcuts on our own HWND.
    unsafe {
        if enable {
            let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
            let _ = RegisterHotKey(Some(hwnd), HOTKEY_MUTE_ID, mods, u32::from(b'M'));
            let _ = RegisterHotKey(Some(hwnd), HOTKEY_PAUSE_ID, mods, u32::from(b'P'));
            let _ = RegisterHotKey(Some(hwnd), HOTKEY_STOP_ID, mods, u32::from(b'S'));
            let _ = RegisterHotKey(Some(hwnd), HOTKEY_TYPE_ID, mods, u32::from(b'T'));
        } else {
            let _ = UnregisterHotKey(Some(hwnd), HOTKEY_MUTE_ID);
            let _ = UnregisterHotKey(Some(hwnd), HOTKEY_PAUSE_ID);
            let _ = UnregisterHotKey(Some(hwnd), HOTKEY_STOP_ID);
            let _ = UnregisterHotKey(Some(hwnd), HOTKEY_TYPE_ID);
        }
    }
    state.hotkeys_registered = enable;
}

fn work_area_rect() -> Rect {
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

fn current_bounds() -> VirtualScreenBounds {
    virtual_screen_bounds().unwrap_or(VirtualScreenBounds {
        left: 0,
        top: 0,
        width: 1920,
        height: 1080,
    })
}

fn run_notch_thread(
    alive: Arc<AtomicBool>,
    shared_snapshot: Arc<Mutex<Option<NotchSnapshot>>>,
    audio_level: Arc<AtomicU32>,
    on_action: Arc<dyn Fn(NotchAction) + Send + Sync>,
    init_tx: mpsc::SyncSender<Result<isize, DesktopError>>,
) {
    // SAFETY: Standard Win32 STA COM + HWND message loop isolated to `seadive-notch`.
    unsafe {
        let com_initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let renderer = match NotchRenderer::create() {
            Ok(r) => r,
            Err(err) => {
                let _ = init_tx.send(Err(err));
                if com_initialized {
                    CoUninitialize();
                }
                return;
            }
        };
        let hinstance = match GetModuleHandleW(None) {
            Ok(m) => m,
            Err(err) => {
                let _ = init_tx.send(Err(DesktopError::PlatformError {
                    operation: "Notch::GetModuleHandleW",
                    detail: err.to_string(),
                }));
                if com_initialized {
                    CoUninitialize();
                }
                return;
            }
        };
        let class_name = w!("SeadiveNotchClass");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(notch_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let now = Instant::now();
        let ncdestroy_freed = Arc::new(AtomicBool::new(false));
        let boxed_state = Box::new(RefCell::new(NotchWindowState {
            alive: Arc::clone(&alive),
            ncdestroy_freed: Arc::clone(&ncdestroy_freed),
            shared_snapshot,
            audio_level,
            on_action,
            renderer,
            snapshot: None,
            visible: false,
            hwnd_shown: false,
            positioned: false,
            typewriter: None,
            started_at: now,
            show_started_at: now,
            text_changed_at: now,
            timer_interval_ms: 0,
            cur_pill_w: DEFAULT_PILL_W as f32,
            cur_pill_h: DEFAULT_PILL_H as f32,
            target_pill_w: DEFAULT_PILL_W,
            target_pill_h: DEFAULT_PILL_H,
            base_pill_h: DEFAULT_PILL_H,
            user_resized: false,
            smooth_audio: 0.0,
            hover_hit: NotchHit::None,
            pressed_button: None,
            tracking_leave: false,
            drag: DragMode::None,
            typing_open: false,
            input_focused: false,
            input_text: String::new(),
            caret_chars: 0,
            pending_surrogate: None,
            prev_foreground: 0,
            win_x: 0,
            win_y: 0,
            hotkeys_registered: false,
        }));
        // Transfer ownership to raw pointer BEFORE `CreateWindowExW` so any synchronous messages
        // during creation never alias a live stack `Box` (avoiding Stacked Borrows UB & double-free).
        let raw_ptr = Box::into_raw(boxed_state);

        let hwnd = match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class_name,
            w!("Seadive Hands-Free"),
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
                    operation: "Notch::CreateWindowExW",
                    detail: err.to_string(),
                }));
                if com_initialized {
                    CoUninitialize();
                }
                return;
            }
        };

        crate::window::exclude_window_from_capture(hwnd);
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

fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map_or(s.len(), |(byte_idx, _)| byte_idx)
}

fn set_window_focusable(hwnd: HWND, focusable: bool) {
    // SAFETY: Updates WS_EX_NOACTIVATE on our own notch HWND.
    unsafe {
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next = if focusable {
            ex_style & !(WS_EX_NOACTIVATE.0 as isize)
        } else {
            ex_style | (WS_EX_NOACTIVATE.0 as isize)
        };
        if next != ex_style {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

fn open_typing_mode(hwnd: HWND, cell: &RefCell<NotchWindowState>) {
    // Capture prior foreground HWND before acquiring focus (also refreshes when returning from another app).
    let fg = unsafe { GetForegroundWindow() };
    let needs_focus = {
        let Ok(mut state) = cell.try_borrow_mut() else {
            return;
        };
        if !fg.0.is_null() && fg != hwnd {
            state.prev_foreground = fg.0 as isize;
        }
        if !state.typing_open {
            state.typing_open = true;
            state.pending_surrogate = None;
            let needed_h = state.base_pill_h.max(DEFAULT_PILL_H) + INPUT_BAR_EXTRA_H;
            if state.target_pill_h < needed_h {
                state.target_pill_h = needed_h;
            }
        }
        true
    };
    if needs_focus {
        set_window_focusable(hwnd, true);
        // SAFETY: Explicit user click on `Type` or `InputBox` grants foreground focus so WM_CHAR arrives here.
        unsafe {
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
        }
    }
    let got_focus = unsafe { GetFocus() == hwnd };
    if let Ok(mut state) = cell.try_borrow_mut() {
        state.input_focused = got_focus;
        ensure_notch_timer(hwnd, &mut state);
        render_notch_window(hwnd, &mut state);
    }
}

fn close_typing_mode(hwnd: HWND, cell: &RefCell<NotchWindowState>, restore_focus: bool) {
    let prev_to_restore = {
        let Ok(mut state) = cell.try_borrow_mut() else {
            return;
        };
        if !state.typing_open {
            return;
        }
        state.typing_open = false;
        state.input_focused = false;
        state.pending_surrogate = None;
        recompute_target_height(&mut state);
        if restore_focus && state.prev_foreground != 0 {
            let p = state.prev_foreground;
            state.prev_foreground = 0;
            Some(p)
        } else {
            None
        }
    };
    set_window_focusable(hwnd, false);
    if let Some(prev_raw) = prev_to_restore {
        let prev = HWND(prev_raw as *mut c_void);
        // SAFETY: Restores focus only if previous window still exists.
        unsafe {
            if IsWindow(Some(prev)).as_bool() {
                let _ = SetForegroundWindow(prev);
            }
        }
    }
    if let Ok(mut state) = cell.try_borrow_mut() {
        ensure_notch_timer(hwnd, &mut state);
        render_notch_window(hwnd, &mut state);
    }
}

fn read_clipboard_unicode() -> Option<String> {
    // SAFETY: Standard Win32 CF_UNICODETEXT clipboard read bounded by `GlobalSize`.
    unsafe {
        if OpenClipboard(None).is_err() {
            return None;
        }
        let result = (|| -> Option<String> {
            let handle = GetClipboardData(CF_UNICODETEXT_FMT).ok()?;
            let hglobal = HGLOBAL(handle.0);
            let max_u16 = (GlobalSize(hglobal) / 2).min(MAX_INPUT_CHARS * 2);
            if max_u16 == 0 {
                return None;
            }
            let ptr = GlobalLock(hglobal).cast::<u16>();
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while len < max_u16 && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(hglobal);
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}

fn recompute_target_height(state: &mut NotchWindowState) {
    let Some(snap) = &state.snapshot else {
        return;
    };
    let text = snap.text.trim();
    let max_text_w = (state.target_pill_w - 76).max(120) as f32;
    let wide: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: Valid DirectWrite factory and text format on notch thread.
    let measured_h = unsafe {
        state
            .renderer
            .dwrite_factory
            .CreateTextLayout(&wide, &state.renderer.body_format, max_text_w, 260.0)
            .ok()
            .and_then(|layout| {
                let mut m = DWRITE_TEXT_METRICS::default();
                layout.GetMetrics(&mut m).ok().map(|()| m.height)
            })
            .unwrap_or(20.0)
    };
    let auto_base = (measured_h + 44.0).ceil().clamp(MIN_PILL_H as f32, 240.0) as i32;
    if !state.user_resized {
        state.base_pill_h = auto_base.max(DEFAULT_PILL_H);
    }
    state.target_pill_h = if state.typing_open {
        state.base_pill_h.max(DEFAULT_PILL_H) + INPUT_BAR_EXTRA_H
    } else {
        state.base_pill_h
    };
}

fn compute_timer_interval(
    visible: bool,
    animating: bool,
    status: Option<NotchStatus>,
    typing_open: bool,
    input_focused: bool,
) -> u32 {
    if !visible {
        return 0;
    }
    let active_status = status.is_some_and(|s| {
        matches!(
            s,
            NotchStatus::Hearing | NotchStatus::Thinking | NotchStatus::Acting
        )
    });
    if animating || active_status {
        return TIMER_FAST_MS;
    }
    if typing_open && input_focused {
        return TIMER_CARET_MS;
    }
    if status == Some(NotchStatus::Listening) {
        return TIMER_IDLE_MS;
    }
    0
}

fn desired_timer_interval(state: &NotchWindowState) -> u32 {
    let opening = state.show_started_at.elapsed().as_millis() as f32 <= OPEN_ANIM_MS;
    let morphing = (state.cur_pill_w - state.target_pill_w as f32).abs() > 0.5
        || (state.cur_pill_h - state.target_pill_h as f32).abs() > 0.5;
    let typing_text = state
        .typewriter
        .as_ref()
        .is_some_and(|tw| !tw.is_finished());
    let text_fading = state.text_changed_at.elapsed().as_millis() < 220;
    compute_timer_interval(
        state.visible,
        opening || morphing || typing_text || text_fading,
        state.snapshot.as_ref().map(|s| s.status),
        state.typing_open,
        state.input_focused,
    )
}

fn ensure_notch_timer(hwnd: HWND, state: &mut NotchWindowState) {
    let want = desired_timer_interval(state);
    if want == state.timer_interval_ms {
        return;
    }
    // SAFETY: Manages single animation timer on our own notch HWND.
    unsafe {
        if want == 0 {
            let _ = KillTimer(Some(hwnd), TIMER_ANIM_ID);
        } else {
            let _ = SetTimer(Some(hwnd), TIMER_ANIM_ID, want, None);
        }
    }
    state.timer_interval_ms = want;
}

fn hide_notch_window(hwnd: HWND, cell: &RefCell<NotchWindowState>) {
    let was_typing = {
        let Ok(mut state) = cell.try_borrow_mut() else {
            return;
        };
        state.visible = false;
        state.hwnd_shown = false;
        state.drag = DragMode::None;
        state.pressed_button = None;
        state.hover_hit = NotchHit::None;
        state.tracking_leave = false;
        state.input_text.clear();
        state.caret_chars = 0;
        state.pending_surrogate = None;
        state.prev_foreground = 0;
        state.input_focused = false;
        let typing = state.typing_open;
        state.typing_open = false;
        state.renderer.cached_dib = None;
        state.timer_interval_ms = 0;
        set_notch_hotkeys(hwnd, &mut state, false);
        typing
    };
    if was_typing {
        set_window_focusable(hwnd, false);
    }
    // SAFETY: Stops timer, releases capture if held (outside `RefCell` borrow), and hides window cleanly.
    unsafe {
        let _ = ReleaseCapture();
        let _ = KillTimer(Some(hwnd), TIMER_ANIM_ID);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

fn apply_cursor_for_hit(hit: NotchHit) {
    let cursor_id = match hit {
        NotchHit::Button(_) => IDC_HAND,
        NotchHit::InputBox => IDC_IBEAM,
        NotchHit::ResizeLeft | NotchHit::ResizeRight => IDC_SIZEWE,
        NotchHit::ResizeBottom => IDC_SIZENS,
        NotchHit::ResizeBottomLeft => IDC_SIZENESW,
        NotchHit::ResizeBottomRight => IDC_SIZENWSE,
        NotchHit::DragBody => IDC_SIZEALL,
        NotchHit::None => IDC_ARROW,
    };
    // SAFETY: Standard system cursor lookup and assignment.
    unsafe {
        if let Ok(cursor) = LoadCursorW(None, cursor_id) {
            let _ = SetCursor(Some(cursor));
        }
    }
}

unsafe extern "system" fn notch_wndproc(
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

    // SAFETY: `GWLP_USERDATA` holds `*mut RefCell<NotchWindowState>` initialized in `WM_CREATE` until `WM_NCDESTROY`.
    let state_ptr =
        unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RefCell<NotchWindowState> };
    if !state_ptr.is_null() {
        let cell = unsafe { &*state_ptr };
        match msg {
            WM_APP_UPDATE | WM_APP_HIDE => {
                let should_hide = {
                    let Ok(mut state) = cell.try_borrow_mut() else {
                        return LRESULT(0);
                    };
                    let next = state.shared_snapshot.lock().ok().and_then(|g| g.clone());
                    match next {
                        Some(snap) => {
                            let text_changed = state
                                .snapshot
                                .as_ref()
                                .is_none_or(|prev| prev.text != snap.text);
                            if text_changed {
                                state.typewriter = Some(TypewriterReveal::new(
                                    snap.text.clone(),
                                    snap.animate_typing,
                                ));
                                state.text_changed_at = Instant::now();
                            }
                            let was_visible = state.visible;
                            state.snapshot = Some(snap);
                            recompute_target_height(&mut state);
                            if !state.positioned {
                                let wa = work_area_rect();
                                let win = default_notch_window_rect(
                                    wa,
                                    state.target_pill_w,
                                    state.target_pill_h,
                                    state.typing_open,
                                );
                                state.win_x = win.left;
                                state.win_y = win.top;
                                state.cur_pill_w = state.target_pill_w as f32;
                                state.cur_pill_h = state.target_pill_h as f32;
                                state.positioned = true;
                            }
                            if !was_visible {
                                state.visible = true;
                                state.show_started_at = Instant::now();
                                set_notch_hotkeys(hwnd, &mut state, true);
                            }
                            render_notch_window(hwnd, &mut state);
                            ensure_notch_timer(hwnd, &mut state);
                            false
                        }
                        None => true,
                    }
                };
                if should_hide {
                    hide_notch_window(hwnd, cell);
                }
                return LRESULT(0);
            }
            WM_MOUSEACTIVATE => {
                let activate = cell.try_borrow().is_ok_and(|state| {
                    if !state.typing_open {
                        return false;
                    }
                    let mut cur = POINT::default();
                    if unsafe { GetCursorPos(&mut cur) }.is_err() {
                        return false;
                    }
                    let layout = compute_notch_layout(
                        state.cur_pill_w.round() as i32,
                        state.cur_pill_h.round() as i32,
                        true,
                    );
                    let lx = cur.x - state.win_x;
                    let ly = cur.y - state.win_y;
                    hit_test_notch(&layout, lx, ly) == NotchHit::InputBox
                });
                return LRESULT(if activate {
                    MA_ACTIVATE as isize
                } else {
                    MA_NOACTIVATE as isize
                });
            }
            WM_SETCURSOR => {
                if let Ok(state) = cell.try_borrow() {
                    apply_cursor_for_hit(state.hover_hit);
                }
                return LRESULT(1);
            }
            WM_MOUSEMOVE => {
                let lx = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
                let ly = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
                let move_pos = {
                    let Ok(mut state) = cell.try_borrow_mut() else {
                        return LRESULT(0);
                    };
                    if !state.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        if unsafe { TrackMouseEvent(&mut tme) }.is_ok() {
                            state.tracking_leave = true;
                        }
                    }
                    match state.drag {
                        DragMode::Move {
                            start_cursor,
                            start_win_x,
                            start_win_y,
                        } => {
                            let mut cur = POINT::default();
                            if unsafe { GetCursorPos(&mut cur) }.is_ok() {
                                let bounds = current_bounds();
                                let layout = compute_notch_layout(
                                    state.cur_pill_w.round() as i32,
                                    state.cur_pill_h.round() as i32,
                                    state.typing_open,
                                );
                                let (nx, ny) = clamp_notch_window_pos(
                                    start_win_x + (cur.x - start_cursor.x),
                                    start_win_y + (cur.y - start_cursor.y),
                                    layout.win_w,
                                    layout.win_h,
                                    bounds,
                                );
                                state.win_x = nx;
                                state.win_y = ny;
                                Some((nx, ny))
                            } else {
                                None
                            }
                        }
                        DragMode::Resize {
                            hit,
                            start_cursor,
                            start_win,
                            start_pill_w,
                            start_pill_h,
                        } => {
                            let mut cur = POINT::default();
                            if unsafe { GetCursorPos(&mut cur) }.is_ok() {
                                let bounds = current_bounds();
                                let dx = cur.x - start_cursor.x;
                                let dy = cur.y - start_cursor.y;
                                let (nx, ny, nw, raw_nh) = apply_resize_drag(
                                    start_win,
                                    start_pill_w,
                                    start_pill_h,
                                    hit,
                                    dx,
                                    dy,
                                    bounds,
                                );
                                let min_h = if state.typing_open {
                                    MIN_PILL_H + INPUT_BAR_EXTRA_H
                                } else {
                                    MIN_PILL_H
                                };
                                let nh = raw_nh.max(min_h);
                                state.user_resized = true;
                                state.win_x = nx;
                                state.win_y = ny;
                                state.target_pill_w = nw;
                                state.target_pill_h = nh;
                                state.base_pill_h = if state.typing_open {
                                    (nh - INPUT_BAR_EXTRA_H).max(MIN_PILL_H)
                                } else {
                                    nh
                                };
                                state.cur_pill_w = nw as f32;
                                state.cur_pill_h = nh as f32;
                                render_notch_window(hwnd, &mut state);
                            }
                            return LRESULT(0);
                        }
                        DragMode::None => {
                            let layout = compute_notch_layout(
                                state.cur_pill_w.round() as i32,
                                state.cur_pill_h.round() as i32,
                                state.typing_open,
                            );
                            let hit = hit_test_notch(&layout, lx, ly);
                            if hit != state.hover_hit {
                                state.hover_hit = hit;
                                apply_cursor_for_hit(hit);
                                render_notch_window(hwnd, &mut state);
                            }
                            None
                        }
                    }
                };
                if let Some((nx, ny)) = move_pos {
                    unsafe {
                        let _ = SetWindowPos(
                            hwnd,
                            Some(HWND_TOPMOST),
                            nx,
                            ny,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                }
                return LRESULT(0);
            }
            WM_MOUSELEAVE_MSG => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    state.tracking_leave = false;
                    if matches!(state.drag, DragMode::None) && state.hover_hit != NotchHit::None {
                        state.hover_hit = NotchHit::None;
                        render_notch_window(hwnd, &mut state);
                    }
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let lx = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
                let ly = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
                let open_input = {
                    let Ok(mut state) = cell.try_borrow_mut() else {
                        return LRESULT(0);
                    };
                    let layout = compute_notch_layout(
                        state.cur_pill_w.round() as i32,
                        state.cur_pill_h.round() as i32,
                        state.typing_open,
                    );
                    let hit = hit_test_notch(&layout, lx, ly);
                    state.hover_hit = hit;
                    match hit {
                        NotchHit::Button(btn) => {
                            state.pressed_button = Some(btn);
                            unsafe {
                                let _ = SetCapture(hwnd);
                            }
                            render_notch_window(hwnd, &mut state);
                            false
                        }
                        NotchHit::InputBox => true,
                        NotchHit::DragBody => {
                            let mut cur = POINT::default();
                            if unsafe { GetCursorPos(&mut cur) }.is_ok() {
                                state.drag = DragMode::Move {
                                    start_cursor: cur,
                                    start_win_x: state.win_x,
                                    start_win_y: state.win_y,
                                };
                                unsafe {
                                    let _ = SetCapture(hwnd);
                                }
                                apply_cursor_for_hit(NotchHit::DragBody);
                            }
                            false
                        }
                        NotchHit::ResizeLeft
                        | NotchHit::ResizeRight
                        | NotchHit::ResizeBottom
                        | NotchHit::ResizeBottomLeft
                        | NotchHit::ResizeBottomRight => {
                            let mut cur = POINT::default();
                            let mut wr = RECT::default();
                            if unsafe { GetCursorPos(&mut cur) }.is_ok()
                                && unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok()
                            {
                                // Anchor `top` to `state.win_y` (not animated `wr.top` which includes `slide_y`).
                                state.drag = DragMode::Resize {
                                    hit,
                                    start_cursor: cur,
                                    start_win: Rect {
                                        left: wr.left,
                                        top: state.win_y,
                                        right: wr.right,
                                        bottom: state.win_y + (wr.bottom - wr.top),
                                    },
                                    start_pill_w: state.cur_pill_w.round() as i32,
                                    start_pill_h: state.cur_pill_h.round() as i32,
                                };
                                unsafe {
                                    let _ = SetCapture(hwnd);
                                }
                                apply_cursor_for_hit(hit);
                            }
                            false
                        }
                        NotchHit::None => false,
                    }
                };
                if open_input {
                    open_typing_mode(hwnd, cell);
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let lx = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
                let ly = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
                let (pressed, was_dragging, clicked_btn, on_action, was_typing) = {
                    let Ok(mut state) = cell.try_borrow_mut() else {
                        return LRESULT(0);
                    };
                    let pressed = state.pressed_button.take();
                    let was_dragging = !matches!(state.drag, DragMode::None);
                    state.drag = DragMode::None;
                    let clicked = pressed.and_then(|btn| {
                        let layout = compute_notch_layout(
                            state.cur_pill_w.round() as i32,
                            state.cur_pill_h.round() as i32,
                            state.typing_open,
                        );
                        (hit_test_notch(&layout, lx, ly) == NotchHit::Button(btn)).then_some(btn)
                    });
                    (
                        pressed,
                        was_dragging,
                        clicked,
                        Arc::clone(&state.on_action),
                        state.typing_open,
                    )
                };
                if pressed.is_some() || was_dragging {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
                if let Some(btn) = clicked_btn {
                    match btn {
                        NotchButton::Mute => on_action(NotchAction::ToggleMute),
                        NotchButton::Pause => on_action(NotchAction::TogglePause),
                        NotchButton::Stop => on_action(NotchAction::Stop),
                        NotchButton::Type => {
                            if was_typing {
                                close_typing_mode(hwnd, cell, true);
                            } else {
                                open_typing_mode(hwnd, cell);
                            }
                        }
                    }
                }
                if pressed.is_some()
                    && let Ok(mut state) = cell.try_borrow_mut()
                    && state.visible
                {
                    render_notch_window(hwnd, &mut state);
                }
                return LRESULT(0);
            }
            WM_CAPTURECHANGED => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    state.drag = DragMode::None;
                    state.pressed_button = None;
                }
                return LRESULT(0);
            }
            WM_SETFOCUS => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    state.input_focused = state.typing_open;
                    ensure_notch_timer(hwnd, &mut state);
                    if state.visible {
                        render_notch_window(hwnd, &mut state);
                    }
                }
                return LRESULT(0);
            }
            WM_KILLFOCUS => {
                let action = {
                    let Ok(mut state) = cell.try_borrow_mut() else {
                        return LRESULT(0);
                    };
                    state.input_focused = false;
                    if !state.typing_open {
                        0
                    } else if state.input_text.trim().is_empty() {
                        state.prev_foreground = 0;
                        1
                    } else {
                        state.prev_foreground = 0;
                        2
                    }
                };
                if action == 1 {
                    close_typing_mode(hwnd, cell, false);
                } else if action == 2 {
                    set_window_focusable(hwnd, false);
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        ensure_notch_timer(hwnd, &mut state);
                        render_notch_window(hwnd, &mut state);
                    }
                }
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                let ctrl = unsafe { (GetKeyState(i32::from(VK_CONTROL.0)) as u16 & 0x8000) != 0 };
                let (typing, char_len) = match cell.try_borrow() {
                    Ok(state) => (state.typing_open, state.input_text.chars().count()),
                    Err(_) => return LRESULT(0),
                };
                if !typing {
                    return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
                }
                if vk == VK_ESCAPE.0 {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        state.input_text.clear();
                        state.caret_chars = 0;
                    }
                    close_typing_mode(hwnd, cell, true);
                    return LRESULT(0);
                }
                if vk == VK_RETURN.0 {
                    let (trimmed, on_action) = {
                        let Ok(mut state) = cell.try_borrow_mut() else {
                            return LRESULT(0);
                        };
                        let t = state.input_text.trim().to_string();
                        state.input_text.clear();
                        state.caret_chars = 0;
                        (t, Arc::clone(&state.on_action))
                    };
                    close_typing_mode(hwnd, cell, true);
                    if !trimmed.is_empty() {
                        on_action(NotchAction::SubmitText(trimmed));
                    }
                    return LRESULT(0);
                }
                // Win32 WM_KEYDOWN always supplies uppercase ASCII VK codes (0x56 for 'V'; 0x76 is VK_F7).
                if ctrl && vk == u16::from(b'V') {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        state.pending_surrogate = None;
                    }
                    if let Some(pasted) = read_clipboard_unicode() {
                        let clean: String = pasted
                            .chars()
                            .map(|c| {
                                if c == '\r' || c == '\n' || c == '\t' {
                                    ' '
                                } else {
                                    c
                                }
                            })
                            .filter(|c| !c.is_control())
                            .take(MAX_INPUT_CHARS.saturating_sub(char_len))
                            .collect();
                        if !clean.is_empty()
                            && let Ok(mut state) = cell.try_borrow_mut()
                        {
                            let idx = char_to_byte_idx(&state.input_text, state.caret_chars);
                            state.input_text.insert_str(idx, &clean);
                            state.caret_chars += clean.chars().count();
                            render_notch_window(hwnd, &mut state);
                        }
                    }
                    return LRESULT(0);
                }
                if let Ok(mut state) = cell.try_borrow_mut() {
                    match vk {
                        x if x == VK_BACK.0 => {
                            state.pending_surrogate = None;
                            if state.caret_chars > 0 {
                                let start =
                                    char_to_byte_idx(&state.input_text, state.caret_chars - 1);
                                let end = char_to_byte_idx(&state.input_text, state.caret_chars);
                                state.input_text.replace_range(start..end, "");
                                state.caret_chars -= 1;
                                render_notch_window(hwnd, &mut state);
                            }
                        }
                        x if x == VK_DELETE.0 => {
                            state.pending_surrogate = None;
                            if state.caret_chars < char_len {
                                let start = char_to_byte_idx(&state.input_text, state.caret_chars);
                                let end =
                                    char_to_byte_idx(&state.input_text, state.caret_chars + 1);
                                state.input_text.replace_range(start..end, "");
                                render_notch_window(hwnd, &mut state);
                            }
                        }
                        x if x == VK_LEFT.0 => {
                            state.pending_surrogate = None;
                            if state.caret_chars > 0 {
                                state.caret_chars -= 1;
                                render_notch_window(hwnd, &mut state);
                            }
                        }
                        x if x == VK_RIGHT.0 => {
                            state.pending_surrogate = None;
                            if state.caret_chars < char_len {
                                state.caret_chars += 1;
                                render_notch_window(hwnd, &mut state);
                            }
                        }
                        x if x == VK_HOME.0 => {
                            state.pending_surrogate = None;
                            state.caret_chars = 0;
                            render_notch_window(hwnd, &mut state);
                        }
                        x if x == VK_END.0 => {
                            state.pending_surrogate = None;
                            state.caret_chars = char_len;
                            render_notch_window(hwnd, &mut state);
                        }
                        _ => {}
                    }
                }
                return LRESULT(0);
            }
            WM_CHAR => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    if !state.typing_open {
                        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
                    }
                    let code = (wparam.0 & 0xFFFF) as u16;
                    if code < 0x20 || code == 0x7F {
                        return LRESULT(0);
                    }
                    let decoded = if (0xD800..=0xDBFF).contains(&code) {
                        state.pending_surrogate = Some(code);
                        None
                    } else if (0xDC00..=0xDFFF).contains(&code) {
                        state
                            .pending_surrogate
                            .take()
                            .and_then(|hi| char::decode_utf16([hi, code]).next())
                            .and_then(Result::ok)
                    } else {
                        state.pending_surrogate = None;
                        char::from_u32(u32::from(code))
                    };
                    if let Some(ch) = decoded
                        && state.input_text.chars().count() < MAX_INPUT_CHARS
                    {
                        let idx = char_to_byte_idx(&state.input_text, state.caret_chars);
                        state.input_text.insert(idx, ch);
                        state.caret_chars += 1;
                        render_notch_window(hwnd, &mut state);
                    }
                }
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == TIMER_ANIM_ID => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    if !state.visible {
                        ensure_notch_timer(hwnd, &mut state);
                        return LRESULT(0);
                    }
                    if let Some(tw) = state.typewriter.as_mut() {
                        let _ = tw.advance(CHARS_PER_TICK);
                    }
                    if !matches!(state.drag, DragMode::Resize { .. }) {
                        let prev_w = state.cur_pill_w;
                        let dw = state.target_pill_w as f32 - state.cur_pill_w;
                        let dh = state.target_pill_h as f32 - state.cur_pill_h;
                        state.cur_pill_w = if dw.abs() < 0.6 {
                            state.target_pill_w as f32
                        } else {
                            state.cur_pill_w + dw * 0.28
                        };
                        state.cur_pill_h = if dh.abs() < 0.6 {
                            state.target_pill_h as f32
                        } else {
                            state.cur_pill_h + dh * 0.28
                        };
                        if (state.cur_pill_w - prev_w).abs() > 0.01 {
                            state.win_x -= ((state.cur_pill_w - prev_w) * 0.5).round() as i32;
                        }
                    }
                    let raw_bits = f32::from_bits(state.audio_level.load(Ordering::Relaxed));
                    let raw_rms = if raw_bits.is_finite() {
                        raw_bits.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let boosted = (raw_rms * 7.5).clamp(0.0, 1.0);
                    let rate = if boosted > state.smooth_audio {
                        0.45
                    } else {
                        0.20
                    };
                    if !state.smooth_audio.is_finite() {
                        state.smooth_audio = 0.0;
                    }
                    state.smooth_audio += (boosted - state.smooth_audio) * rate;

                    render_notch_window(hwnd, &mut state);
                    ensure_notch_timer(hwnd, &mut state);
                }
                return LRESULT(0);
            }
            WM_CLOSE => {
                hide_notch_window(hwnd, cell);
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            WM_HOTKEY => {
                let id = wparam.0 as i32;
                let (action_cb, was_typing) = match cell.try_borrow() {
                    Ok(state) => (Arc::clone(&state.on_action), state.typing_open),
                    Err(_) => return LRESULT(0),
                };
                match id {
                    HOTKEY_MUTE_ID => action_cb(NotchAction::ToggleMute),
                    HOTKEY_PAUSE_ID => action_cb(NotchAction::TogglePause),
                    HOTKEY_STOP_ID => action_cb(NotchAction::Stop),
                    HOTKEY_TYPE_ID => {
                        if was_typing {
                            close_typing_mode(hwnd, cell, true);
                        } else {
                            open_typing_mode(hwnd, cell);
                        }
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                unsafe {
                    let _ = UnregisterHotKey(Some(hwnd), HOTKEY_MUTE_ID);
                    let _ = UnregisterHotKey(Some(hwnd), HOTKEY_PAUSE_ID);
                    let _ = UnregisterHotKey(Some(hwnd), HOTKEY_STOP_ID);
                    let _ = UnregisterHotKey(Some(hwnd), HOTKEY_TYPE_ID);
                    let _ = KillTimer(Some(hwnd), TIMER_ANIM_ID);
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

unsafe fn draw_status_indicator(
    r: &NotchRenderer,
    cx: f32,
    cy: f32,
    status: NotchStatus,
    t: f32,
    audio_level: f32,
    alpha: f32,
) {
    let accent = status_accent(status);
    // SAFETY: Caller holds active BeginDraw on `r.dc_target`.
    unsafe {
        let mut a_col = accent;
        a_col.a *= alpha;
        match status {
            NotchStatus::Listening => {
                let pulse = (t * 2.6).sin() * 0.5 + 0.5;
                let mut halo = accent;
                halo.a = (0.14 + pulse * 0.16) * alpha;
                r.brushes.solid.SetColor(&halo);
                let mut ell = d2d_vec(cx, cy).into();
                ell.radiusX = 11.0 + pulse * 3.0;
                ell.radiusY = 11.0 + pulse * 3.0;
                r.dc_target.FillEllipse(&ell, &r.brushes.solid);

                r.brushes.solid.SetColor(&a_col);
                ell.radiusX = 6.0;
                ell.radiusY = 6.0;
                r.dc_target.FillEllipse(&ell, &r.brushes.solid);
            }
            NotchStatus::Hearing => {
                let amp = (0.28 + audio_level * 0.72).clamp(0.25, 1.0);
                let weights = [0.62f32, 1.0, 0.85, 0.55];
                let xs = [-9.0f32, -3.0, 3.0, 9.0];
                r.brushes.solid.SetColor(&a_col);
                for i in 0..4 {
                    let wave = ((t * 11.0 + i as f32 * 1.15).sin() * 0.5 + 0.5) * 0.65 + 0.35;
                    let half_h = (3.5 + 9.5 * amp * wave * weights[i]).clamp(3.0, 12.0);
                    let bar = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: cx + xs[i] - 1.8,
                            top: cy - half_h,
                            right: cx + xs[i] + 1.8,
                            bottom: cy + half_h,
                        },
                        radiusX: 1.8,
                        radiusY: 1.8,
                    };
                    r.dc_target.FillRoundedRectangle(&bar, &r.brushes.solid);
                }
            }
            NotchStatus::Thinking => {
                for i in 0..3 {
                    let phase = t * 5.2 - i as f32 * 0.75;
                    let bounce = (phase.sin() * 0.5 + 0.5).powi(2);
                    let mut c = accent;
                    c.a = (0.35 + bounce * 0.65) * alpha;
                    r.brushes.solid.SetColor(&c);
                    let mut ell =
                        d2d_vec(cx + (i as f32 - 1.0) * 8.0, cy - bounce * 4.0 + 1.5).into();
                    ell.radiusX = 2.6 + bounce * 0.8;
                    ell.radiusY = 2.6 + bounce * 0.8;
                    r.dc_target.FillEllipse(&ell, &r.brushes.solid);
                }
            }
            NotchStatus::Acting => {
                let phase = (t * 2.2) % 1.0;
                let mut ring = accent;
                ring.a = (1.0 - phase) * 0.45 * alpha;
                r.brushes.solid.SetColor(&ring);
                let mut ell = d2d_vec(cx, cy).into();
                ell.radiusX = 5.5 + phase * 10.5;
                ell.radiusY = 5.5 + phase * 10.5;
                r.dc_target.DrawEllipse(&ell, &r.brushes.solid, 1.8, None);

                r.brushes.solid.SetColor(&a_col);
                ell.radiusX = 5.5;
                ell.radiusY = 5.5;
                r.dc_target.FillEllipse(&ell, &r.brushes.solid);
            }
            NotchStatus::Paused => {
                r.brushes.solid.SetColor(&a_col);
                for dx in [-4.0f32, 4.0] {
                    let bar = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: cx + dx - 2.0,
                            top: cy - 7.0,
                            right: cx + dx + 2.0,
                            bottom: cy + 7.0,
                        },
                        radiusX: 1.6,
                        radiusY: 1.6,
                    };
                    r.dc_target.FillRoundedRectangle(&bar, &r.brushes.solid);
                }
            }
            NotchStatus::Muted => {
                let mut halo = accent;
                halo.a = 0.16 * alpha;
                r.brushes.solid.SetColor(&halo);
                let mut ell = d2d_vec(cx, cy).into();
                ell.radiusX = 11.0;
                ell.radiusY = 11.0;
                r.dc_target.FillEllipse(&ell, &r.brushes.solid);

                r.brushes.solid.SetColor(&a_col);
                ell.radiusX = 5.0;
                ell.radiusY = 5.0;
                r.dc_target.DrawEllipse(&ell, &r.brushes.solid, 1.8, None);
                let p0 = d2d_vec(cx - 7.0, cy - 7.0).into();
                let p1 = d2d_vec(cx + 7.0, cy + 7.0).into();
                r.dc_target.DrawLine(
                    p0.point,
                    p1.point,
                    &r.brushes.solid,
                    2.0,
                    r.round_stroke.as_ref(),
                );
            }
            NotchStatus::Completed => {
                let mut halo = accent;
                halo.a = 0.18 * alpha;
                r.brushes.solid.SetColor(&halo);
                let mut ell = d2d_vec(cx, cy).into();
                ell.radiusX = 11.0;
                ell.radiusY = 11.0;
                r.dc_target.FillEllipse(&ell, &r.brushes.solid);

                r.brushes.solid.SetColor(&a_col);
                if let Ok(path) = r.d2d_factory.CreatePathGeometry()
                    && let Ok(sink) = path.Open()
                {
                    let p0 = d2d_vec(cx - 5.5, cy + 0.2).into();
                    let p1 = d2d_vec(cx - 1.5, cy + 4.4).into();
                    let p2 = d2d_vec(cx + 6.0, cy - 4.0).into();
                    sink.BeginFigure(p0.point, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLines(&[p1.point, p2.point]);
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        r.dc_target.DrawGeometry(
                            &path,
                            &r.brushes.solid,
                            2.3,
                            r.round_stroke.as_ref(),
                        );
                    }
                }
            }
            NotchStatus::Error => {
                r.brushes.solid.SetColor(&a_col);
                let mut ell = d2d_vec(cx, cy).into();
                ell.radiusX = 9.0;
                ell.radiusY = 9.0;
                r.dc_target.DrawEllipse(&ell, &r.brushes.solid, 1.8, None);
                let p0 = d2d_vec(cx, cy - 4.2).into();
                let p1 = d2d_vec(cx, cy + 1.0).into();
                r.dc_target.DrawLine(
                    p0.point,
                    p1.point,
                    &r.brushes.solid,
                    2.0,
                    r.round_stroke.as_ref(),
                );
                let mut dot = d2d_vec(cx, cy + 4.6).into();
                dot.radiusX = 1.2;
                dot.radiusY = 1.2;
                r.dc_target.FillEllipse(&dot, &r.brushes.solid);
            }
        }
    }
}

unsafe fn draw_button_icon(
    r: &NotchRenderer,
    btn: NotchButton,
    cx: f32,
    cy: f32,
    color: D2D1_COLOR_F,
    muted: bool,
    paused: bool,
) {
    // SAFETY: Caller holds active BeginDraw on `r.dc_target`.
    unsafe {
        r.brushes.solid.SetColor(&color);
        let stroke = r.round_stroke.as_ref();
        match btn {
            NotchButton::Mute => {
                let cap = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - 2.3,
                        top: cy - 5.5,
                        right: cx + 2.3,
                        bottom: cy + 0.8,
                    },
                    radiusX: 2.3,
                    radiusY: 2.3,
                };
                r.dc_target.FillRoundedRectangle(&cap, &r.brushes.solid);
                let p0 = d2d_vec(cx - 4.5, cy - 0.5).into();
                let p1 = d2d_vec(cx - 4.5, cy + 2.2).into();
                let p2 = d2d_vec(cx + 4.5, cy + 2.2).into();
                let p3 = d2d_vec(cx + 4.5, cy - 0.5).into();
                if let Ok(path) = r.d2d_factory.CreatePathGeometry()
                    && let Ok(sink) = path.Open()
                {
                    sink.BeginFigure(p0.point, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLines(&[p1.point, p2.point, p3.point]);
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        r.dc_target
                            .DrawGeometry(&path, &r.brushes.solid, 1.3, stroke);
                    }
                }
                let s0 = d2d_vec(cx, cy + 2.2).into();
                let s1 = d2d_vec(cx, cy + 5.2).into();
                r.dc_target
                    .DrawLine(s0.point, s1.point, &r.brushes.solid, 1.3, stroke);
                if muted {
                    let x0 = d2d_vec(cx - 5.5, cy - 5.5).into();
                    let x1 = d2d_vec(cx + 5.5, cy + 5.5).into();
                    r.dc_target
                        .DrawLine(x0.point, x1.point, &r.brushes.solid, 1.7, stroke);
                }
            }
            NotchButton::Pause => {
                if paused {
                    if let Ok(path) = r.d2d_factory.CreatePathGeometry()
                        && let Ok(sink) = path.Open()
                    {
                        let p0 = d2d_vec(cx - 3.0, cy - 4.5).into();
                        let p1 = d2d_vec(cx + 4.5, cy).into();
                        let p2 = d2d_vec(cx - 3.0, cy + 4.5).into();
                        sink.BeginFigure(p0.point, D2D1_FIGURE_BEGIN_FILLED);
                        sink.AddLines(&[p1.point, p2.point]);
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        if sink.Close().is_ok() {
                            r.dc_target.FillGeometry(&path, &r.brushes.solid, None);
                        }
                    }
                } else {
                    for dx in [-2.6f32, 2.6] {
                        let bar = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: cx + dx - 1.3,
                                top: cy - 4.5,
                                right: cx + dx + 1.3,
                                bottom: cy + 4.5,
                            },
                            radiusX: 1.0,
                            radiusY: 1.0,
                        };
                        r.dc_target.FillRoundedRectangle(&bar, &r.brushes.solid);
                    }
                }
            }
            NotchButton::Stop => {
                let sq = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - 4.2,
                        top: cy - 4.2,
                        right: cx + 4.2,
                        bottom: cy + 4.2,
                    },
                    radiusX: 1.8,
                    radiusY: 1.8,
                };
                r.dc_target.FillRoundedRectangle(&sq, &r.brushes.solid);
            }
            NotchButton::Type => {
                let kb = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - 5.5,
                        top: cy - 3.8,
                        right: cx + 5.5,
                        bottom: cy + 3.8,
                    },
                    radiusX: 1.5,
                    radiusY: 1.5,
                };
                r.dc_target
                    .DrawRoundedRectangle(&kb, &r.brushes.solid, 1.3, stroke);
                for dx in [-2.6f32, 0.0, 2.6] {
                    let mut d = d2d_vec(cx + dx, cy - 0.8).into();
                    d.radiusX = 0.7;
                    d.radiusY = 0.7;
                    r.dc_target.FillEllipse(&d, &r.brushes.solid);
                }
                let sp0 = d2d_vec(cx - 2.6, cy + 1.8).into();
                let sp1 = d2d_vec(cx + 2.6, cy + 1.8).into();
                r.dc_target
                    .DrawLine(sp0.point, sp1.point, &r.brushes.solid, 1.2, stroke);
            }
        }
    }
}

fn render_notch_window(hwnd: HWND, state: &mut NotchWindowState) {
    let Some(snap) = state.snapshot.clone() else {
        return;
    };
    let pill_w = state.cur_pill_w.round() as i32;
    let pill_h = state.cur_pill_h.round() as i32;
    let layout = compute_notch_layout(pill_w, pill_h, state.typing_open);
    let dw = layout.win_w;
    let dh = layout.win_h;
    if dw <= 0 || dh <= 0 {
        return;
    }
    // Keep the notch pill and 4 quick-action buttons on-screen if auto-height grows near bottom edge.
    let (clamped_x, clamped_y) =
        clamp_notch_window_pos(state.win_x, state.win_y, dw, dh, current_bounds());
    state.win_x = clamped_x;
    state.win_y = clamped_y;

    let open_t =
        (state.show_started_at.elapsed().as_millis() as f32 / OPEN_ANIM_MS).clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - open_t).powi(3);
    let slide_y = -OPEN_SLIDE_PX * (1.0 - ease);
    let text_t = (state.text_changed_at.elapsed().as_millis() as f32 / 190.0).clamp(0.0, 1.0);
    let text_alpha = ease * (0.25 + 0.75 * text_t);
    let elapsed_s = state.started_at.elapsed().as_secs_f32();
    let accent = status_accent(snap.status);

    let Some(hdc_mem) = state.renderer.ensure_dib(dw, dh) else {
        return;
    };

    let visible_text = state
        .typewriter
        .as_ref()
        .map_or(snap.text.as_str(), TypewriterReveal::visible_slice);
    let eyebrow_wide: Vec<u16> = status_label(snap.status).encode_utf16().collect();
    let body_wide: Vec<u16> = visible_text.encode_utf16().collect();

    // SAFETY: Standard CPU Direct2D/DirectWrite drawing onto cached top-down BGRA DIB.
    unsafe {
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

            let radius = (layout.pill.height() as f32 * 0.44).clamp(22.0, 28.0);
            let pill_f = D2D_RECT_F {
                left: layout.pill.left as f32,
                top: layout.pill.top as f32,
                right: layout.pill.right as f32,
                bottom: layout.pill.bottom as f32,
            };

            // 1. Multi-layer soft ambient floating shadow beneath the notch pill.
            for (spread, dy, alpha) in [
                (8.0f32, 7.0f32, 0.08f32),
                (5.0, 5.0, 0.11),
                (2.5, 3.0, 0.14),
            ] {
                let sh_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: pill_f.left - spread,
                        top: pill_f.top + dy - spread * 0.35,
                        right: pill_f.right + spread,
                        bottom: pill_f.bottom + dy + spread * 0.55,
                    },
                    radiusX: radius + spread * 0.5,
                    radiusY: radius + spread * 0.5,
                };
                state
                    .renderer
                    .brushes
                    .solid
                    .SetColor(&d2d_color(0.0, 0.0, 0.0, alpha * ease));
                state
                    .renderer
                    .dc_target
                    .FillRoundedRectangle(&sh_rr, &state.renderer.brushes.solid);
            }

            // 2. Frosted smoked-obsidian glassmorphic notch pill body.
            let pill_rr = D2D1_ROUNDED_RECT {
                rect: pill_f,
                radiusX: radius,
                radiusY: radius,
            };
            state.renderer.fill_vertical_gradient(
                &pill_rr,
                d2d_color(0.08, 0.10, 0.16, 0.91 * ease),
                d2d_color(0.035, 0.045, 0.085, 0.94 * ease),
            );

            // 3. Soft accent ambient glow behind status orb (glass refraction tint).
            let orb_cx = pill_f.left + 30.0;
            let orb_cy = if state.typing_open {
                (layout.text_area.top + layout.text_area.bottom) as f32 * 0.5
            } else {
                (pill_f.top + pill_f.bottom) * 0.5
            };
            let glow_stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: d2d_color(accent.r, accent.g, accent.b, 0.22 * ease),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: d2d_color(accent.r, accent.g, accent.b, 0.0),
                },
            ];
            if let Ok(coll) = state.renderer.dc_target.CreateGradientStopCollection(
                &glow_stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) {
                let rprops = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center: d2d_vec(orb_cx + 6.0, orb_cy).into().point,
                    gradientOriginOffset: d2d_vec(0.0, 0.0).into().point,
                    radiusX: 78.0,
                    radiusY: 56.0,
                };
                if let Ok(rbrush) = state
                    .renderer
                    .dc_target
                    .CreateRadialGradientBrush(&rprops, None, &coll)
                {
                    state
                        .renderer
                        .dc_target
                        .FillRoundedRectangle(&pill_rr, &rbrush);
                }
            }

            // 4. Upper specular glass sheen inside top edge (smooth fade with no visible bottom seam).
            let sheen_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: pill_f.left + 2.0,
                    top: pill_f.top + 1.5,
                    right: pill_f.right - 2.0,
                    bottom: pill_f.top + (pill_f.bottom - pill_f.top) * 0.56,
                },
                radiusX: (radius - 2.0).max(10.0),
                radiusY: (radius - 3.0).max(10.0),
            };
            state.renderer.fill_vertical_gradient(
                &sheen_rr,
                d2d_color(1.0, 1.0, 1.0, 0.095 * ease),
                d2d_color(1.0, 1.0, 1.0, 0.0),
            );

            // 5. Crisp 1px vertical specular glass rim border subtly kissed by status accent.
            let rim_top = d2d_color(
                0.78 + accent.r * 0.22,
                0.82 + accent.g * 0.18,
                0.88 + accent.b * 0.12,
                0.30 * ease,
            );
            let rim_bot = d2d_color(1.0, 1.0, 1.0, 0.09 * ease);
            state
                .renderer
                .stroke_vertical_gradient(&pill_rr, rim_top, rim_bot, 1.15);

            // 6. Micro drag-handle bar at top-middle of pill.
            let handle_alpha = if state.hover_hit == NotchHit::DragBody
                || matches!(state.drag, DragMode::Move { .. })
            {
                0.48
            } else {
                0.20
            };
            let hcx = (pill_f.left + pill_f.right) * 0.5;
            let handle_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: hcx - 17.0,
                    top: pill_f.top + 5.0,
                    right: hcx + 17.0,
                    bottom: pill_f.top + 8.0,
                },
                radiusX: 1.5,
                radiusY: 1.5,
            };
            state
                .renderer
                .brushes
                .solid
                .SetColor(&d2d_color(1.0, 1.0, 1.0, handle_alpha * ease));
            state
                .renderer
                .dc_target
                .FillRoundedRectangle(&handle_rr, &state.renderer.brushes.solid);

            // 7. Subtle resize grip dots in bottom-right corner when hovering pill or resizing.
            let show_grip = !matches!(state.hover_hit, NotchHit::None)
                || matches!(state.drag, DragMode::Resize { .. });
            if show_grip {
                state
                    .renderer
                    .brushes
                    .solid
                    .SetColor(&d2d_color(1.0, 1.0, 1.0, 0.34 * ease));
                for (dx, dy) in [(11.0f32, 11.0f32), (16.0, 11.0), (11.0, 16.0)] {
                    let mut d = d2d_vec(pill_f.right - dx, pill_f.bottom - dy).into();
                    d.radiusX = 1.1;
                    d.radiusY = 1.1;
                    state
                        .renderer
                        .dc_target
                        .FillEllipse(&d, &state.renderer.brushes.solid);
                }
            }

            // 8. Animated status indicator on left.
            draw_status_indicator(
                &state.renderer,
                orb_cx,
                orb_cy,
                snap.status,
                elapsed_s,
                state.smooth_audio,
                ease,
            );

            // 9. Vertically centered eyebrow status caption + conversational `display_text`.
            let tx = layout.text_area.left as f32;
            let tw = layout.text_area.width().max(60) as f32;
            let th = layout.text_area.height().max(24) as f32;
            let body_max_h = (th - 14.0).max(18.0);
            let body_layout_opt = state
                .renderer
                .dwrite_factory
                .CreateTextLayout(&body_wide, &state.renderer.body_format, tw, body_max_h)
                .ok();
            let measured_body_h = body_layout_opt
                .as_ref()
                .and_then(|l| {
                    let mut m = DWRITE_TEXT_METRICS::default();
                    l.GetMetrics(&mut m).ok().map(|()| m.height)
                })
                .unwrap_or(18.0)
                .min(body_max_h);
            let block_h = 13.5 + measured_body_h;
            let area_center_y = (layout.text_area.top + layout.text_area.bottom) as f32 * 0.5;
            let min_ty = layout.pill.top as f32 + 12.0;
            let ty = (area_center_y - block_h * 0.5).max(min_ty) + (1.0 - text_t) * 3.0;

            state.renderer.brushes.solid.SetColor(&d2d_color(
                accent.r,
                accent.g,
                accent.b,
                0.88 * ease,
            ));
            if let Ok(eyebrow_layout) = state.renderer.dwrite_factory.CreateTextLayout(
                &eyebrow_wide,
                &state.renderer.eyebrow_format,
                tw,
                14.0,
            ) {
                let org = d2d_vec(tx, ty).into();
                state.renderer.dc_target.DrawTextLayout(
                    org.point,
                    &eyebrow_layout,
                    &state.renderer.brushes.solid,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }

            state
                .renderer
                .brushes
                .solid
                .SetColor(&d2d_color(0.96, 0.98, 1.0, 0.96 * text_alpha));
            if let Some(body_layout) = body_layout_opt {
                let org = d2d_vec(tx, ty + 13.5).into();
                state.renderer.dc_target.DrawTextLayout(
                    org.point,
                    &body_layout,
                    &state.renderer.brushes.solid,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }

            // 10. Optional inline `Type` glass text box inside bottom of pill.
            if let Some(ib) = layout.input_box {
                let ib_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: ib.left as f32,
                        top: ib.top as f32,
                        right: ib.right as f32,
                        bottom: ib.bottom as f32,
                    },
                    radiusX: 12.0,
                    radiusY: 12.0,
                };
                state
                    .renderer
                    .brushes
                    .solid
                    .SetColor(&d2d_color(1.0, 1.0, 1.0, 0.08 * ease));
                state
                    .renderer
                    .dc_target
                    .FillRoundedRectangle(&ib_rr, &state.renderer.brushes.solid);
                state
                    .renderer
                    .brushes
                    .solid
                    .SetColor(&d2d_color(0.22, 0.74, 0.97, 0.58 * ease));
                state.renderer.dc_target.DrawRoundedRectangle(
                    &ib_rr,
                    &state.renderer.brushes.solid,
                    1.2,
                    None,
                );

                let inner_l = ib.left as f32 + 12.0;
                let inner_w = (ib.width() - 24).max(40) as f32;
                let text_y = ib.top as f32 + 7.0;
                if state.input_text.is_empty() {
                    let ph: Vec<u16> = "Type a command or steer… (Enter)".encode_utf16().collect();
                    if let Ok(ph_layout) = state.renderer.dwrite_factory.CreateTextLayout(
                        &ph,
                        &state.renderer.input_format,
                        inner_w,
                        20.0,
                    ) {
                        state.renderer.brushes.solid.SetColor(&d2d_color(
                            0.75,
                            0.80,
                            0.88,
                            0.55 * ease,
                        ));
                        let org = d2d_vec(inner_l, text_y).into();
                        state.renderer.dc_target.DrawTextLayout(
                            org.point,
                            &ph_layout,
                            &state.renderer.brushes.solid,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }
                    let blink_on = state.input_focused
                        && (state.started_at.elapsed().as_millis() / 530) % 2 == 0;
                    if blink_on {
                        state.renderer.brushes.solid.SetColor(&d2d_color(
                            0.32,
                            0.82,
                            1.0,
                            0.92 * ease,
                        ));
                        let c0 = d2d_vec(inner_l, ib.top as f32 + 7.0).into();
                        let c1 = d2d_vec(inner_l, ib.bottom as f32 - 7.0).into();
                        state.renderer.dc_target.DrawLine(
                            c0.point,
                            c1.point,
                            &state.renderer.brushes.solid,
                            1.4,
                            None,
                        );
                    }
                } else {
                    let prefix_end = char_to_byte_idx(&state.input_text, state.caret_chars);
                    let prefix_wide: Vec<u16> =
                        state.input_text[..prefix_end].encode_utf16().collect();
                    let full_wide: Vec<u16> = state.input_text.encode_utf16().collect();
                    let caret_x_rel = state
                        .renderer
                        .dwrite_factory
                        .CreateTextLayout(&prefix_wide, &state.renderer.input_format, 16384.0, 20.0)
                        .ok()
                        .and_then(|l| {
                            let mut m = DWRITE_TEXT_METRICS::default();
                            l.GetMetrics(&mut m)
                                .ok()
                                .map(|()| m.widthIncludingTrailingWhitespace)
                        })
                        .unwrap_or(0.0);
                    let scroll_x = (caret_x_rel - inner_w + 4.0).max(0.0);
                    let clip_rc = D2D_RECT_F {
                        left: inner_l,
                        top: ib.top as f32 + 2.0,
                        right: inner_l + inner_w,
                        bottom: ib.bottom as f32 - 2.0,
                    };
                    state.renderer.dc_target.PushAxisAlignedClip(
                        &clip_rc,
                        windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    );
                    if let Ok(in_layout) = state.renderer.dwrite_factory.CreateTextLayout(
                        &full_wide,
                        &state.renderer.input_format,
                        16384.0,
                        20.0,
                    ) {
                        state.renderer.brushes.solid.SetColor(&d2d_color(
                            0.96,
                            0.98,
                            1.0,
                            0.96 * ease,
                        ));
                        let org = d2d_vec(inner_l - scroll_x, text_y).into();
                        state.renderer.dc_target.DrawTextLayout(
                            org.point,
                            &in_layout,
                            &state.renderer.brushes.solid,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }
                    let blink_on = state.input_focused
                        && (state.started_at.elapsed().as_millis() / 530) % 2 == 0;
                    if blink_on {
                        let cx =
                            (inner_l + caret_x_rel - scroll_x).clamp(inner_l, inner_l + inner_w);
                        state.renderer.brushes.solid.SetColor(&d2d_color(
                            0.32,
                            0.82,
                            1.0,
                            0.92 * ease,
                        ));
                        let c0 = d2d_vec(cx, ib.top as f32 + 7.0).into();
                        let c1 = d2d_vec(cx, ib.bottom as f32 - 7.0).into();
                        state.renderer.dc_target.DrawLine(
                            c0.point,
                            c1.point,
                            &state.renderer.brushes.solid,
                            1.4,
                            None,
                        );
                    }
                    state.renderer.dc_target.PopAxisAlignedClip();
                }
            }

            // 11. Four quick-action floating glassmorphic capsule buttons below the pill.
            for (btn, r) in &layout.buttons {
                let hovered = state.hover_hit == NotchHit::Button(*btn);
                let pressed = state.pressed_button == Some(*btn);
                let active_tint = match btn {
                    NotchButton::Mute if snap.muted => Some(d2d_color(0.98, 0.44, 0.52, 1.0)),
                    NotchButton::Pause if snap.paused => Some(d2d_color(0.98, 0.75, 0.14, 1.0)),
                    NotchButton::Stop if hovered || pressed => {
                        Some(d2d_color(0.98, 0.40, 0.46, 1.0))
                    }
                    NotchButton::Type if state.typing_open => {
                        Some(d2d_color(0.22, 0.74, 0.97, 1.0))
                    }
                    _ => None,
                };
                let bf = D2D_RECT_F {
                    left: r.left as f32,
                    top: r.top as f32,
                    right: r.right as f32,
                    bottom: r.bottom as f32,
                };
                let br = (r.height() as f32) * 0.5;
                // Soft button shadow
                let bsh = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: bf.left - 1.0,
                        top: bf.top + 2.5,
                        right: bf.right + 1.0,
                        bottom: bf.bottom + 4.0,
                    },
                    radiusX: br,
                    radiusY: br,
                };
                state
                    .renderer
                    .brushes
                    .solid
                    .SetColor(&d2d_color(0.0, 0.0, 0.0, 0.22 * ease));
                state
                    .renderer
                    .dc_target
                    .FillRoundedRectangle(&bsh, &state.renderer.brushes.solid);

                let brr = D2D1_ROUNDED_RECT {
                    rect: bf,
                    radiusX: br,
                    radiusY: br,
                };
                let (top_bg, bot_bg) = if let Some(t) = active_tint {
                    let boost = if pressed {
                        0.34
                    } else if hovered {
                        0.30
                    } else {
                        0.22
                    };
                    (
                        d2d_color(
                            0.09 + t.r * boost,
                            0.10 + t.g * boost,
                            0.15 + t.b * boost,
                            0.91 * ease,
                        ),
                        d2d_color(
                            0.05 + t.r * (boost * 0.7),
                            0.06 + t.g * (boost * 0.7),
                            0.10 + t.b * (boost * 0.7),
                            0.94 * ease,
                        ),
                    )
                } else if pressed {
                    (
                        d2d_color(0.20, 0.23, 0.32, 0.94 * ease),
                        d2d_color(0.11, 0.13, 0.20, 0.96 * ease),
                    )
                } else if hovered {
                    (
                        d2d_color(0.17, 0.20, 0.29, 0.92 * ease),
                        d2d_color(0.09, 0.11, 0.18, 0.94 * ease),
                    )
                } else {
                    (
                        d2d_color(0.10, 0.12, 0.19, 0.87 * ease),
                        d2d_color(0.05, 0.06, 0.11, 0.91 * ease),
                    )
                };
                state.renderer.fill_vertical_gradient(&brr, top_bg, bot_bg);

                let rim_c = match active_tint {
                    Some(t) => d2d_color(t.r, t.g, t.b, 0.58 * ease),
                    None if hovered => d2d_color(1.0, 1.0, 1.0, 0.34 * ease),
                    None => d2d_color(1.0, 1.0, 1.0, 0.20 * ease),
                };
                state.renderer.stroke_vertical_gradient(
                    &brr,
                    rim_c,
                    d2d_color(1.0, 1.0, 1.0, 0.08 * ease),
                    1.0,
                );

                let label = match btn {
                    NotchButton::Mute => {
                        if snap.muted {
                            "Muted"
                        } else {
                            "Mute"
                        }
                    }
                    NotchButton::Pause => {
                        if snap.paused {
                            "Resume"
                        } else {
                            "Pause"
                        }
                    }
                    NotchButton::Stop => "Stop",
                    NotchButton::Type => "Type",
                };
                let fg = match active_tint {
                    Some(t) => d2d_color(
                        (0.45 + t.r * 0.55).min(1.0),
                        (0.45 + t.g * 0.55).min(1.0),
                        (0.45 + t.b * 0.55).min(1.0),
                        0.98 * ease,
                    ),
                    None => d2d_color(0.93, 0.96, 1.0, if hovered { 1.0 } else { 0.88 } * ease),
                };
                let wide_lbl: Vec<u16> = label.encode_utf16().collect();
                let show_icon = r.width() >= 66;
                if show_icon {
                    let max_lbl_w = (bf.right - bf.left - 24.0).max(20.0);
                    let lbl_layout_opt = state
                        .renderer
                        .dwrite_factory
                        .CreateTextLayout(&wide_lbl, &state.renderer.btn_format, max_lbl_w, 18.0)
                        .ok();
                    let (lbl_w, lbl_h) = lbl_layout_opt
                        .as_ref()
                        .and_then(|l| {
                            let mut m = DWRITE_TEXT_METRICS::default();
                            l.GetMetrics(&mut m)
                                .ok()
                                .map(|()| (m.widthIncludingTrailingWhitespace, m.height))
                        })
                        .unwrap_or((30.0, 15.0));
                    let icon_w = 11.0f32;
                    let gap = 5.0f32;
                    let group_w = icon_w + gap + lbl_w;
                    let mid_x = (bf.left + bf.right) * 0.5;
                    let mid_y = (bf.top + bf.bottom) * 0.5;
                    let icon_cx = mid_x - group_w * 0.5 + icon_w * 0.5;
                    let text_x = icon_cx + icon_w * 0.5 + gap;
                    draw_button_icon(
                        &state.renderer,
                        *btn,
                        icon_cx,
                        mid_y,
                        fg,
                        snap.muted,
                        snap.paused,
                    );
                    if let Some(lbl_layout) = lbl_layout_opt {
                        state.renderer.brushes.solid.SetColor(&fg);
                        let org = d2d_vec(text_x, mid_y - lbl_h * 0.5 - 0.5).into();
                        state.renderer.dc_target.DrawTextLayout(
                            org.point,
                            &lbl_layout,
                            &state.renderer.brushes.solid,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }
                } else {
                    let _ = state
                        .renderer
                        .btn_format
                        .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    if let Ok(lbl_layout) = state.renderer.dwrite_factory.CreateTextLayout(
                        &wide_lbl,
                        &state.renderer.btn_format,
                        (bf.right - bf.left - 6.0).max(16.0),
                        18.0,
                    ) {
                        let mut m = DWRITE_TEXT_METRICS::default();
                        let lbl_h = lbl_layout
                            .GetMetrics(&mut m)
                            .ok()
                            .map_or(15.0, |()| m.height);
                        let mid_y = (bf.top + bf.bottom) * 0.5;
                        state.renderer.brushes.solid.SetColor(&fg);
                        let org = d2d_vec(bf.left + 3.0, mid_y - lbl_h * 0.5 - 0.5).into();
                        state.renderer.dc_target.DrawTextLayout(
                            org.point,
                            &lbl_layout,
                            &state.renderer.brushes.solid,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }
                    let _ = state
                        .renderer
                        .btn_format
                        .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                }
            }

            if state.renderer.dc_target.EndDraw(None, None).is_err() {
                return;
            }
        }

        let wnd_pos = POINT {
            x: state.win_x,
            y: state.win_y + slide_y.round() as i32,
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
            crate::window::exclude_window_from_capture(hwnd);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caret_timer_stops_when_typing_input_loses_focus() {
        assert_eq!(
            compute_timer_interval(true, false, Some(NotchStatus::Paused), true, true),
            TIMER_CARET_MS
        );
        assert_eq!(
            compute_timer_interval(true, false, Some(NotchStatus::Paused), true, false),
            0
        );
        assert_eq!(
            compute_timer_interval(true, false, Some(NotchStatus::Listening), true, false),
            TIMER_IDLE_MS
        );
    }
}
