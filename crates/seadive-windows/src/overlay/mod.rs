//! Pure-Win32 + 100% CPU-only (`Direct2D` software + `DirectWrite` + `resvg`/`tiny-skia`)
//! sparse multi-surface click-through overlay engine.
//!
//! Architecture invariants:
//! - Zero GPU/D3D/DirectComposition dependency (runs on any PC, VM, RDP, HDR, or headless adapter).
//! - Sparse bounded pool of reusable click-through layered HWNDs (`<= 12` clusters + per-monitor
//!   spotlight + dedicated card + permanently-masked controls strip with `"AI Overlay"` badge).
//! - Selective capture affinity:
//!   * Controls strip (`Turn Off` / `Yes` / `No` / provenance badge) and sensitive Y/N or question
//!     dialogs are **permanently** `WDA_EXCLUDEFROMCAPTURE`.
//!   * Annotation/drawing/spotlight surfaces default to `WDA_EXCLUDEFROMCAPTURE` during clean
//!     observation, and unmask (`WDA_NONE` + `DwmFlush`) **only** when explicitly toggled for
//!     overlay placement verification via [`OverlayHandle::set_capture_visible`].

mod path;
mod scene;
mod svg;

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use seadive_core::{
    AnnotationColor, AnnotationMode, AnnotationShape, ArrowHeadStyle, DesktopError,
    MAX_SPOTLIGHT_OPACITY_BPS, OverlayAnchor, OverlayAnimation, Rect, ScreenAnnotation,
    ScreenPoint, SpotlightShape, VirtualScreenBounds, WindowId, parse_hex_color,
};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_ROUND,
    D2D1_COMBINE_MODE_EXCLUDE, D2D1_DASH_STYLE_DASH, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_LINE_JOIN_ROUND,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1CreateFactory, ID2D1DCRenderTarget,
    ID2D1Factory, ID2D1SolidColorBrush, ID2D1StrokeStyle,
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
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, TME_LEAVE,
    TRACKMOUSEEVENT, TrackMouseEvent, UnregisterHotKey, VK_LBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetCursorPos, GetMessageW, GetWindowLongPtrW, GetWindowRect, HWND_TOPMOST, IDC_ARROW, IDC_HAND,
    IsIconic, IsWindow, IsWindowVisible, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage,
    RegisterClassExW, SPI_GETWORKAREA, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SendMessageW, SetCursor, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    SystemParametersInfoW, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_APP, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_HOTKEY, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::dpi::{enumerate_monitors, virtual_screen_bounds};
use crate::window::{
    exclude_window_from_capture, flush_dwm_frame, primary_monitor_rect, set_window_capture_excluded,
};

use self::path::{
    PathCmd, catmull_rom_to_cubics, parse_svg_path_d, path_bounds, sample_arc_points,
};
use self::scene::{
    CLUSTER_MERGE_GAP_PX, MAX_SURFACE_WINDOWS, SceneItem, SceneStore, cluster_item_rects,
};
pub use self::scene::{OverlayRenderReport, OverlaySceneCommand};
use self::svg::SvgBitmapCache;

const WM_APP_UPDATE_CUE: u32 = WM_APP + 1;
const WM_APP_CLEAR: u32 = WM_APP + 2;
const WM_APP_SET_CAPTURE_VISIBLE: u32 = WM_APP + 3;
const WM_APP_APPLY_SCENE: u32 = WM_APP + 4;
const WM_APP_ANCHOR_EVENT: u32 = WM_APP + 5;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

const HOTKEY_DISMISS_ID: i32 = 1;
const HOTKEY_APPROVE_ID: i32 = 2;
const HOTKEY_DENY_ID: i32 = 3;

const TIMER_TYPEWRITER_ID: usize = 1;
const TIMER_TYPEWRITER_MS: u32 = 24;
const TIMER_ANIM_ID: usize = 2;
const TIMER_ANIM_MS: u32 = 33;
const TIMER_TTL_ID: usize = 3;
const TIMER_ANCHOR_ID: usize = 4;
const TIMER_ANCHOR_DEBOUNCE_MS: u32 = 16;

const CHARS_PER_TICK: usize = 2;
const CARD_MAX_WIDTH: f32 = 360.0;
const CARD_MIN_WIDTH: f32 = 190.0;
const ACTION_BAR_H: f32 = 38.0;
const FREEFORM_DISMISS_W: i32 = 320;
const FREEFORM_DISMISS_H: i32 = 40;
const MAX_SPOTLIGHT_WINDOWS: usize = 4;
const FADE_IN_MS: f32 = 220.0;
const DRAW_IN_MS: f32 = 380.0;
const PULSE_DURATION_MS: f32 = 2_400.0;

const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const EVENT_OBJECT_DESTROY: u32 = 0x8001;
const EVENT_OBJECT_SHOW: u32 = 0x8002;
const EVENT_OBJECT_HIDE: u32 = 0x8003;
const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;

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

/// Computes a bottom-right corner callout rect inside `work_area` (above the taskbar),
/// keeping freeform drawing/annotation scenes unobstructed.
#[must_use]
pub fn compute_bottom_right_callout_rect(work_area: Rect, content_w: i32, content_h: i32) -> Rect {
    let margin = 16i32;
    let max_w = (work_area.width() - margin * 2).max(120);
    let max_h = (work_area.height() - margin * 2).max(48);
    let w = content_w.clamp(120, max_w);
    let h = content_h.clamp(48, max_h);
    let right = work_area.right - margin;
    let bottom = work_area.bottom - margin;
    let left = (right - w).max(work_area.left + margin);
    let top = (bottom - h).max(work_area.top + margin);
    Rect {
        left,
        top,
        right: left + w,
        bottom: top + h,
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

#[derive(Default)]
struct SharedOverlaySlot {
    cue: Option<OverlayCue>,
    scene_cmd: Option<OverlaySceneCommand>,
    last_report: OverlayRenderReport,
    card_hwnd_raw: isize,
    ctrl_hwnd_raw: isize,
    surface_hwnds_raw: Vec<isize>,
    spotlight_hwnds_raw: Vec<isize>,
    card_sensitive: bool,
    capture_visible: bool,
}

/// Thread-safe handle driving Seadive's CPU-only sparse multi-surface click-through overlay engine.
pub struct OverlayHandle {
    hwnd_raw: isize,
    alive: Arc<AtomicBool>,
    shared: Arc<Mutex<SharedOverlaySlot>>,
    worker: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for OverlayHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OverlayHandle")
            .field("hwnd_raw", &self.hwnd_raw)
            .finish_non_exhaustive()
    }
}

impl OverlayHandle {
    /// Spawns the `seadive-overlay` Win32 message-loop thread (hidden until first cue/scene).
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
        let shared = Arc::new(Mutex::new(SharedOverlaySlot::default()));
        let worker_shared = Arc::clone(&shared);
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
            .spawn(move || run_overlay_thread(worker_alive, worker_shared, action_cb, init_tx))
            .map_err(|err| DesktopError::PlatformError {
                operation: "OverlayHandle::spawn",
                detail: err.to_string(),
            })?;

        match init_rx.recv() {
            Ok(Ok(hwnd_raw)) => Ok(Self {
                hwnd_raw,
                alive,
                shared,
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
        if let Ok(mut guard) = self.shared.lock() {
            guard.cue = Some(cue);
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

    /// Applies an incremental or full scene graph command (primitives, paths, cards, SVGs, spotlight, anchor)
    /// and returns local CPU pixel/bounds verification synchronously.
    pub fn apply_scene(
        &self,
        cmd: OverlaySceneCommand,
        card_cue: Option<OverlayCue>,
    ) -> Result<OverlayRenderReport, DesktopError> {
        if let Ok(mut guard) = self.shared.lock() {
            let replaces_default = cmd.mode == AnnotationMode::Replace
                && (cmd.layer.trim().is_empty() || cmd.layer.trim() == "default");
            guard.scene_cmd = Some(cmd);
            match card_cue {
                Some(c) => guard.cue = Some(c),
                None if replaces_default
                    && !guard
                        .cue
                        .as_ref()
                        .is_some_and(|c| c.actions == OverlayActions::ConfirmYesNo) =>
                {
                    guard.cue = None;
                }
                None => {}
            }
        }
        if !self.alive.load(Ordering::Acquire) {
            return Ok(OverlayRenderReport::default());
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        // SAFETY: Synchronous dispatch to our own live overlay message loop so render report is ready.
        unsafe {
            let _ = SendMessageW(hwnd, WM_APP_APPLY_SCENE, Some(WPARAM(0)), Some(LPARAM(0)));
        }
        Ok(self.last_render_report())
    }

    /// Hides all layers, spotlight, card, controls, hooks, and timers immediately (`0%` idle CPU).
    pub fn clear(&self) -> Result<(), DesktopError> {
        if let Ok(mut guard) = self.shared.lock() {
            guard.cue = None;
            guard.scene_cmd = None;
            guard.last_report = OverlayRenderReport::default();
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

    /// Temporarily unmasks (`visible = true` → `WDA_NONE` + `DwmFlush`) or re-masks
    /// (`visible = false` → `WDA_EXCLUDEFROMCAPTURE`) **annotation/drawing/spotlight surfaces only**.
    /// Controls strip (`Turn Off` / `Yes` / `No` / provenance badge) and sensitive Y/N or question
    /// dialogs ALWAYS remain `WDA_EXCLUDEFROMCAPTURE`.
    pub fn set_capture_visible(&self, visible: bool) -> Result<(), DesktopError> {
        if !self.alive.load(Ordering::Acquire) {
            return Ok(());
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        // SAFETY: Synchronous affinity toggle on our live overlay thread, followed by DWM frame fence.
        unsafe {
            let _ = SendMessageW(
                hwnd,
                WM_APP_SET_CAPTURE_VISIBLE,
                Some(WPARAM(usize::from(visible))),
                Some(LPARAM(0)),
            );
        }
        flush_dwm_frame();
        Ok(())
    }

    /// Returns the tight bounding rect across active drawn annotation surfaces (excluding spotlight/buttons).
    #[must_use]
    pub fn verification_bounds(&self) -> Option<Rect> {
        self.shared.lock().ok().and_then(|g| g.last_report.bounds)
    }

    /// Returns the latest local CPU render verification summary.
    #[must_use]
    pub fn last_render_report(&self) -> OverlayRenderReport {
        self.shared
            .lock()
            .ok()
            .map(|g| g.last_report.clone())
            .unwrap_or_default()
    }

    /// Returns raw window handles for diagnostics and display-affinity integration tests:
    /// `(card_hwnd, ctrl_hwnd, drawing_surface_hwnds, spotlight_hwnds, card_is_sensitive)`.
    #[must_use]
    pub fn diagnostic_hwnds(&self) -> (isize, isize, Vec<isize>, Vec<isize>, bool) {
        self.shared
            .lock()
            .map(|g| {
                (
                    g.card_hwnd_raw,
                    g.ctrl_hwnd_raw,
                    g.surface_hwnds_raw.clone(),
                    g.spotlight_hwnds_raw.clone(),
                    g.card_sensitive,
                )
            })
            .unwrap_or((0, 0, Vec::new(), Vec::new(), false))
    }
}

impl Drop for OverlayHandle {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.cue = None;
            guard.scene_cmd = None;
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
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl CachedDib {
    fn create(dw: i32, dh: i32) -> Option<Self> {
        if dw <= 0 || dh <= 0 {
            return None;
        }
        // SAFETY: Allocates a top-down 32bpp BGRA DIB section selected into a compatible memory DC.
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
            if bits.is_null() {
                let _ = DeleteObject(hbmp.into());
                let _ = DeleteDC(hdc);
                return None;
            }
            let prev_bmp = SelectObject(hdc, hbmp.into());
            Some(Self {
                hdc,
                hbmp,
                prev_bmp,
                bits: bits.cast::<u8>(),
                width: dw,
                height: dh,
            })
        }
    }

    fn count_visible_pixels(&self) -> u64 {
        let total_px = (self.width.max(0) as usize).saturating_mul(self.height.max(0) as usize);
        if total_px == 0 {
            return 0;
        }
        let byte_len = total_px.saturating_mul(4);
        // SAFETY: `self.bits` owns `width * height * 4` readable BGRA bytes until drop.
        let buf = unsafe { std::slice::from_raw_parts(self.bits, byte_len) };
        let stride_px = if total_px > 1_000_000 { 4 } else { 1 };
        let mut count = 0u64;
        let mut idx = 0usize;
        while idx < total_px {
            if buf[idx * 4 + 3] > 8 {
                count += 1;
            }
            idx += stride_px;
        }
        count.saturating_mul(stride_px as u64)
    }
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

struct LayeredSurface {
    hwnd: HWND,
    shown: bool,
    dib: Option<CachedDib>,
    rt: Option<ID2D1DCRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    brush_aux: Option<ID2D1SolidColorBrush>,
    brush_glow: Option<ID2D1SolidColorBrush>,
    last_rect: Option<Rect>,
}

impl LayeredSurface {
    fn new(hwnd: HWND, d2d: &ID2D1Factory) -> Self {
        let rt = create_software_rt(d2d).ok();
        let brush = rt
            .as_ref()
            .and_then(|r| make_brush(r, d2d_color(1.0, 1.0, 1.0, 1.0)).ok());
        let brush_aux = rt
            .as_ref()
            .and_then(|r| make_brush(r, d2d_color(0.06, 0.09, 0.16, 0.94)).ok());
        let brush_glow = rt
            .as_ref()
            .and_then(|r| make_brush(r, d2d_color(0.22, 0.74, 0.97, 0.25)).ok());
        Self {
            hwnd,
            shown: false,
            dib: None,
            rt,
            brush,
            brush_aux,
            brush_glow,
            last_rect: None,
        }
    }

    fn ensure_dib(&mut self, dw: i32, dh: i32) -> Option<HDC> {
        if let Some(existing) = &self.dib
            && existing.width == dw
            && existing.height == dh
        {
            return Some(existing.hdc);
        }
        self.dib = CachedDib::create(dw, dh);
        self.dib.as_ref().map(|d| d.hdc)
    }

    fn hide(&mut self) {
        self.shown = false;
        self.dib = None;
        self.last_rect = None;
        if !self.hwnd.0.is_null() {
            // SAFETY: Hides owned layered surface cleanly.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    fn present(&mut self, screen_x: i32, screen_y: i32, w: i32, h: i32, capture_visible: bool) {
        let Some(dib) = self.dib.as_ref() else {
            return;
        };
        let wnd_pos = POINT {
            x: screen_x,
            y: screen_y,
        };
        let wnd_size = SIZE { cx: w, cy: h };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: Standard UpdateLayeredWindow commit on our owned CPU DIB section.
        unsafe {
            set_window_capture_excluded(self.hwnd, !capture_visible);
            let _ = UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&wnd_pos),
                Some(&wnd_size),
                Some(dib.hdc),
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            if !self.shown {
                self.shown = true;
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        self.last_rect = Some(Rect {
            left: screen_x,
            top: screen_y,
            right: screen_x.saturating_add(w),
            bottom: screen_y.saturating_add(h),
        });
    }
}

fn create_software_rt(d2d: &ID2D1Factory) -> Result<ID2D1DCRenderTarget, DesktopError> {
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
    // SAFETY: Creates a pure-CPU software Direct2D DC render target on the overlay thread.
    unsafe { d2d.CreateDCRenderTarget(&rt_props) }.map_err(|e| DesktopError::PlatformError {
        operation: "ID2D1Factory::CreateDCRenderTarget",
        detail: e.to_string(),
    })
}

fn make_brush(
    dc_target: &ID2D1DCRenderTarget,
    color: D2D1_COLOR_F,
) -> Result<ID2D1SolidColorBrush, DesktopError> {
    // SAFETY: Caller initializes brushes on a valid `ID2D1DCRenderTarget`.
    unsafe { dc_target.CreateSolidColorBrush(&color, None) }.map_err(|e| {
        DesktopError::PlatformError {
            operation: "CreateSolidColorBrush",
            detail: e.to_string(),
        }
    })
}

struct SharedFactories {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    dashed_stroke: Option<ID2D1StrokeStyle>,
    round_stroke: Option<ID2D1StrokeStyle>,
    title_format: IDWriteTextFormat,
    body_format: IDWriteTextFormat,
    hint_format: IDWriteTextFormat,
    badge_format: IDWriteTextFormat,
    ctrl_large_format: IDWriteTextFormat,
    svg_cache: SvgBitmapCache,
}

impl SharedFactories {
    fn create() -> Result<Self, DesktopError> {
        // SAFETY: Single-threaded CPU Direct2D & shared DirectWrite initialization on overlay thread.
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                .map_err(|e| DesktopError::PlatformError {
                    operation: "D2D1CreateFactory",
                    detail: e.to_string(),
                })?;
            let dwrite: IDWriteFactory =
                DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).map_err(|e| {
                    DesktopError::PlatformError {
                        operation: "DWriteCreateFactory",
                        detail: e.to_string(),
                    }
                })?;

            let round_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                ..Default::default()
            };
            let round_stroke = d2d.CreateStrokeStyle(&round_props, None).ok();

            let dashed_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                dashStyle: D2D1_DASH_STYLE_DASH,
                ..Default::default()
            };
            let dashed_stroke = d2d.CreateStrokeStyle(&dashed_props, None).ok();

            let make_fmt = |size: f32, weight, wrap: bool, center: bool| {
                let fmt = dwrite
                    .CreateTextFormat(
                        w!("Segoe UI"),
                        None,
                        weight,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size,
                        w!("en-US"),
                    )
                    .map_err(|e| DesktopError::PlatformError {
                        operation: "CreateTextFormat",
                        detail: e.to_string(),
                    })?;
                if wrap {
                    let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
                }
                if center {
                    let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                }
                Ok::<IDWriteTextFormat, DesktopError>(fmt)
            };

            let title_format = make_fmt(13.0, DWRITE_FONT_WEIGHT_BOLD, false, false)?;
            let body_format = make_fmt(15.0, DWRITE_FONT_WEIGHT_NORMAL, true, false)?;
            let hint_format = make_fmt(12.0, DWRITE_FONT_WEIGHT_NORMAL, false, false)?;
            let badge_format = make_fmt(13.0, DWRITE_FONT_WEIGHT_BOLD, false, true)?;
            let ctrl_large_format = make_fmt(15.0, DWRITE_FONT_WEIGHT_BOLD, false, true)?;
            Ok(Self {
                d2d,
                dwrite,
                dashed_stroke,
                round_stroke,
                title_format,
                body_format,
                hint_format,
                badge_format,
                ctrl_large_format,
                svg_cache: SvgBitmapCache::default(),
            })
        }
    }

    fn text_format_for(&self, font_size: f32, bold: bool) -> Option<IDWriteTextFormat> {
        let weight = if bold {
            DWRITE_FONT_WEIGHT_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };
        // SAFETY: Valid DirectWrite factory owned by overlay thread.
        unsafe {
            self.dwrite
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    font_size.clamp(9.0, 96.0),
                    w!("en-US"),
                )
                .ok()
        }
    }
}

thread_local! {
    static ANCHOR_HOOK_HWND: RefCell<isize> = const { RefCell::new(0) };
}

unsafe extern "system" fn anchor_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != 0 || id_child != 0 {
        return;
    }
    if matches!(
        event,
        EVENT_OBJECT_LOCATIONCHANGE
            | EVENT_OBJECT_HIDE
            | EVENT_OBJECT_SHOW
            | EVENT_OBJECT_DESTROY
            | EVENT_SYSTEM_MINIMIZESTART
            | EVENT_SYSTEM_MINIMIZEEND
    ) {
        ANCHOR_HOOK_HWND.with(|slot| {
            let coord_raw = *slot.borrow();
            if coord_raw != 0 {
                // SAFETY: Coalesces anchor updates onto our coordinator HWND asynchronously.
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(coord_raw as *mut c_void)),
                        WM_APP_ANCHOR_EVENT,
                        WPARAM(event as usize),
                        LPARAM(hwnd.0 as isize),
                    );
                }
            }
        });
    }
}

struct WindowState {
    alive: Arc<AtomicBool>,
    ncdestroy_freed: Arc<AtomicBool>,
    shared: Arc<Mutex<SharedOverlaySlot>>,
    on_action: Arc<dyn Fn(OverlayAction) + Send + Sync>,
    hinstance: windows::Win32::Foundation::HMODULE,
    coord_hwnd: HWND,
    ctrl_hwnd: HWND,
    ctrl_shown: bool,
    ctrl_buttons: Vec<(Rect, OverlayAction, &'static str)>,
    ctrl_provenance: Option<&'static str>,
    ctrl_hover: Option<usize>,
    ctrl_pressed: Option<usize>,
    ctrl_tracking_leave: bool,
    ctrl_dib: Option<CachedDib>,
    ctrl_renderer: Option<ID2D1DCRenderTarget>,
    ctrl_brush: Option<ID2D1SolidColorBrush>,
    card_surface: LayeredSurface,
    card_sensitive: bool,
    dock_bottom_right: bool,
    surface_pool: Vec<LayeredSurface>,
    spotlight_pool: Vec<LayeredSurface>,
    active_cue: Option<OverlayCue>,
    typewriter: Option<TypewriterReveal>,
    scene: SceneStore,
    capture_visible: bool,
    registered_actions: OverlayActions,
    anchor_hooks: Vec<HWINEVENTHOOK>,
    anchor_dirty: bool,
    factories: SharedFactories,
}

impl WindowState {
    fn sync_diagnostic_hwnds(&self) {
        if let Ok(mut g) = self.shared.lock() {
            g.card_hwnd_raw = self.card_surface.hwnd.0 as isize;
            g.ctrl_hwnd_raw = self.ctrl_hwnd.0 as isize;
            g.surface_hwnds_raw = self
                .surface_pool
                .iter()
                .map(|s| s.hwnd.0 as isize)
                .collect();
            g.spotlight_hwnds_raw = self
                .spotlight_pool
                .iter()
                .map(|s| s.hwnd.0 as isize)
                .collect();
            g.card_sensitive = self.card_sensitive;
            g.capture_visible = self.capture_visible;
        }
    }

    fn ensure_surface_hwnd(&mut self, index: usize) -> bool {
        while self.surface_pool.len() <= index && self.surface_pool.len() < MAX_SURFACE_WINDOWS {
            let Some(hwnd) = create_click_through_hwnd(self.hinstance, w!("SeadiveOverlaySurface"))
            else {
                return false;
            };
            set_window_capture_excluded(hwnd, !self.capture_visible);
            self.surface_pool
                .push(LayeredSurface::new(hwnd, &self.factories.d2d));
        }
        index < self.surface_pool.len()
    }

    fn ensure_spotlight_hwnd(&mut self, index: usize) -> bool {
        while self.spotlight_pool.len() <= index
            && self.spotlight_pool.len() < MAX_SPOTLIGHT_WINDOWS
        {
            let Some(hwnd) =
                create_click_through_hwnd(self.hinstance, w!("SeadiveOverlaySpotlight"))
            else {
                return false;
            };
            set_window_capture_excluded(hwnd, !self.capture_visible);
            self.spotlight_pool
                .push(LayeredSurface::new(hwnd, &self.factories.d2d));
        }
        index < self.spotlight_pool.len()
    }

    fn unhook_anchors(&mut self) {
        for h in self.anchor_hooks.drain(..) {
            // SAFETY: Unhooks hooks installed on this thread.
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }

    fn sync_anchor_hooks(&mut self) {
        let need_hooks = !self.scene.anchored_windows().is_empty();
        if need_hooks && self.anchor_hooks.is_empty() {
            ANCHOR_HOOK_HWND.with(|slot| {
                *slot.borrow_mut() = self.coord_hwnd.0 as isize;
            });
            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            // SAFETY: Thread-local out-of-context WinEvent hooks unhooked on empty scene or `WM_DESTROY`.
            unsafe {
                let h1 = SetWinEventHook(
                    EVENT_SYSTEM_MINIMIZESTART,
                    EVENT_SYSTEM_MINIMIZEEND,
                    None,
                    Some(anchor_event_proc),
                    0,
                    0,
                    flags,
                );
                let h2 = SetWinEventHook(
                    EVENT_OBJECT_DESTROY,
                    EVENT_OBJECT_LOCATIONCHANGE,
                    None,
                    Some(anchor_event_proc),
                    0,
                    0,
                    flags,
                );
                if !h1.0.is_null() {
                    self.anchor_hooks.push(h1);
                }
                if !h2.0.is_null() {
                    self.anchor_hooks.push(h2);
                }
            }
        } else if !need_hooks && !self.anchor_hooks.is_empty() {
            self.unhook_anchors();
        }
    }

    fn apply_capture_affinity(&self) {
        // Controls strip (buttons + provenance badge) is ALWAYS excluded from capture.
        if !self.ctrl_hwnd.0.is_null() {
            exclude_window_from_capture(self.ctrl_hwnd);
        }
        // Confirmation (Y/N) and sensitive question cards are ALWAYS excluded from capture.
        let card_excluded = self.card_sensitive || !self.capture_visible;
        if !self.card_surface.hwnd.0.is_null() {
            set_window_capture_excluded(self.card_surface.hwnd, card_excluded);
        }
        for s in &self.surface_pool {
            set_window_capture_excluded(s.hwnd, !self.capture_visible);
        }
        for s in &self.spotlight_pool {
            set_window_capture_excluded(s.hwnd, !self.capture_visible);
        }
    }

    fn hide_all_surfaces(&mut self) {
        for s in &mut self.surface_pool {
            s.hide();
        }
        for s in &mut self.spotlight_pool {
            s.hide();
        }
    }

    fn destroy_all_child_hwnds(&mut self) {
        self.unhook_anchors();
        ANCHOR_HOOK_HWND.with(|slot| {
            *slot.borrow_mut() = 0;
        });
        // SAFETY: Destroys all owned overlay HWNDs on the creating thread.
        unsafe {
            if !self.ctrl_hwnd.0.is_null() {
                let _ = DestroyWindow(self.ctrl_hwnd);
                self.ctrl_hwnd = HWND::default();
            }
            if !self.card_surface.hwnd.0.is_null() {
                let _ = DestroyWindow(self.card_surface.hwnd);
                self.card_surface.hwnd = HWND::default();
            }
            for s in self.surface_pool.drain(..) {
                if !s.hwnd.0.is_null() {
                    let _ = DestroyWindow(s.hwnd);
                }
            }
            for s in self.spotlight_pool.drain(..) {
                if !s.hwnd.0.is_null() {
                    let _ = DestroyWindow(s.hwnd);
                }
            }
        }
    }
}

fn create_click_through_hwnd(
    hinstance: windows::Win32::Foundation::HMODULE,
    title: PCWSTR,
) -> Option<HWND> {
    let class_name = w!("SeadiveOverlaySurfaceClass");
    // SAFETY: Creates a click-through, topmost, non-activating popup HWND on the overlay thread.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class_name,
            title,
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    }
    .ok()?;
    exclude_window_from_capture(hwnd);
    Some(hwnd)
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

const fn annotation_base_color(color: AnnotationColor) -> D2D1_COLOR_F {
    match color {
        AnnotationColor::Cyan => d2d_color(0.22, 0.74, 0.97, 1.0),
        AnnotationColor::Amber => d2d_color(0.98, 0.75, 0.14, 1.0),
        AnnotationColor::Green => d2d_color(0.20, 0.83, 0.60, 1.0),
        AnnotationColor::Red => d2d_color(0.98, 0.44, 0.52, 1.0),
    }
}

fn resolve_stroke_color(ann: &ScreenAnnotation, alpha_mul: f32) -> D2D1_COLOR_F {
    let mut c = ann
        .stroke_hex
        .as_deref()
        .and_then(parse_hex_color)
        .map_or_else(
            || annotation_base_color(ann.color),
            |[r, g, b, a]| {
                d2d_color(
                    f32::from(r) / 255.0,
                    f32::from(g) / 255.0,
                    f32::from(b) / 255.0,
                    f32::from(a) / 255.0,
                )
            },
        );
    let item_op = ann.opacity_pct.map_or(1.0, |p| f32::from(p) / 100.0);
    c.a = (c.a * item_op * alpha_mul).clamp(0.0, 1.0);
    c
}

fn resolve_fill_color(ann: &ScreenAnnotation, alpha_mul: f32) -> Option<D2D1_COLOR_F> {
    if let Some([r, g, b, a]) = ann.fill_hex.as_deref().and_then(parse_hex_color) {
        let item_op = ann.opacity_pct.map_or(1.0, |p| f32::from(p) / 100.0);
        return Some(d2d_color(
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            (f32::from(a) / 255.0 * item_op * alpha_mul).clamp(0.0, 1.0),
        ));
    }
    if ann.filled {
        let mut c = resolve_stroke_color(ann, alpha_mul);
        c.a *= 0.24;
        return Some(c);
    }
    None
}

macro_rules! pt2f {
    ($x:expr, $y:expr) => {{
        let mut _e = D2D1_ELLIPSE::default();
        _e.point.x = $x;
        _e.point.y = $y;
        _e.point
    }};
}

fn ellipse_at(cx: f32, cy: f32, rx: f32, ry: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE {
        point: pt2f!(cx, cy),
        radiusX: rx,
        radiusY: ry,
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

fn cue_to_annotations(cue: &OverlayCue) -> Vec<ScreenAnnotation> {
    let color_for = |intent: OverlayIntent| match intent {
        OverlayIntent::GuideInstruction => AnnotationColor::Cyan,
        OverlayIntent::UserQuestion => AnnotationColor::Amber,
        OverlayIntent::Completed => AnnotationColor::Green,
        OverlayIntent::Warning => AnnotationColor::Red,
    };
    let mut out = Vec::new();
    for t in &cue.targets {
        let shape = match t.shape {
            HighlightShape::RoundedBox => AnnotationShape::Box,
            HighlightShape::Circle => AnnotationShape::Circle,
            HighlightShape::Text => AnnotationShape::Text,
        };
        out.push(ScreenAnnotation {
            shape,
            color: color_for(t.intent),
            rect: Some(t.rect),
            step: t.step_number,
            label: t.label.clone(),
            ..Default::default()
        });
    }
    for a in &cue.arrows {
        out.push(ScreenAnnotation {
            shape: AnnotationShape::Arrow,
            color: color_for(a.intent),
            from: Some(a.from),
            to: Some(a.to),
            label: a.label.clone(),
            ..Default::default()
        });
    }
    out
}

fn query_anchor_delta(anchor: OverlayAnchor, origin_rect: Option<Rect>) -> Option<(i32, i32)> {
    match anchor {
        OverlayAnchor::Screen => Some((0, 0)),
        OverlayAnchor::Window { window } => {
            if window.0 == 0 {
                return None;
            }
            let hwnd = HWND(window.0 as *mut c_void);
            // SAFETY: Read-only Win32 window state checks.
            unsafe {
                if !IsWindow(Some(hwnd)).as_bool()
                    || !IsWindowVisible(hwnd).as_bool()
                    || IsIconic(hwnd).as_bool()
                {
                    return None;
                }
                let mut wr = RECT::default();
                if GetWindowRect(hwnd, &mut wr).is_err() {
                    return None;
                }
                let Some(orig) = origin_rect else {
                    return Some((0, 0));
                };
                Some((wr.left - orig.left, wr.top - orig.top))
            }
        }
    }
}

fn shift_rect(r: Rect, dx: i32, dy: i32) -> Rect {
    Rect {
        left: r.left.saturating_add(dx),
        top: r.top.saturating_add(dy),
        right: r.right.saturating_add(dx),
        bottom: r.bottom.saturating_add(dy),
    }
}

fn shift_pt(p: ScreenPoint, dx: i32, dy: i32) -> ScreenPoint {
    ScreenPoint {
        x: p.x.saturating_add(dx),
        y: p.y.saturating_add(dy),
    }
}

fn annotation_screen_bounds(ann: &ScreenAnnotation, dx: i32, dy: i32) -> Option<Rect> {
    let sw = ann.stroke_width_tenths.map_or(3.0, |t| f32::from(t) / 10.0);
    let pad = (sw * 2.0 + 14.0).ceil() as i32;
    let expand = |mut r: Rect, extra_top: i32| -> Rect {
        r.left = r.left.saturating_sub(pad);
        r.top = r.top.saturating_sub(pad + extra_top);
        r.right = r.right.saturating_add(pad);
        r.bottom = r.bottom.saturating_add(pad);
        r
    };
    let label_pad = if ann.label.as_deref().is_some_and(|l| !l.trim().is_empty()) {
        32
    } else {
        0
    };
    match ann.shape {
        AnnotationShape::Box => ann
            .resolved_rect()
            .map(|r| expand(shift_rect(r, dx, dy), label_pad)),
        AnnotationShape::Circle | AnnotationShape::Ellipse => {
            let r = shift_rect(ann.resolved_rect()?, dx, dy);
            let (rx, ry) = if matches!(ann.shape, AnnotationShape::Circle) {
                circle_radii(r)
            } else {
                (r.width() as f32 * 0.5 + 4.0, r.height() as f32 * 0.5 + 4.0)
            };
            let cx = r.left + r.width() / 2;
            let cy = r.top + r.height() / 2;
            Some(expand(
                Rect {
                    left: cx.saturating_sub(rx.ceil() as i32),
                    top: cy.saturating_sub(ry.ceil() as i32),
                    right: cx.saturating_add(rx.ceil() as i32),
                    bottom: cy.saturating_add(ry.ceil() as i32),
                },
                label_pad,
            ))
        }
        AnnotationShape::Arrow | AnnotationShape::Line => {
            let (a, b) = (shift_pt(ann.from?, dx, dy), shift_pt(ann.to?, dx, dy));
            let base = Rect {
                left: a.x.min(b.x),
                top: a.y.min(b.y),
                right: a.x.max(b.x).max(a.x.min(b.x) + 1),
                bottom: a.y.max(b.y).max(a.y.min(b.y) + 1),
            };
            let extra = if matches!(ann.arrow_head, Some(ArrowHeadStyle::Curved)) {
                38
            } else {
                0
            };
            Some(expand(base, label_pad + extra))
        }
        AnnotationShape::Polyline | AnnotationShape::Spline => {
            let pts = ann.points.as_ref()?;
            let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            for p in pts {
                let sp = shift_pt(*p, dx, dy);
                l = l.min(sp.x);
                t = t.min(sp.y);
                r = r.max(sp.x);
                b = b.max(sp.y);
            }
            if l > r || t > b {
                return None;
            }
            Some(expand(
                Rect {
                    left: l,
                    top: t,
                    right: r.max(l + 1),
                    bottom: b.max(t + 1),
                },
                label_pad,
            ))
        }
        AnnotationShape::Arc => {
            let c = shift_pt(ann.point?, dx, dy);
            let rx = ann.rx.or(ann.radius).unwrap_or(24);
            let ry = ann.ry.or(ann.radius).unwrap_or(24);
            Some(expand(
                Rect {
                    left: c.x.saturating_sub(rx),
                    top: c.y.saturating_sub(ry),
                    right: c.x.saturating_add(rx),
                    bottom: c.y.saturating_add(ry),
                },
                label_pad,
            ))
        }
        AnnotationShape::Bezier => {
            let (p0, c1, p1) = (
                shift_pt(ann.from?, dx, dy),
                shift_pt(ann.control?, dx, dy),
                shift_pt(ann.to?, dx, dy),
            );
            let (mut l, mut t, mut r, mut b) = (
                p0.x.min(c1.x).min(p1.x),
                p0.y.min(c1.y).min(p1.y),
                p0.x.max(c1.x).max(p1.x),
                p0.y.max(c1.y).max(p1.y),
            );
            if let Some(c2) = ann.control2 {
                let c2s = shift_pt(c2, dx, dy);
                l = l.min(c2s.x);
                t = t.min(c2s.y);
                r = r.max(c2s.x);
                b = b.max(c2s.y);
            }
            Some(expand(
                Rect {
                    left: l,
                    top: t,
                    right: r.max(l + 1),
                    bottom: b.max(t + 1),
                },
                label_pad,
            ))
        }
        AnnotationShape::Path => {
            let d = ann.d.as_deref()?;
            let cmds = parse_svg_path_d(d);
            let b = path_bounds(&cmds)?;
            let offset = ann.rect.map_or((0, 0), |r| (r.left, r.top));
            Some(expand(
                shift_rect(b, offset.0 + dx, offset.1 + dy),
                label_pad,
            ))
        }
        AnnotationShape::Text => {
            let r = shift_rect(ann.resolved_rect()?, dx, dy);
            let label = ann.label.as_deref()?.trim();
            let fs = f32::from(ann.font_size.unwrap_or(13));
            let est_w = (label.chars().count() as f32 * fs * 0.62 + 28.0).clamp(64.0, 420.0) as i32;
            let est_h = (fs * 1.6 + 16.0).ceil().clamp(28.0, 140.0) as i32;
            let cx = r.left + r.width() / 2;
            let cy = r.top + r.height() / 2;
            Some(Rect {
                left: cx.saturating_sub(est_w / 2 + 10),
                top: cy.saturating_sub(est_h / 2 + 8),
                right: cx.saturating_add(est_w / 2 + 10),
                bottom: cy.saturating_add(est_h / 2 + 8),
            })
        }
        AnnotationShape::Badge => {
            let r = shift_rect(ann.resolved_rect()?, dx, dy);
            let cx = r.left + r.width() / 2;
            let cy = r.top + r.height() / 2;
            let text_extra = ann
                .label
                .as_deref()
                .map_or(0, |l| (l.chars().count() as i32 * 8).clamp(0, 180));
            Some(expand(
                Rect {
                    left: cx.saturating_sub(18 + text_extra / 2),
                    top: cy.saturating_sub(18),
                    right: cx.saturating_add(18 + text_extra / 2),
                    bottom: cy.saturating_add(18),
                },
                0,
            ))
        }
        AnnotationShape::Card | AnnotationShape::Progress | AnnotationShape::Svg => {
            let r = shift_rect(ann.resolved_rect()?, dx, dy);
            Some(expand(r, 0))
        }
    }
}

fn anim_factors(item: &SceneItem, now: Instant) -> (f32, f32, bool) {
    let elapsed_ms = now.saturating_duration_since(item.created_at).as_secs_f32() * 1000.0;
    match item.annotation.animation {
        OverlayAnimation::None => (1.0, 1.0, false),
        OverlayAnimation::FadeIn => {
            let t = (elapsed_ms / FADE_IN_MS).clamp(0.0, 1.0);
            let eased = 1.0 - (1.0 - t) * (1.0 - t);
            (eased, 1.0, t < 1.0)
        }
        OverlayAnimation::DrawIn => {
            let t = (elapsed_ms / DRAW_IN_MS).clamp(0.0, 1.0);
            let eased = 1.0 - (1.0 - t) * (1.0 - t);
            (1.0, eased, t < 1.0)
        }
        OverlayAnimation::Pulse => {
            if elapsed_ms >= PULSE_DURATION_MS {
                return (1.0, 1.0, false);
            }
            let wave = (elapsed_ms / 600.0 * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            (0.65 + 0.35 * wave, 1.0, true)
        }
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

fn sync_overlay_hotkeys(hwnd: HWND, state: &mut WindowState, next: OverlayActions) {
    if state.registered_actions == next {
        return;
    }
    // SAFETY: Manages hotkeys registered on our own coordinator HWND.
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

fn hide_ctrl_window(state: &mut WindowState) {
    state.ctrl_shown = false;
    state.ctrl_buttons.clear();
    state.ctrl_provenance = None;
    state.ctrl_hover = None;
    state.ctrl_pressed = None;
    state.ctrl_tracking_leave = false;
    state.ctrl_dib = None;
    if !state.ctrl_hwnd.0.is_null() {
        // SAFETY: Hides sibling interactive buttons strip cleanly.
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
    if state.ctrl_hwnd.0.is_null()
        || (state.ctrl_buttons.is_empty() && state.ctrl_provenance.is_none())
        || bar_w <= 0
        || bar_h <= 0
    {
        hide_ctrl_window(state);
        return;
    }
    let reuse = state
        .ctrl_dib
        .as_ref()
        .is_some_and(|d| d.width == bar_w && d.height == bar_h);
    if !reuse {
        state.ctrl_dib = CachedDib::create(bar_w, bar_h);
    }
    let Some(hdc_mem) = state.ctrl_dib.as_ref().map(|d| d.hdc) else {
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
    // SAFETY: Draws interactive controls & anti-spoofing provenance pill on permanently-masked HWND.
    unsafe {
        if rt.BindDC(hdc_mem, &local_rc).is_ok() {
            rt.BeginDraw();
            rt.Clear(Some(&d2d_color(0.0, 0.0, 0.0, 0.0)));
            for (idx, (rect, action, label)) in state.ctrl_buttons.iter().enumerate() {
                let hovered = state.ctrl_hover == Some(idx);
                let pressed = state.ctrl_pressed == Some(idx);
                let accent = match action {
                    OverlayAction::Approve => d2d_color(0.20, 0.83, 0.60, 1.0),
                    OverlayAction::Deny => d2d_color(0.98, 0.44, 0.52, 1.0),
                    OverlayAction::Dismiss => d2d_color(0.22, 0.74, 0.97, 1.0),
                };
                let bg_alpha = if pressed {
                    0.96
                } else if hovered {
                    0.94
                } else {
                    0.90
                };
                let tint = if pressed {
                    0.34
                } else if hovered {
                    0.26
                } else {
                    0.16
                };
                let is_freeform_pill = state.ctrl_provenance.is_some();
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: rect.left as f32,
                        top: rect.top as f32,
                        right: rect.right as f32,
                        bottom: rect.bottom as f32,
                    },
                    radiusX: (rect.height() as f32 * 0.5).min(20.0),
                    radiusY: (rect.height() as f32 * 0.5).min(20.0),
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
                    if hovered { 0.95 } else { 0.75 },
                ));
                rt.DrawRoundedRectangle(&rr, brush, if is_freeform_pill { 1.8 } else { 1.4 }, None);

                let wide: Vec<u16> = label.encode_utf16().collect();
                let label_fmt = if is_freeform_pill {
                    &state.factories.ctrl_large_format
                } else {
                    &state.factories.badge_format
                };
                if let Ok(layout) = state.factories.dwrite.CreateTextLayout(
                    &wide,
                    label_fmt,
                    rect.width().max(24) as f32,
                    rect.height().max(18) as f32,
                ) {
                    let mut m = DWRITE_TEXT_METRICS::default();
                    let th = layout.GetMetrics(&mut m).ok().map_or(14.0, |()| m.height);
                    brush.SetColor(&d2d_color(0.97, 0.99, 1.0, 1.0));
                    rt.DrawTextLayout(
                        pt2f!(
                            rect.left as f32,
                            rect.top as f32 + (rect.height() as f32 - th) * 0.5 - 0.5
                        ),
                        &layout,
                        brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
            if rt.EndDraw(None, None).is_err() {
                return;
            }
        }
        // Always enforce `WDA_EXCLUDEFROMCAPTURE` on controls strip & provenance badge.
        exclude_window_from_capture(state.ctrl_hwnd);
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

#[allow(clippy::too_many_arguments)]
unsafe fn draw_pill_d2d(
    dwrite: &IDWriteFactory,
    fmt: &IDWriteTextFormat,
    rt: &ID2D1DCRenderTarget,
    brush_bg: &ID2D1SolidColorBrush,
    brush_fg: &ID2D1SolidColorBrush,
    text: &str,
    anchor: ScreenPoint,
    prefer_above: bool,
    accent: D2D1_COLOR_F,
    origin_x: i32,
    origin_y: i32,
) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    let wide: Vec<u16> = trimmed.encode_utf16().collect();
    // SAFETY: Caller guarantees active Direct2D BeginDraw and valid DirectWrite handles.
    unsafe {
        let Ok(layout) = dwrite.CreateTextLayout(&wide, fmt, 280.0, 80.0) else {
            return;
        };
        let mut metrics = DWRITE_TEXT_METRICS::default();
        if layout.GetMetrics(&mut metrics).is_err() {
            return;
        }
        let w = (metrics.widthIncludingTrailingWhitespace + 18.0).clamp(40.0, 296.0);
        let h = (metrics.height + 10.0).clamp(24.0, 90.0);
        let left = (anchor.x - origin_x) as f32 - w * 0.5;
        let top = if prefer_above {
            (anchor.y - origin_y) as f32 - h - 8.0
        } else {
            (anchor.y - origin_y) as f32 - h * 0.5
        };
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left,
                top,
                right: left + w,
                bottom: top + h,
            },
            radiusX: 7.0,
            radiusY: 7.0,
        };
        brush_bg.SetColor(&d2d_color(0.06, 0.09, 0.16, 0.94 * accent.a.max(0.05)));
        rt.FillRoundedRectangle(&rr, brush_bg);
        brush_bg.SetColor(&accent);
        rt.DrawRoundedRectangle(&rr, brush_bg, 1.5, None);
        brush_fg.SetColor(&d2d_color(0.95, 0.97, 0.99, accent.a));
        rt.DrawTextLayout(
            pt2f!(left + 9.0, top + 5.0),
            &layout,
            brush_fg,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
    }
}

unsafe fn draw_arrowhead(
    d2d: &ID2D1Factory,
    rt: &ID2D1DCRenderTarget,
    brush: &ID2D1SolidColorBrush,
    from_x: f32,
    from_y: f32,
    tip_x: f32,
    tip_y: f32,
) {
    let dx = tip_x - from_x;
    let dy = tip_y - from_y;
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let ux = dx / len;
    let uy = dy / len;
    let px = -uy;
    let py = ux;
    let tip = pt2f!(tip_x, tip_y);
    let lw = pt2f!(tip_x - ux * 12.0 + px * 6.5, tip_y - uy * 12.0 + py * 6.5);
    let rw = pt2f!(tip_x - ux * 12.0 - px * 6.5, tip_y - uy * 12.0 - py * 6.5);
    // SAFETY: Creates short-lived path geometry for arrowhead triangle during active BeginDraw.
    unsafe {
        if let Ok(path) = d2d.CreatePathGeometry()
            && let Ok(sink) = path.Open()
        {
            sink.BeginFigure(tip, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLines(&[lw, rw]);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                rt.FillGeometry(&path, brush, None);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn build_and_draw_cmds(
    d2d: &ID2D1Factory,
    rt: &ID2D1DCRenderTarget,
    brush: &ID2D1SolidColorBrush,
    brush_glow: &ID2D1SolidColorBrush,
    cmds: &[PathCmd],
    ox: f32,
    oy: f32,
    stroke: D2D1_COLOR_F,
    fill: Option<D2D1_COLOR_F>,
    sw: f32,
    style: Option<&ID2D1StrokeStyle>,
) {
    if cmds.is_empty() {
        return;
    }
    let has_fill = fill.is_some();
    // SAFETY: Constructs a valid CPU `ID2D1PathGeometry` from parsed finite coordinates.
    unsafe {
        let Ok(path) = d2d.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = path.Open() else {
            return;
        };
        let mut figure_open = false;
        let begin_mode = if has_fill {
            D2D1_FIGURE_BEGIN_FILLED
        } else {
            D2D1_FIGURE_BEGIN_HOLLOW
        };
        for cmd in cmds {
            match *cmd {
                PathCmd::MoveTo(x, y) => {
                    if figure_open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    sink.BeginFigure(pt2f!(x - ox, y - oy), begin_mode);
                    figure_open = true;
                }
                PathCmd::LineTo(x, y) => {
                    if !figure_open {
                        sink.BeginFigure(pt2f!(x - ox, y - oy), begin_mode);
                        figure_open = true;
                    } else {
                        sink.AddLine(pt2f!(x - ox, y - oy));
                    }
                }
                PathCmd::QuadTo(cx, cy, x, y) => {
                    if figure_open {
                        sink.AddQuadraticBezier(
                            &windows::Win32::Graphics::Direct2D::D2D1_QUADRATIC_BEZIER_SEGMENT {
                                point1: pt2f!(cx - ox, cy - oy),
                                point2: pt2f!(x - ox, y - oy),
                            },
                        );
                    }
                }
                PathCmd::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    if figure_open {
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                            point1: pt2f!(c1x - ox, c1y - oy),
                            point2: pt2f!(c2x - ox, c2y - oy),
                            point3: pt2f!(x - ox, y - oy),
                        });
                    }
                }
                PathCmd::Close => {
                    if figure_open {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        figure_open = false;
                    }
                }
            }
        }
        if figure_open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        if sink.Close().is_err() {
            return;
        }
        if let Some(fc) = fill {
            brush_glow.SetColor(&fc);
            rt.FillGeometry(&path, brush_glow, None);
        }
        brush.SetColor(&stroke);
        rt.DrawGeometry(&path, brush, sw, style);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_scene_item(
    factories: &mut SharedFactories,
    rt: &ID2D1DCRenderTarget,
    brush: &ID2D1SolidColorBrush,
    brush_aux: &ID2D1SolidColorBrush,
    brush_glow: &ID2D1SolidColorBrush,
    item: &SceneItem,
    dx: i32,
    dy: i32,
    origin_x: i32,
    origin_y: i32,
    alpha_mul: f32,
    draw_progress: f32,
) {
    let ann = &item.annotation;
    let stroke = resolve_stroke_color(ann, alpha_mul);
    let fill = resolve_fill_color(ann, alpha_mul);
    let sw = ann.stroke_width_tenths.map_or(3.0, |t| f32::from(t) / 10.0);
    let mut glow = stroke;
    glow.a *= 0.25;
    let halo = d2d_color(0.03, 0.05, 0.10, 0.85 * alpha_mul);
    let style = if ann.dashed {
        factories.dashed_stroke.as_ref()
    } else {
        factories.round_stroke.as_ref()
    };
    let to_x = |sx: i32| (sx + dx - origin_x) as f32;
    let to_y = |sy: i32| (sy + dy - origin_y) as f32;

    // SAFETY: Draws directly into active CPU Direct2D render target bound to cluster DIB.
    unsafe {
        let mut applied_clip = false;
        if draw_progress < 0.999
            && let Some(b) = annotation_screen_bounds(ann, dx, dy)
        {
            let cl = (b.left - origin_x) as f32;
            let ct = (b.top - origin_y) as f32;
            let cr = cl + (b.width() as f32 * draw_progress).max(1.0);
            let cb = (b.bottom - origin_y) as f32;
            rt.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: cl,
                    top: ct,
                    right: cr,
                    bottom: cb,
                },
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
            applied_clip = true;
        }

        match ann.shape {
            AnnotationShape::Box => {
                if let Some(r) = ann.resolved_rect() {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: to_x(r.left) - 4.0,
                            top: to_y(r.top) - 4.0,
                            right: to_x(r.right) + 4.0,
                            bottom: to_y(r.bottom) + 4.0,
                        },
                        radiusX: 8.0,
                        radiusY: 8.0,
                    };
                    if let Some(fc) = fill {
                        brush_aux.SetColor(&fc);
                        rt.FillRoundedRectangle(&rr, brush_aux);
                    }
                    brush_glow.SetColor(&glow);
                    rt.DrawRoundedRectangle(&rr, brush_glow, sw + 6.0, style);
                    brush_aux.SetColor(&halo);
                    rt.DrawRoundedRectangle(&rr, brush_aux, sw + 3.0, style);
                    brush.SetColor(&stroke);
                    rt.DrawRoundedRectangle(&rr, brush, sw, style);
                    if let Some(lbl) = &ann.label {
                        draw_pill_d2d(
                            &factories.dwrite,
                            &factories.hint_format,
                            rt,
                            brush_aux,
                            brush_glow,
                            lbl,
                            ScreenPoint {
                                x: r.left + dx + r.width() / 2,
                                y: r.top + dy,
                            },
                            true,
                            stroke,
                            origin_x,
                            origin_y,
                        );
                    }
                }
            }
            AnnotationShape::Circle | AnnotationShape::Ellipse => {
                if let Some(r) = ann.resolved_rect() {
                    let cx = to_x(r.left) + r.width() as f32 * 0.5;
                    let cy = to_y(r.top) + r.height() as f32 * 0.5;
                    let (rx, ry) = if matches!(ann.shape, AnnotationShape::Circle) {
                        circle_radii(r)
                    } else {
                        (r.width() as f32 * 0.5, r.height() as f32 * 0.5)
                    };
                    let ell = ellipse_at(cx, cy, rx, ry);
                    if let Some(fc) = fill {
                        brush_aux.SetColor(&fc);
                        rt.FillEllipse(&ell, brush_aux);
                    }
                    brush_glow.SetColor(&glow);
                    rt.DrawEllipse(&ell, brush_glow, sw + 6.0, style);
                    brush_aux.SetColor(&halo);
                    rt.DrawEllipse(&ell, brush_aux, sw + 3.0, style);
                    brush.SetColor(&stroke);
                    rt.DrawEllipse(&ell, brush, sw, style);
                    if let Some(lbl) = &ann.label {
                        draw_pill_d2d(
                            &factories.dwrite,
                            &factories.hint_format,
                            rt,
                            brush_aux,
                            brush_glow,
                            lbl,
                            ScreenPoint {
                                x: r.left + dx + r.width() / 2,
                                y: (r.top + dy).min(r.top + dy + r.height() / 2 - ry as i32),
                            },
                            true,
                            stroke,
                            origin_x,
                            origin_y,
                        );
                    }
                }
            }
            AnnotationShape::Line => {
                if let (Some(a), Some(b)) = (ann.from, ann.to) {
                    let p0 = pt2f!(to_x(a.x), to_y(a.y));
                    let p1 = pt2f!(to_x(b.x), to_y(b.y));
                    brush_glow.SetColor(&glow);
                    rt.DrawLine(p0, p1, brush_glow, sw + 6.0, style);
                    brush_aux.SetColor(&halo);
                    rt.DrawLine(p0, p1, brush_aux, sw + 2.5, style);
                    brush.SetColor(&stroke);
                    rt.DrawLine(p0, p1, brush, sw, style);
                }
            }
            AnnotationShape::Arrow => {
                if let (Some(a), Some(b)) = (ann.from, ann.to) {
                    let (ax, ay, bx, by) = (to_x(a.x), to_y(a.y), to_x(b.x), to_y(b.y));
                    let p0 = pt2f!(ax, ay);
                    let p1 = pt2f!(bx, by);
                    let head = ann.arrow_head.unwrap_or(ArrowHeadStyle::End);
                    if matches!(head, ArrowHeadStyle::Curved) {
                        let mx = (ax + bx) * 0.5;
                        let my = (ay + by) * 0.5;
                        let dxv = bx - ax;
                        let dyv = by - ay;
                        let len = (dxv * dxv + dyv * dyv).sqrt().max(1.0);
                        let bulge = (len * 0.22).clamp(16.0, 68.0);
                        let (cx, cy) = (mx - dyv / len * bulge, my + dxv / len * bulge);
                        let cmds = [PathCmd::MoveTo(ax, ay), PathCmd::QuadTo(cx, cy, bx, by)];
                        build_and_draw_cmds(
                            &factories.d2d,
                            rt,
                            brush,
                            brush_glow,
                            &cmds,
                            0.0,
                            0.0,
                            stroke,
                            None,
                            sw,
                            style,
                        );
                        brush.SetColor(&stroke);
                        draw_arrowhead(&factories.d2d, rt, brush, cx, cy, bx, by);
                    } else {
                        brush_glow.SetColor(&glow);
                        rt.DrawLine(p0, p1, brush_glow, sw + 6.0, style);
                        brush_aux.SetColor(&halo);
                        rt.DrawLine(p0, p1, brush_aux, sw + 3.0, style);
                        brush.SetColor(&stroke);
                        rt.DrawLine(p0, p1, brush, sw, style);
                        if matches!(head, ArrowHeadStyle::End | ArrowHeadStyle::Both) {
                            draw_arrowhead(&factories.d2d, rt, brush, ax, ay, bx, by);
                        }
                        if matches!(head, ArrowHeadStyle::Both) {
                            draw_arrowhead(&factories.d2d, rt, brush, bx, by, ax, ay);
                        }
                    }
                    if let Some(lbl) = &ann.label {
                        draw_pill_d2d(
                            &factories.dwrite,
                            &factories.hint_format,
                            rt,
                            brush_aux,
                            brush_glow,
                            lbl,
                            ScreenPoint {
                                x: a.x + dx + (b.x - a.x) / 3,
                                y: a.y + dy + (b.y - a.y) / 3,
                            },
                            true,
                            stroke,
                            origin_x,
                            origin_y,
                        );
                    }
                }
            }
            AnnotationShape::Polyline => {
                if let Some(pts) = &ann.points
                    && pts.len() >= 2
                {
                    let mut cmds = Vec::with_capacity(pts.len() + 1);
                    cmds.push(PathCmd::MoveTo(to_x(pts[0].x), to_y(pts[0].y)));
                    for p in &pts[1..] {
                        cmds.push(PathCmd::LineTo(to_x(p.x), to_y(p.y)));
                    }
                    if ann.closed {
                        cmds.push(PathCmd::Close);
                    }
                    build_and_draw_cmds(
                        &factories.d2d,
                        rt,
                        brush,
                        brush_glow,
                        &cmds,
                        0.0,
                        0.0,
                        stroke,
                        fill,
                        sw,
                        style,
                    );
                }
            }
            AnnotationShape::Spline => {
                if let Some(pts) = &ann.points
                    && pts.len() >= 3
                {
                    let shifted: Vec<ScreenPoint> = pts
                        .iter()
                        .map(|p| ScreenPoint {
                            x: p.x + dx - origin_x,
                            y: p.y + dy - origin_y,
                        })
                        .collect();
                    let cmds = catmull_rom_to_cubics(&shifted, ann.closed);
                    build_and_draw_cmds(
                        &factories.d2d,
                        rt,
                        brush,
                        brush_glow,
                        &cmds,
                        0.0,
                        0.0,
                        stroke,
                        fill,
                        sw,
                        style,
                    );
                }
            }
            AnnotationShape::Arc => {
                if let Some(c) = ann.point {
                    let rx = ann.rx.or(ann.radius).unwrap_or(24);
                    let ry = ann.ry.or(ann.radius).unwrap_or(24);
                    let pts = sample_arc_points(
                        ScreenPoint {
                            x: c.x + dx - origin_x,
                            y: c.y + dy - origin_y,
                        },
                        rx,
                        ry,
                        ann.start_deg.unwrap_or(0),
                        ann.end_deg.unwrap_or(180),
                    );
                    if pts.len() >= 2 {
                        let mut cmds = Vec::with_capacity(pts.len());
                        cmds.push(PathCmd::MoveTo(pts[0].0, pts[0].1));
                        for p in &pts[1..] {
                            cmds.push(PathCmd::LineTo(p.0, p.1));
                        }
                        build_and_draw_cmds(
                            &factories.d2d,
                            rt,
                            brush,
                            brush_glow,
                            &cmds,
                            0.0,
                            0.0,
                            stroke,
                            fill,
                            sw,
                            style,
                        );
                    }
                }
            }
            AnnotationShape::Bezier => {
                if let (Some(a), Some(c1), Some(b)) = (ann.from, ann.control, ann.to) {
                    let seg = if let Some(c2) = ann.control2 {
                        PathCmd::CubicTo(
                            to_x(c1.x),
                            to_y(c1.y),
                            to_x(c2.x),
                            to_y(c2.y),
                            to_x(b.x),
                            to_y(b.y),
                        )
                    } else {
                        PathCmd::QuadTo(to_x(c1.x), to_y(c1.y), to_x(b.x), to_y(b.y))
                    };
                    let cmds = [PathCmd::MoveTo(to_x(a.x), to_y(a.y)), seg];
                    build_and_draw_cmds(
                        &factories.d2d,
                        rt,
                        brush,
                        brush_glow,
                        &cmds,
                        0.0,
                        0.0,
                        stroke,
                        None,
                        sw,
                        style,
                    );
                }
            }
            AnnotationShape::Path => {
                if let Some(d) = ann.d.as_deref() {
                    let cmds = parse_svg_path_d(d);
                    let offset = ann.rect.map_or((0, 0), |r| (r.left, r.top));
                    build_and_draw_cmds(
                        &factories.d2d,
                        rt,
                        brush,
                        brush_glow,
                        &cmds,
                        (origin_x - dx - offset.0) as f32,
                        (origin_y - dy - offset.1) as f32,
                        stroke,
                        fill,
                        sw,
                        style,
                    );
                }
            }
            AnnotationShape::Text => {
                if let (Some(r), Some(lbl)) = (ann.resolved_rect(), ann.label.as_deref()) {
                    let custom_fmt = ann
                        .font_size
                        .map(|fs| factories.text_format_for(f32::from(fs), ann.bold));
                    let fmt = custom_fmt
                        .as_ref()
                        .and_then(|o| o.as_ref())
                        .unwrap_or(&factories.hint_format);
                    draw_pill_d2d(
                        &factories.dwrite,
                        fmt,
                        rt,
                        brush_aux,
                        brush_glow,
                        lbl,
                        ScreenPoint {
                            x: r.left + dx + r.width() / 2,
                            y: r.top + dy + r.height() / 2,
                        },
                        false,
                        stroke,
                        origin_x,
                        origin_y,
                    );
                }
            }
            AnnotationShape::Badge => {
                if let Some(r) = ann.resolved_rect() {
                    let cx = to_x(r.left) + r.width() as f32 * 0.5;
                    let cy = to_y(r.top) + r.height() as f32 * 0.5;
                    let text = ann
                        .label
                        .clone()
                        .or_else(|| ann.step.map(|s| s.to_string()))
                        .unwrap_or_default();
                    let pill_w = (text.chars().count() as f32 * 9.0 + 18.0).clamp(26.0, 220.0);
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: cx - pill_w * 0.5,
                            top: cy - 13.0,
                            right: cx + pill_w * 0.5,
                            bottom: cy + 13.0,
                        },
                        radiusX: 13.0,
                        radiusY: 13.0,
                    };
                    brush.SetColor(&stroke);
                    rt.FillRoundedRectangle(&rr, brush);
                    brush_aux.SetColor(&halo);
                    rt.DrawRoundedRectangle(&rr, brush_aux, 1.5, None);
                    let wide: Vec<u16> = text.encode_utf16().collect();
                    if let Ok(layout) = factories.dwrite.CreateTextLayout(
                        &wide,
                        &factories.badge_format,
                        pill_w,
                        24.0,
                    ) {
                        brush_glow.SetColor(&d2d_color(1.0, 1.0, 1.0, alpha_mul));
                        rt.DrawTextLayout(
                            pt2f!(cx - pill_w * 0.5, cy - 9.0),
                            &layout,
                            brush_glow,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }
                }
            }
            AnnotationShape::Card => {
                if let Some(r) = ann.resolved_rect() {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: to_x(r.left),
                            top: to_y(r.top),
                            right: to_x(r.right),
                            bottom: to_y(r.bottom),
                        },
                        radiusX: 12.0,
                        radiusY: 12.0,
                    };
                    brush_aux.SetColor(&d2d_color(0.06, 0.09, 0.16, 0.92 * alpha_mul));
                    rt.FillRoundedRectangle(&rr, brush_aux);
                    brush.SetColor(&stroke);
                    rt.DrawRoundedRectangle(&rr, brush, 1.6, None);
                    let mut y = to_y(r.top) + 10.0;
                    let tx = to_x(r.left) + 12.0;
                    let tw = (r.width() as f32 - 24.0).max(40.0);
                    if let Some(lbl) = ann.label.as_deref().filter(|s| !s.trim().is_empty()) {
                        let wlbl: Vec<u16> = lbl.encode_utf16().collect();
                        if let Ok(layout) = factories.dwrite.CreateTextLayout(
                            &wlbl,
                            &factories.title_format,
                            tw,
                            40.0,
                        ) {
                            rt.DrawTextLayout(
                                pt2f!(tx, y),
                                &layout,
                                brush,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            );
                            y += 22.0;
                        }
                    }
                    if let Some(val) = ann.value.as_deref().filter(|s| !s.trim().is_empty()) {
                        let wval: Vec<u16> = val.encode_utf16().collect();
                        let fmt = factories
                            .text_format_for(f32::from(ann.font_size.unwrap_or(18)), ann.bold)
                            .unwrap_or_else(|| factories.body_format.clone());
                        if let Ok(layout) = factories.dwrite.CreateTextLayout(
                            &wval,
                            &fmt,
                            tw,
                            (r.height() as f32 - 28.0).max(24.0),
                        ) {
                            brush_glow.SetColor(&d2d_color(0.96, 0.98, 1.0, alpha_mul));
                            rt.DrawTextLayout(
                                pt2f!(tx, y),
                                &layout,
                                brush_glow,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            );
                        }
                    }
                }
            }
            AnnotationShape::Progress => {
                if let Some(r) = ann.resolved_rect() {
                    let pct = f32::from(ann.progress_pct.unwrap_or(0).min(100)) / 100.0;
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: to_x(r.left),
                            top: to_y(r.top),
                            right: to_x(r.right),
                            bottom: to_y(r.bottom),
                        },
                        radiusX: 7.0,
                        radiusY: 7.0,
                    };
                    brush_aux.SetColor(&d2d_color(0.06, 0.09, 0.16, 0.90 * alpha_mul));
                    rt.FillRoundedRectangle(&rr, brush_aux);
                    let fill_w = (r.width() as f32 * pct).max(0.0);
                    if fill_w > 1.0 {
                        let fill_rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: to_x(r.left),
                                top: to_y(r.top),
                                right: to_x(r.left) + fill_w,
                                bottom: to_y(r.bottom),
                            },
                            radiusX: 7.0,
                            radiusY: 7.0,
                        };
                        brush.SetColor(&stroke);
                        rt.FillRoundedRectangle(&fill_rr, brush);
                    }
                    brush.SetColor(&d2d_color(stroke.r, stroke.g, stroke.b, 0.85 * alpha_mul));
                    rt.DrawRoundedRectangle(&rr, brush, 1.4, None);
                    if let Some(lbl) = ann.label.as_deref().filter(|s| !s.trim().is_empty()) {
                        let text = format!("{lbl}  {}%", (pct * 100.0).round() as u32);
                        let wide: Vec<u16> = text.encode_utf16().collect();
                        if let Ok(layout) = factories.dwrite.CreateTextLayout(
                            &wide,
                            &factories.badge_format,
                            r.width().max(24) as f32,
                            r.height().max(18) as f32,
                        ) {
                            brush_glow.SetColor(&d2d_color(1.0, 1.0, 1.0, alpha_mul));
                            rt.DrawTextLayout(
                                pt2f!(to_x(r.left), to_y(r.top) + (r.height() as f32 - 16.0) * 0.5),
                                &layout,
                                brush_glow,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            );
                        }
                    }
                }
            }
            AnnotationShape::Svg => {
                if let (Some(r), Some(markup)) = (ann.resolved_rect(), ann.svg.as_deref()) {
                    let rw = r.width().max(1) as u32;
                    let rh = r.height().max(1) as u32;
                    if let Some(cached) = factories.svg_cache.get_or_render(markup, rw, rh) {
                        let props = D2D1_BITMAP_PROPERTIES {
                            pixelFormat: D2D1_PIXEL_FORMAT {
                                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                            },
                            dpiX: 96.0,
                            dpiY: 96.0,
                        };
                        let size_u = D2D_SIZE_U {
                            width: cached.width,
                            height: cached.height,
                        };
                        if let Ok(bmp) = rt.CreateBitmap(
                            size_u,
                            Some(cached.bgra_premul.as_ptr().cast()),
                            cached.width * 4,
                            &props,
                        ) {
                            let dest = D2D_RECT_F {
                                left: to_x(r.left),
                                top: to_y(r.top),
                                right: to_x(r.right),
                                bottom: to_y(r.bottom),
                            };
                            let item_op = ann.opacity_pct.map_or(1.0, |p| f32::from(p) / 100.0);
                            rt.DrawBitmap(
                                &bmp,
                                Some(&dest),
                                (item_op * alpha_mul).clamp(0.0, 1.0),
                                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                                None,
                            );
                        }
                    }
                }
            }
        }

        // Optional step number badge anchored to top-left corner of box/circle/ellipse.
        if let Some(num) = ann.step
            && matches!(
                ann.shape,
                AnnotationShape::Box | AnnotationShape::Circle | AnnotationShape::Ellipse
            )
            && let Some(r) = ann.resolved_rect()
        {
            let bx = to_x(r.left) - 6.0;
            let by = to_y(r.top) - 6.0;
            let badge = ellipse_at(bx, by, 12.0, 12.0);
            brush.SetColor(&stroke);
            rt.FillEllipse(&badge, brush);
            brush_aux.SetColor(&halo);
            rt.DrawEllipse(&badge, brush_aux, 1.5, None);
            let s = num.to_string();
            let wide: Vec<u16> = s.encode_utf16().collect();
            if let Ok(num_layout) =
                factories
                    .dwrite
                    .CreateTextLayout(&wide, &factories.badge_format, 24.0, 20.0)
            {
                brush_glow.SetColor(&d2d_color(1.0, 1.0, 1.0, alpha_mul));
                rt.DrawTextLayout(
                    pt2f!(bx - 12.0, by - 9.0),
                    &num_layout,
                    brush_glow,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }

        if applied_clip {
            rt.PopAxisAlignedClip();
        }
    }
}

fn render_spotlight_surfaces(state: &mut WindowState, now: Instant) -> bool {
    let Some((spotlight, _, anchor, origin_rect)) = state.scene.spotlight.clone() else {
        for s in &mut state.spotlight_pool {
            s.hide();
        }
        return false;
    };
    let Some((dx, dy)) = query_anchor_delta(anchor, origin_rect) else {
        for s in &mut state.spotlight_pool {
            s.hide();
        }
        return false;
    };
    let _ = now;
    let dim_alpha = f32::from(
        spotlight
            .dim_opacity_bps
            .unwrap_or(4_200)
            .clamp(500, MAX_SPOTLIGHT_OPACITY_BPS),
    ) / 10_000.0;
    let monitors = enumerate_monitors();
    let mut used = 0usize;

    for mon in monitors.iter().take(MAX_SPOTLIGHT_WINDOWS) {
        if !state.ensure_spotlight_hwnd(used) {
            break;
        }
        let mw = mon.rect.width();
        let mh = mon.rect.height();
        if mw <= 0 || mh <= 0 {
            continue;
        }
        let capture_visible = state.capture_visible;
        let surf = &mut state.spotlight_pool[used];
        let Some(hdc) = surf.ensure_dib(mw, mh) else {
            continue;
        };
        let (Some(rt), Some(brush)) = (surf.rt.as_ref(), surf.brush.as_ref()) else {
            continue;
        };
        let local_rc = RECT {
            left: 0,
            top: 0,
            right: mw,
            bottom: mh,
        };
        // SAFETY: CPU `ID2D1PathGeometry` subtract cutouts from monitor scrim.
        unsafe {
            if rt.BindDC(hdc, &local_rc).is_err() {
                continue;
            }
            rt.BeginDraw();
            rt.Clear(Some(&d2d_color(0.0, 0.0, 0.0, 0.0)));

            let outer = state.factories.d2d.CreateRectangleGeometry(&D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: mw as f32,
                bottom: mh as f32,
            });
            if let Ok(mut current_geo) = outer.and_then(|g| {
                let p = state.factories.d2d.CreatePathGeometry()?;
                let sink = p.Open()?;
                g.CombineWithGeometry(
                    &g,
                    windows::Win32::Graphics::Direct2D::D2D1_COMBINE_MODE_UNION,
                    None,
                    0.25,
                    &sink,
                )?;
                sink.Close()?;
                Ok(p)
            }) {
                for cutout in &spotlight.cutouts {
                    let cr = shift_rect(cutout.rect, dx, dy);
                    let local_r = D2D_RECT_F {
                        left: (cr.left - mon.rect.left - 6) as f32,
                        top: (cr.top - mon.rect.top - 6) as f32,
                        right: (cr.right - mon.rect.left + 6) as f32,
                        bottom: (cr.bottom - mon.rect.top + 6) as f32,
                    };
                    if let Ok(next_path) = state.factories.d2d.CreatePathGeometry()
                        && let Ok(sink) = next_path.Open()
                    {
                        let ok = match cutout.shape {
                            SpotlightShape::RoundedBox => state
                                .factories
                                .d2d
                                .CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                                    rect: local_r,
                                    radiusX: 10.0,
                                    radiusY: 10.0,
                                })
                                .and_then(|hole| {
                                    current_geo.CombineWithGeometry(
                                        &hole,
                                        D2D1_COMBINE_MODE_EXCLUDE,
                                        None,
                                        0.25,
                                        &sink,
                                    )
                                }),
                            SpotlightShape::Circle => {
                                let cx = (local_r.left + local_r.right) * 0.5;
                                let cy = (local_r.top + local_r.bottom) * 0.5;
                                let rx = ((local_r.right - local_r.left) * 0.5).max(8.0);
                                let ry = ((local_r.bottom - local_r.top) * 0.5).max(8.0);
                                state
                                    .factories
                                    .d2d
                                    .CreateEllipseGeometry(&ellipse_at(cx, cy, rx, ry))
                                    .and_then(|hole| {
                                        current_geo.CombineWithGeometry(
                                            &hole,
                                            D2D1_COMBINE_MODE_EXCLUDE,
                                            None,
                                            0.25,
                                            &sink,
                                        )
                                    })
                            }
                        };
                        if ok.is_ok() && sink.Close().is_ok() {
                            current_geo = next_path;
                        }
                    }
                }
                brush.SetColor(&d2d_color(0.02, 0.04, 0.08, dim_alpha));
                rt.FillGeometry(&current_geo, brush, None);
            }
            if rt.EndDraw(None, None).is_err() {
                continue;
            }
        }
        surf.present(mon.rect.left, mon.rect.top, mw, mh, capture_visible);
        used += 1;
    }

    for idx in used..state.spotlight_pool.len() {
        state.spotlight_pool[idx].hide();
    }
    used > 0
}

fn render_card_and_controls(
    state: &mut WindowState,
    primary_target: Option<Rect>,
    has_freeform_scene: bool,
) -> Option<Rect> {
    let Some(cue) = state.active_cue.clone() else {
        state.card_sensitive = false;
        state.card_surface.hide();
        if has_freeform_scene {
            let bw = FREEFORM_DISMISS_W;
            let bh = FREEFORM_DISMISS_H;
            let wa = overlay_work_area();
            state.ctrl_provenance = Some("AI Overlay");
            state.ctrl_buttons = vec![(
                Rect {
                    left: 0,
                    top: 0,
                    right: bw,
                    bottom: bh,
                },
                OverlayAction::Dismiss,
                "AI Overlay · Turn Off [Ctrl+Alt+X]",
            )];
            render_ctrl_bar(state, wa.right - bw - 16, wa.bottom - bh - 16, bw, bh);
        } else {
            hide_ctrl_window(state);
        }
        return None;
    };

    let sensitive = cue.actions == OverlayActions::ConfirmYesNo
        || cue.centered
        || cue.intent == OverlayIntent::UserQuestion;
    state.card_sensitive = sensitive;

    let has_card = !cue.title.trim().is_empty()
        || !cue.message.trim().is_empty()
        || cue.hint.as_deref().is_some_and(|h| !h.trim().is_empty());
    let bounds = virtual_screen_bounds().unwrap_or(VirtualScreenBounds {
        left: 0,
        top: 0,
        width: 1920,
        height: 1080,
    });
    let mut callout: Option<Rect> = None;

    if has_card {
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

        // SAFETY: Measures and renders compact card strictly onto dedicated `card_surface` DIB.
        unsafe {
            let Ok(body_full_layout) = state.factories.dwrite.CreateTextLayout(
                &full_wide,
                &state.factories.body_format,
                CARD_MAX_WIDTH - 28.0,
                260.0,
            ) else {
                return None;
            };
            let mut body_metrics = DWRITE_TEXT_METRICS::default();
            if body_full_layout.GetMetrics(&mut body_metrics).is_err() {
                return None;
            }
            let Ok(title_layout) = state.factories.dwrite.CreateTextLayout(
                &title_wide,
                &state.factories.title_format,
                CARD_MAX_WIDTH - 28.0,
                40.0,
            ) else {
                return None;
            };
            let mut title_metrics = DWRITE_TEXT_METRICS::default();
            let _ = title_layout.GetMetrics(&mut title_metrics);
            let (hint_layout, hint_metrics) = match &hint_wide {
                Some(hw) => match state.factories.dwrite.CreateTextLayout(
                    hw,
                    &state.factories.hint_format,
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
            let min_actions_w = match cue.actions {
                OverlayActions::None => 0.0,
                OverlayActions::Dismiss if has_freeform_scene => (FREEFORM_DISMISS_W + 32) as f32,
                OverlayActions::Dismiss => 250.0,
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
            let title_extra = if title_str.trim().is_empty() {
                0.0
            } else {
                title_metrics.height + 6.0
            };
            let hint_extra = if hint_layout.is_some() {
                hint_metrics.height + 6.0
            } else {
                0.0
            };
            let actions_extra = match cue.actions {
                OverlayActions::None => 0.0,
                OverlayActions::Dismiss if has_freeform_scene => FREEFORM_DISMISS_H as f32 + 10.0,
                _ => ACTION_BAR_H,
            };
            let card_h = (12.0
                + title_extra
                + body_metrics.height.min(260.0)
                + hint_extra
                + actions_extra
                + 14.0)
                .ceil()
                .max(58.0) as i32;
            let rect = if cue.centered {
                compute_centered_callout_rect(overlay_work_area(), card_w, card_h)
            } else if state.dock_bottom_right {
                compute_bottom_right_callout_rect(overlay_work_area(), card_w, card_h)
            } else {
                compute_compact_callout_rect(bounds, primary_target, card_w, card_h)
            };
            callout = Some(rect);

            let card_cap_vis = !sensitive && state.capture_visible;
            if let Some(hdc) = state.card_surface.ensure_dib(card_w, card_h)
                && let (Some(rt), Some(brush), Some(brush_bg)) = (
                    state.card_surface.rt.as_ref(),
                    state.card_surface.brush.as_ref(),
                    state.card_surface.brush_aux.as_ref(),
                )
            {
                let local_rc = RECT {
                    left: 0,
                    top: 0,
                    right: card_w,
                    bottom: card_h,
                };
                if rt.BindDC(hdc, &local_rc).is_ok() {
                    rt.BeginDraw();
                    rt.Clear(Some(&d2d_color(0.0, 0.0, 0.0, 0.0)));
                    let accent = intent_accent(cue.intent);
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 1.0,
                            top: 1.0,
                            right: card_w as f32 - 1.0,
                            bottom: card_h as f32 - 1.0,
                        },
                        radiusX: 12.0,
                        radiusY: 12.0,
                    };
                    brush_bg.SetColor(&d2d_color(0.06, 0.09, 0.16, 0.94));
                    rt.FillRoundedRectangle(&rr, brush_bg);
                    brush.SetColor(&accent);
                    rt.DrawRoundedRectangle(&rr, brush, 1.75, None);

                    let mut text_y = 11.0;
                    if !title_str.trim().is_empty() {
                        rt.DrawTextLayout(
                            pt2f!(14.0, text_y),
                            &title_layout,
                            brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                        text_y += title_metrics.height + 5.0;
                    }
                    if let Ok(vis_layout) = state.factories.dwrite.CreateTextLayout(
                        &visible_wide,
                        &state.factories.body_format,
                        card_w as f32 - 28.0,
                        260.0,
                    ) {
                        brush.SetColor(&d2d_color(0.95, 0.97, 0.99, 1.0));
                        rt.DrawTextLayout(
                            pt2f!(14.0, text_y),
                            &vis_layout,
                            brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }
                    text_y += body_metrics.height + 5.0;
                    if let Some(hl) = hint_layout {
                        brush.SetColor(&d2d_color(0.65, 0.72, 0.82, 1.0));
                        rt.DrawTextLayout(
                            pt2f!(14.0, text_y),
                            &hl,
                            brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }
                    if rt.EndDraw(None, None).is_ok() {
                        state.card_surface.present(
                            rect.left,
                            rect.top,
                            card_w,
                            card_h,
                            card_cap_vis,
                        );
                    }
                }
            }
        }
    } else {
        state.card_surface.hide();
    }

    match cue.actions {
        OverlayActions::None => {
            if has_freeform_scene {
                let bw = FREEFORM_DISMISS_W;
                let bh = FREEFORM_DISMISS_H;
                let wa = overlay_work_area();
                state.ctrl_provenance = Some("AI Overlay");
                state.ctrl_buttons = vec![(
                    Rect {
                        left: 0,
                        top: 0,
                        right: bw,
                        bottom: bh,
                    },
                    OverlayAction::Dismiss,
                    "AI Overlay · Turn Off [Ctrl+Alt+X]",
                )];
                render_ctrl_bar(state, wa.right - bw - 16, wa.bottom - bh - 16, bw, bh);
            } else {
                hide_ctrl_window(state);
            }
        }
        OverlayActions::Dismiss => {
            let bw = if has_freeform_scene {
                FREEFORM_DISMISS_W
            } else {
                176i32
            };
            let bh = if has_freeform_scene {
                FREEFORM_DISMISS_H
            } else {
                28i32
            };
            let label = if has_freeform_scene {
                "AI Overlay · Turn Off [Ctrl+Alt+X]"
            } else {
                "Turn Off  [Ctrl+Alt+X]"
            };
            let (bar_x, bar_y) = match callout {
                Some(c) => (c.left + (c.width() - bw) / 2, c.bottom - bh - 10),
                None => {
                    let wa = overlay_work_area();
                    if state.dock_bottom_right || has_freeform_scene {
                        (wa.right - bw - 16, wa.bottom - bh - 16)
                    } else {
                        (wa.right - bw - 16, wa.top + 16)
                    }
                }
            };
            state.ctrl_provenance = has_freeform_scene.then_some("AI Overlay");
            state.ctrl_buttons = vec![(
                Rect {
                    left: 0,
                    top: 0,
                    right: bw,
                    bottom: bh,
                },
                OverlayAction::Dismiss,
                label,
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
            state.ctrl_provenance = None;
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
    callout
}

fn sync_timers(hwnd: HWND, state: &WindowState, any_anim: bool) {
    // SAFETY: Manages timers owned by our coordinator HWND.
    unsafe {
        if any_anim {
            let _ = SetTimer(Some(hwnd), TIMER_ANIM_ID, TIMER_ANIM_MS, None);
        } else {
            let _ = KillTimer(Some(hwnd), TIMER_ANIM_ID);
        }
        if let Some(exp) = state.scene.next_expiry() {
            let wait_ms = exp
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(50, 600_000) as u32;
            let _ = SetTimer(Some(hwnd), TIMER_TTL_ID, wait_ms, None);
        } else {
            let _ = KillTimer(Some(hwnd), TIMER_TTL_ID);
        }
    }
}

fn render_all(hwnd: HWND, state: &mut WindowState, now: Instant) -> OverlayRenderReport {
    let is_confirm = state
        .active_cue
        .as_ref()
        .is_some_and(|c| c.actions == OverlayActions::ConfirmYesNo);

    // Anti-spoofing: never render freeform drawings/spotlights behind or around Y/N approval UI.
    if is_confirm {
        state.hide_all_surfaces();
        let _ = render_card_and_controls(state, None, false);
        state.apply_capture_affinity();
        state.sync_diagnostic_hwnds();
        sync_timers(hwnd, state, false);
        return OverlayRenderReport::default();
    }

    let pruned = state.scene.prune_expired(now);
    if pruned {
        state.sync_anchor_hooks();
    }

    let monitors = enumerate_monitors();
    let monitor_dpi_for = |r: Rect| -> u32 {
        let cx = r.left + r.width() / 2;
        let cy = r.top + r.height() / 2;
        monitors
            .iter()
            .find(|m| m.rect.contains(cx, cy))
            .map_or(96, |m| m.dpi)
    };

    let has_spotlight = render_spotlight_surfaces(state, now);

    // Resolve visible items + tight bounds + Per-Monitor DPI.
    let mut visible_entries: Vec<(usize, Rect, i32, i32, f32, f32)> = Vec::new();
    let mut cluster_inputs: Vec<(Rect, u32)> = Vec::new();
    let mut any_anim = false;
    let mut union_bounds: Option<Rect> = None;

    for (idx, item) in state.scene.items().iter().enumerate() {
        let Some((dx, dy)) = query_anchor_delta(item.anchor, item.anchor_origin_rect) else {
            continue;
        };
        let Some(b) = annotation_screen_bounds(&item.annotation, dx, dy) else {
            continue;
        };
        if !b.is_valid() {
            continue;
        }
        let (alpha_mul, draw_prog, animating) = anim_factors(item, now);
        any_anim |= animating;
        union_bounds = Some(match union_bounds {
            Some(u) => Rect {
                left: u.left.min(b.left),
                top: u.top.min(b.top),
                right: u.right.max(b.right),
                bottom: u.bottom.max(b.bottom),
            },
            None => b,
        });
        cluster_inputs.push((b, monitor_dpi_for(b)));
        visible_entries.push((idx, b, dx, dy, alpha_mul, draw_prog));
    }

    let clusters = cluster_item_rects(&cluster_inputs, CLUSTER_MERGE_GAP_PX, MAX_SURFACE_WINDOWS);
    let mut visible_pixels = 0u64;
    let mut surfaces_used = 0usize;

    let vbounds = virtual_screen_bounds().unwrap_or(VirtualScreenBounds {
        left: 0,
        top: 0,
        width: 1920,
        height: 1080,
    });
    let vrect = Rect {
        left: vbounds.left,
        top: vbounds.top,
        right: vbounds.left + vbounds.width,
        bottom: vbounds.top + vbounds.height,
    };

    for cluster in &clusters {
        let clamped = Rect {
            left: cluster.bounds.left.max(vrect.left),
            top: cluster.bounds.top.max(vrect.top),
            right: cluster.bounds.right.min(vrect.right),
            bottom: cluster.bounds.bottom.min(vrect.bottom),
        };
        let dw = clamped.width();
        let dh = clamped.height();
        if dw <= 0 || dh <= 0 {
            continue;
        }
        if !state.ensure_surface_hwnd(surfaces_used) {
            break;
        }
        let capture_visible = state.capture_visible;
        let items_snapshot = state.scene.items().to_vec();
        let surf = &mut state.surface_pool[surfaces_used];
        let Some(hdc) = surf.ensure_dib(dw, dh) else {
            continue;
        };
        let (Some(rt), Some(brush), Some(brush_aux), Some(brush_glow)) = (
            surf.rt.as_ref(),
            surf.brush.as_ref(),
            surf.brush_aux.as_ref(),
            surf.brush_glow.as_ref(),
        ) else {
            continue;
        };
        let local_rc = RECT {
            left: 0,
            top: 0,
            right: dw,
            bottom: dh,
        };
        // SAFETY: Draws every item belonging to this sparse cluster purely on CPU.
        unsafe {
            if rt.BindDC(hdc, &local_rc).is_err() {
                continue;
            }
            rt.BeginDraw();
            rt.Clear(Some(&d2d_color(0.0, 0.0, 0.0, 0.0)));
            for &entry_idx in &cluster.item_indices {
                let (item_idx, _, dx, dy, alpha_mul, draw_prog) = visible_entries[entry_idx];
                draw_scene_item(
                    &mut state.factories,
                    rt,
                    brush,
                    brush_aux,
                    brush_glow,
                    &items_snapshot[item_idx],
                    dx,
                    dy,
                    clamped.left,
                    clamped.top,
                    alpha_mul,
                    draw_prog,
                );
            }
            if rt.EndDraw(None, None).is_err() {
                continue;
            }
        }
        if let Some(dib) = surf.dib.as_ref() {
            visible_pixels = visible_pixels.saturating_add(dib.count_visible_pixels());
        }
        surf.present(clamped.left, clamped.top, dw, dh, capture_visible);
        surfaces_used += 1;
    }

    for idx in surfaces_used..state.surface_pool.len() {
        state.surface_pool[idx].hide();
    }

    let primary_target = visible_entries.first().map(|(_, b, _, _, _, _)| *b);
    let has_freeform = surfaces_used > 0 || has_spotlight;
    let _callout = render_card_and_controls(state, primary_target, has_freeform);
    state.apply_capture_affinity();
    state.sync_diagnostic_hwnds();
    sync_timers(hwnd, state, any_anim);

    let report = OverlayRenderReport {
        item_count: visible_entries.len(),
        surface_count: surfaces_used,
        visible_pixels,
        bounds: union_bounds,
        has_spotlight,
    };
    if let Ok(mut g) = state.shared.lock() {
        g.last_report = report.clone();
    }
    report
}

fn clear_all_overlay(hwnd: HWND, state: &mut WindowState) {
    sync_overlay_hotkeys(hwnd, state, OverlayActions::None);
    state.scene.clear_all();
    state.unhook_anchors();
    state.active_cue = None;
    state.typewriter = None;
    state.card_sensitive = false;
    state.dock_bottom_right = false;
    state.capture_visible = false;
    state.card_surface.hide();
    state.hide_all_surfaces();
    hide_ctrl_window(state);
    state.sync_diagnostic_hwnds();
    // SAFETY: Stops all timers on our coordinator HWND so idle CPU is 0%.
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_TYPEWRITER_ID);
        let _ = KillTimer(Some(hwnd), TIMER_ANIM_ID);
        let _ = KillTimer(Some(hwnd), TIMER_TTL_ID);
        let _ = KillTimer(Some(hwnd), TIMER_ANCHOR_ID);
    }
}

fn run_overlay_thread(
    alive: Arc<AtomicBool>,
    shared: Arc<Mutex<SharedOverlaySlot>>,
    on_action: Arc<dyn Fn(OverlayAction) + Send + Sync>,
    init_tx: mpsc::SyncSender<Result<isize, DesktopError>>,
) {
    // SAFETY: Standard Win32 STA COM + HWND message loop isolated to `seadive-overlay`.
    unsafe {
        let com_initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let factories = match SharedFactories::create() {
            Ok(f) => f,
            Err(err) => {
                let _ = init_tx.send(Err(err));
                if com_initialized {
                    CoUninitialize();
                }
                return;
            }
        };
        let ctrl_renderer = create_software_rt(&factories.d2d).ok();
        let ctrl_brush = ctrl_renderer
            .as_ref()
            .and_then(|rt| make_brush(rt, d2d_color(1.0, 1.0, 1.0, 1.0)).ok());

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

        let coord_class = w!("SeadiveOverlayClass");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(overlay_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(coord_class.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let surf_class = w!("SeadiveOverlaySurfaceClass");
        let surf_wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(surface_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(surf_class.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&surf_wc);

        let ctrl_class = w!("SeadiveOverlayControlsClass");
        let ctrl_wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(overlay_ctrl_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(ctrl_class.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&ctrl_wc);

        let card_hwnd =
            create_click_through_hwnd(hinstance, w!("Seadive Overlay Card")).unwrap_or_default();
        let card_surface = LayeredSurface::new(card_hwnd, &factories.d2d);

        let ncdestroy_freed = Arc::new(AtomicBool::new(false));
        let boxed_state = Box::new(RefCell::new(WindowState {
            alive: Arc::clone(&alive),
            ncdestroy_freed: Arc::clone(&ncdestroy_freed),
            shared,
            on_action,
            hinstance,
            coord_hwnd: HWND::default(),
            ctrl_hwnd: HWND::default(),
            ctrl_shown: false,
            ctrl_buttons: Vec::new(),
            ctrl_provenance: None,
            ctrl_hover: None,
            ctrl_pressed: None,
            ctrl_tracking_leave: false,
            ctrl_dib: None,
            ctrl_renderer,
            ctrl_brush,
            card_surface,
            card_sensitive: false,
            dock_bottom_right: false,
            surface_pool: Vec::new(),
            spotlight_pool: Vec::new(),
            active_cue: None,
            typewriter: None,
            scene: SceneStore::default(),
            capture_visible: false,
            registered_actions: OverlayActions::None,
            anchor_hooks: Vec::new(),
            anchor_dirty: false,
            factories,
        }));
        let raw_ptr = Box::into_raw(boxed_state);

        let hwnd = match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            coord_class,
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

        exclude_window_from_capture(hwnd);
        if let Ok(mut state) = (*raw_ptr).try_borrow_mut() {
            state.coord_hwnd = hwnd;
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
            ) {
                exclude_window_from_capture(ctrl_hwnd);
                state.ctrl_hwnd = ctrl_hwnd;
            }
            state.sync_diagnostic_hwnds();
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

unsafe extern "system" fn surface_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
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
                        if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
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
                        if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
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
                    if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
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
                        if let Ok(mut g) = state.shared.lock() {
                            g.cue = None;
                            g.scene_cmd = None;
                        }
                        let parent = state.coord_hwnd;
                        clear_all_overlay(parent, &mut state);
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

    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RefCell<WindowState> };
    if !state_ptr.is_null() {
        let cell = unsafe { &*state_ptr };
        match msg {
            WM_APP_UPDATE_CUE => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    let cue = state.shared.lock().ok().and_then(|g| g.cue.clone());
                    match cue {
                        Some(c) => {
                            let anim = TypewriterReveal::new(c.message.clone(), c.animate_typing);
                            let needs_tw = !anim.is_finished();
                            let actions = c.actions;
                            let items = cue_to_annotations(&c);
                            state.active_cue = Some(c);
                            state.dock_bottom_right = false;
                            state.typewriter = Some(anim);
                            state.scene.apply(
                                OverlaySceneCommand {
                                    mode: AnnotationMode::Replace,
                                    layer: "default".to_string(),
                                    items,
                                    ..Default::default()
                                },
                                Instant::now(),
                            );
                            state.sync_anchor_hooks();
                            sync_overlay_hotkeys(hwnd, &mut state, actions);
                            let _ = render_all(hwnd, &mut state, Instant::now());
                            unsafe {
                                if needs_tw {
                                    let _ = SetTimer(
                                        Some(hwnd),
                                        TIMER_TYPEWRITER_ID,
                                        TIMER_TYPEWRITER_MS,
                                        None,
                                    );
                                } else {
                                    let _ = KillTimer(Some(hwnd), TIMER_TYPEWRITER_ID);
                                }
                            }
                        }
                        None => clear_all_overlay(hwnd, &mut state),
                    }
                }
                return LRESULT(0);
            }
            WM_APP_APPLY_SCENE => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    let (cmd_opt, cue_opt) = state
                        .shared
                        .lock()
                        .ok()
                        .map(|mut g| (g.scene_cmd.take(), g.cue.clone()))
                        .unwrap_or((None, None));
                    if let Some(cmd) = cmd_opt {
                        let now = Instant::now();
                        if cmd.clear
                            && cmd.items.is_empty()
                            && cmd.spotlight.is_none()
                            && cmd.ids.is_empty()
                            && (cmd.layer.trim().is_empty() || cmd.layer.trim() == "default")
                        {
                            clear_all_overlay(hwnd, &mut state);
                        } else {
                            state.dock_bottom_right = true;
                            if let Some(c) = cue_opt {
                                let anim =
                                    TypewriterReveal::new(c.message.clone(), c.animate_typing);
                                let needs_tw = !anim.is_finished();
                                let actions = c.actions;
                                state.active_cue = Some(c);
                                state.typewriter = Some(anim);
                                sync_overlay_hotkeys(hwnd, &mut state, actions);
                                unsafe {
                                    if needs_tw {
                                        let _ = SetTimer(
                                            Some(hwnd),
                                            TIMER_TYPEWRITER_ID,
                                            TIMER_TYPEWRITER_MS,
                                            None,
                                        );
                                    } else {
                                        let _ = KillTimer(Some(hwnd), TIMER_TYPEWRITER_ID);
                                    }
                                }
                            } else if cmd.mode == AnnotationMode::Replace
                                && (cmd.layer.trim().is_empty() || cmd.layer.trim() == "default")
                                && !state
                                    .active_cue
                                    .as_ref()
                                    .is_some_and(|c| c.actions == OverlayActions::ConfirmYesNo)
                            {
                                state.active_cue = None;
                                state.typewriter = None;
                                unsafe {
                                    let _ = KillTimer(Some(hwnd), TIMER_TYPEWRITER_ID);
                                }
                                let next_actions =
                                    if !cmd.items.is_empty() || cmd.spotlight.is_some() {
                                        OverlayActions::Dismiss
                                    } else {
                                        OverlayActions::None
                                    };
                                sync_overlay_hotkeys(hwnd, &mut state, next_actions);
                            }
                            state.scene.apply(cmd, now);
                            state.sync_anchor_hooks();
                            let _ = render_all(hwnd, &mut state, now);
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_APP_CLEAR => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    clear_all_overlay(hwnd, &mut state);
                }
                return LRESULT(0);
            }
            WM_APP_SET_CAPTURE_VISIBLE => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    state.capture_visible = wparam.0 != 0;
                    state.apply_capture_affinity();
                    state.sync_diagnostic_hwnds();
                }
                return LRESULT(0);
            }
            WM_APP_ANCHOR_EVENT => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    let event = wparam.0 as u32;
                    let target_w = WindowId(lparam.0);
                    if event == EVENT_OBJECT_DESTROY && state.scene.remove_window(target_w) {
                        state.sync_anchor_hooks();
                        state.anchor_dirty = true;
                    } else if state.scene.anchored_windows().contains(&target_w) {
                        state.anchor_dirty = true;
                    }
                    if state.anchor_dirty {
                        unsafe {
                            let _ = SetTimer(
                                Some(hwnd),
                                TIMER_ANCHOR_ID,
                                TIMER_ANCHOR_DEBOUNCE_MS,
                                None,
                            );
                        }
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
                        if let Ok(mut g) = state.shared.lock() {
                            g.cue = None;
                            g.scene_cmd = None;
                        }
                        let cb = Arc::clone(&state.on_action);
                        clear_all_overlay(hwnd, &mut state);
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
                        // Fast path: typewriter ticks redraw ONLY the tiny card HWND, never shapes/SVGs/spotlights!
                        let has_freeform = state.surface_pool.iter().any(|s| s.shown)
                            || state.spotlight_pool.iter().any(|s| s.shown);
                        let primary_target = state.surface_pool.iter().find_map(|s| s.last_rect);
                        let _ = render_card_and_controls(&mut state, primary_target, has_freeform);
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
            WM_TIMER if wparam.0 == TIMER_ANIM_ID => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    let _ = render_all(hwnd, &mut state, Instant::now());
                }
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == TIMER_TTL_ID => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    let _ = render_all(hwnd, &mut state, Instant::now());
                }
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == TIMER_ANCHOR_ID => {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_ANCHOR_ID);
                }
                if let Ok(mut state) = cell.try_borrow_mut()
                    && state.anchor_dirty
                {
                    state.anchor_dirty = false;
                    let _ = render_all(hwnd, &mut state, Instant::now());
                }
                return LRESULT(0);
            }
            WM_CLOSE => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    clear_all_overlay(hwnd, &mut state);
                    state.destroy_all_child_hwnds();
                }
                unsafe {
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
                    let _ = KillTimer(Some(hwnd), TIMER_ANIM_ID);
                    let _ = KillTimer(Some(hwnd), TIMER_TTL_ID);
                    let _ = KillTimer(Some(hwnd), TIMER_ANCHOR_ID);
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
