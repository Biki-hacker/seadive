//! Dedicated click-through virtual cursor overlay (`assets/cursor.png`) for Seadive actions.
//!
//! Renders Seadive's own pointer independently of the OS hardware cursor so the user's cursor
//! and Seadive's cursor never fight or control each other.

use std::cell::RefCell;
use std::ffi::c_void;
use std::io::Cursor;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use std::thread::JoinHandle;
use std::time::Instant;

use seadive_core::{DesktopError, ScreenPoint};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetMessageW, GetWindowLongPtrW, HWND_TOPMOST, KillTimer, PostMessageW, PostQuitMessage,
    RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow,
    WM_APP, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_NCDESTROY, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

const CURSOR_PNG: &[u8] = include_bytes!("../../../assets/cursor.png");
const CURSOR_DRAW_PX: usize = 32;
// Canvas padding around hotspot lets the click ripple ring expand without clipping.
const CANVAS_PX: i32 = 64;
const SPRITE_OFFSET_X: i32 = 24;
const SPRITE_OFFSET_Y: i32 = 24;
// Measured tip of `assets/cursor.png` (100x100) is at (17, 11).
const HOTSPOT_OFFSET_X: i32 = SPRITE_OFFSET_X + 5;
const HOTSPOT_OFFSET_Y: i32 = SPRITE_OFFSET_Y + 4;
const RIPPLE_DURATION_MS: f32 = 280.0;
const TIMER_ANIM_ID: usize = 1;
const TIMER_ANIM_MS: u32 = 16;

const WM_APP_MOVE: u32 = WM_APP + 21;
const WM_APP_PULSE: u32 = WM_APP + 22;
const WM_APP_HIDE: u32 = WM_APP + 23;

static LAST_CURSOR_POS: AtomicI64 = AtomicI64::new(i64::MIN);
static GLOBAL_CURSOR: OnceLock<Mutex<Option<AgentCursorHandle>>> = OnceLock::new();

fn pack_point(pt: ScreenPoint) -> i64 {
    ((i64::from(pt.x)) << 32) | (i64::from(pt.y as u32))
}

fn unpack_point(packed: i64) -> Option<ScreenPoint> {
    if packed == i64::MIN {
        return None;
    }
    Some(ScreenPoint {
        x: (packed >> 32) as i32,
        y: (packed & 0xFFFF_FFFF) as i32,
    })
}

/// Returns the last screen coordinate targeted by Seadive's virtual cursor.
#[must_use]
pub fn last_agent_cursor_pos() -> Option<ScreenPoint> {
    unpack_point(LAST_CURSOR_POS.load(Ordering::Acquire))
}

fn ensure_global_cursor<F>(f: F)
where
    F: FnOnce(&AgentCursorHandle),
{
    let slot = GLOBAL_CURSOR.get_or_init(|| Mutex::new(None));
    let Ok(mut guard) = slot.lock() else {
        return;
    };
    if guard.is_none() {
        *guard = AgentCursorHandle::spawn().ok();
    }
    if let Some(handle) = guard.as_ref() {
        f(handle);
    }
}

/// Moves Seadive's distinct `cursor.png` overlay smoothly to `pt` without moving the user's cursor.
pub fn move_agent_cursor(pt: ScreenPoint) {
    LAST_CURSOR_POS.store(pack_point(pt), Ordering::Release);
    ensure_global_cursor(|h| h.move_to(pt));
}

/// Moves Seadive's virtual cursor to `pt` and flashes a brief cyan click ripple.
pub fn pulse_agent_cursor(pt: ScreenPoint) {
    LAST_CURSOR_POS.store(pack_point(pt), Ordering::Release);
    ensure_global_cursor(|h| h.pulse_at(pt));
}

/// Hides Seadive's virtual cursor overlay (0% idle CPU) when tasks finish or abort.
pub fn hide_agent_cursor() {
    let Some(slot) = GLOBAL_CURSOR.get() else {
        return;
    };
    if let Ok(guard) = slot.lock()
        && let Some(handle) = guard.as_ref()
    {
        handle.hide();
    }
}

/// Destroys the global virtual cursor window cleanly during app shutdown.
pub fn shutdown_agent_cursor() {
    let Some(slot) = GLOBAL_CURSOR.get() else {
        return;
    };
    if let Ok(mut guard) = slot.lock() {
        guard.take();
    }
}

/// Decodes and bilinearly scales the embedded `cursor.png` into premultiplied BGRA pixels.
fn decode_cursor_sprite() -> Option<Vec<u8>> {
    let mut decoder = png::Decoder::new(Cursor::new(CURSOR_PNG));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let buf_len = reader.output_buffer_size()?;
    let mut raw = vec![0u8; buf_len];
    let info = reader.next_frame(&mut raw).ok()?;
    raw.truncate(info.buffer_size());

    let sw = info.width as usize;
    let sh = info.height as usize;
    let channels = match info.color_type {
        png::ColorType::Rgba => 4usize,
        png::ColorType::Rgb => 3usize,
        _ => return None,
    };
    if sw == 0 || sh == 0 || raw.len() < sw * sh * channels {
        return None;
    }

    let sample = |x: f32, y: f32| -> (f32, f32, f32, f32) {
        let x0 = (x.floor() as usize).min(sw - 1);
        let y0 = (y.floor() as usize).min(sh - 1);
        let x1 = (x0 + 1).min(sw - 1);
        let y1 = (y0 + 1).min(sh - 1);
        let fx = (x - x0 as f32).clamp(0.0, 1.0);
        let fy = (y - y0 as f32).clamp(0.0, 1.0);
        let px = |ix: usize, iy: usize| -> (f32, f32, f32, f32) {
            let base = (iy * sw + ix) * channels;
            let r = raw[base] as f32;
            let g = raw[base + 1] as f32;
            let b = raw[base + 2] as f32;
            let a = if channels == 4 {
                raw[base + 3] as f32
            } else {
                255.0
            };
            // Premultiply before bilinear filtering to avoid dark fringes on curved edges.
            let af = a / 255.0;
            (r * af, g * af, b * af, a)
        };
        let (r00, g00, b00, a00) = px(x0, y0);
        let (r10, g10, b10, a10) = px(x1, y0);
        let (r01, g01, b01, a01) = px(x0, y1);
        let (r11, g11, b11, a11) = px(x1, y1);
        let lerp = |u: f32, v: f32, t: f32| u + (v - u) * t;
        (
            lerp(lerp(r00, r10, fx), lerp(r01, r11, fx), fy),
            lerp(lerp(g00, g10, fx), lerp(g01, g11, fx), fy),
            lerp(lerp(b00, b10, fx), lerp(b01, b11, fx), fy),
            lerp(lerp(a00, a10, fx), lerp(a01, a11, fx), fy),
        )
    };

    let mut out = vec![0u8; CURSOR_DRAW_PX * CURSOR_DRAW_PX * 4];
    let scale_x = (sw.saturating_sub(1)) as f32 / (CURSOR_DRAW_PX.saturating_sub(1)) as f32;
    let scale_y = (sh.saturating_sub(1)) as f32 / (CURSOR_DRAW_PX.saturating_sub(1)) as f32;
    for dy in 0..CURSOR_DRAW_PX {
        for dx in 0..CURSOR_DRAW_PX {
            let (r, g, b, a) = sample(dx as f32 * scale_x, dy as f32 * scale_y);
            let idx = (dy * CURSOR_DRAW_PX + dx) * 4;
            out[idx] = b.round().clamp(0.0, 255.0) as u8;
            out[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            out[idx + 2] = r.round().clamp(0.0, 255.0) as u8;
            out[idx + 3] = a.round().clamp(0.0, 255.0) as u8;
        }
    }
    Some(out)
}

/// Thread-safe handle to Seadive's dedicated `cursor.png` layered overlay window.
pub struct AgentCursorHandle {
    hwnd_raw: isize,
    alive: std::sync::Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl AgentCursorHandle {
    pub fn spawn() -> Result<Self, DesktopError> {
        crate::dpi::enable_per_monitor_v2_dpi();
        let sprite = decode_cursor_sprite().ok_or_else(|| DesktopError::PlatformError {
            operation: "AgentCursorHandle::decode_cursor_sprite",
            detail: "failed decoding embedded assets/cursor.png".to_string(),
        })?;
        let alive = std::sync::Arc::new(AtomicBool::new(true));
        let worker_alive = std::sync::Arc::clone(&alive);
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<isize, DesktopError>>(1);
        let worker = std::thread::Builder::new()
            .name("seadive-agent-cursor".to_string())
            .spawn(move || run_cursor_thread(worker_alive, sprite, init_tx))
            .map_err(|err| DesktopError::PlatformError {
                operation: "AgentCursorHandle::spawn",
                detail: err.to_string(),
            })?;
        match init_rx.recv() {
            Ok(Ok(hwnd_raw)) => Ok(Self {
                hwnd_raw,
                alive,
                worker: Some(worker),
            }),
            Ok(Err(err)) => {
                let _ = worker.join();
                Err(err)
            }
            Err(_) => {
                let _ = worker.join();
                Err(DesktopError::PlatformError {
                    operation: "AgentCursorHandle::spawn",
                    detail: "seadive-agent-cursor thread exited before initializing HWND"
                        .to_string(),
                })
            }
        }
    }

    pub fn move_to(&self, pt: ScreenPoint) {
        if !self.alive.load(Ordering::Acquire) {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        // SAFETY: `hwnd` stays alive until `WM_NCDESTROY` clears `alive`.
        unsafe {
            let _ = PostMessageW(
                Some(hwnd),
                WM_APP_MOVE,
                WPARAM(pt.x as u32 as usize),
                LPARAM(pt.y as isize),
            );
        }
    }

    pub fn pulse_at(&self, pt: ScreenPoint) {
        if !self.alive.load(Ordering::Acquire) {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        // SAFETY: `hwnd` stays alive until `WM_NCDESTROY` clears `alive`.
        unsafe {
            let _ = PostMessageW(
                Some(hwnd),
                WM_APP_PULSE,
                WPARAM(pt.x as u32 as usize),
                LPARAM(pt.y as isize),
            );
        }
    }

    pub fn hide(&self) {
        if !self.alive.load(Ordering::Acquire) {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        // SAFETY: `hwnd` stays alive until `WM_NCDESTROY` clears `alive`.
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_APP_HIDE, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for AgentCursorHandle {
    fn drop(&mut self) {
        if self.alive.load(Ordering::Acquire) {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            // SAFETY: Requests clean teardown of our cursor thread before joining.
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct CursorDib {
    hdc: HDC,
    hbmp: HBITMAP,
    prev_bmp: HGDIOBJ,
    bits: *mut u8,
}

impl Drop for CursorDib {
    fn drop(&mut self) {
        // SAFETY: Restores previous bitmap, deletes owned DIB section and memory DC.
        unsafe {
            let _ = SelectObject(self.hdc, self.prev_bmp);
            let _ = DeleteObject(self.hbmp.into());
            let _ = DeleteDC(self.hdc);
        }
    }
}

struct CursorState {
    alive: std::sync::Arc<AtomicBool>,
    ncdestroy_freed: std::sync::Arc<AtomicBool>,
    sprite: Vec<u8>,
    dib: CursorDib,
    visible: bool,
    cur_x: f32,
    cur_y: f32,
    target_x: f32,
    target_y: f32,
    ripple_started: Option<Instant>,
    timer_running: bool,
}

fn create_dib() -> Option<CursorDib> {
    // SAFETY: Creates a top-down 32bpp BGRA DIB sized `CANVAS_PX x CANVAS_PX`.
    unsafe {
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: CANVAS_PX,
                biHeight: -CANVAS_PX,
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
        Some(CursorDib {
            hdc,
            hbmp,
            prev_bmp,
            bits: bits.cast::<u8>(),
        })
    }
}

fn render_cursor(hwnd: HWND, state: &mut CursorState) {
    let w = CANVAS_PX as usize;
    let h = CANVAS_PX as usize;
    let total_bytes = w * h * 4;
    // SAFETY: `state.dib.bits` points to `CANVAS_PX * CANVAS_PX * 4` writable DIB bytes.
    let buf = unsafe { std::slice::from_raw_parts_mut(state.dib.bits, total_bytes) };
    buf.fill(0);

    // Optional cyan click ripple ring centered on the cursor tip hotspot.
    if let Some(started) = state.ripple_started {
        let t = started.elapsed().as_secs_f32() * 1000.0 / RIPPLE_DURATION_MS;
        if t < 1.0 {
            let radius = 4.0 + t * 18.0;
            let ring_alpha = (1.0 - t) * 0.78;
            let hx = HOTSPOT_OFFSET_X as f32;
            let hy = HOTSPOT_OFFSET_Y as f32;
            for py in 0..h {
                for px in 0..w {
                    let dx = px as f32 - hx;
                    let dy = py as f32 - hy;
                    let dist = (dx * dx + dy * dy).sqrt();
                    let band = 1.0 - ((dist - radius).abs() / 2.2).clamp(0.0, 1.0);
                    if band > 0.01 {
                        let a = (band * ring_alpha).clamp(0.0, 1.0);
                        let i = (py * w + px) * 4;
                        // Premultiplied sky-cyan (#38BDF8)
                        buf[i] = (248.0 * a) as u8;
                        buf[i + 1] = (189.0 * a) as u8;
                        buf[i + 2] = (56.0 * a) as u8;
                        buf[i + 3] = (255.0 * a) as u8;
                    }
                }
            }
        } else {
            state.ripple_started = None;
        }
    }

    // Alpha-blend premultiplied `cursor.png` sprite over ripple.
    for sy in 0..CURSOR_DRAW_PX {
        let dy = SPRITE_OFFSET_Y as usize + sy;
        if dy >= h {
            continue;
        }
        for sx in 0..CURSOR_DRAW_PX {
            let dx = SPRITE_OFFSET_X as usize + sx;
            if dx >= w {
                continue;
            }
            let si = (sy * CURSOR_DRAW_PX + sx) * 4;
            let sa = state.sprite[si + 3];
            if sa == 0 {
                continue;
            }
            let inv = 255.0 - sa as f32;
            let di = (dy * w + dx) * 4;
            buf[di] = (state.sprite[si] as f32 + buf[di] as f32 * inv / 255.0).min(255.0) as u8;
            buf[di + 1] =
                (state.sprite[si + 1] as f32 + buf[di + 1] as f32 * inv / 255.0).min(255.0) as u8;
            buf[di + 2] =
                (state.sprite[si + 2] as f32 + buf[di + 2] as f32 * inv / 255.0).min(255.0) as u8;
            buf[di + 3] = (sa as f32 + buf[di + 3] as f32 * inv / 255.0).min(255.0) as u8;
        }
    }

    let wnd_pos = POINT {
        x: state.cur_x.round() as i32 - HOTSPOT_OFFSET_X,
        y: state.cur_y.round() as i32 - HOTSPOT_OFFSET_Y,
    };
    let wnd_size = SIZE {
        cx: CANVAS_PX,
        cy: CANVAS_PX,
    };
    let src_pt = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    // SAFETY: Standard layered window update from our owned DIB section.
    unsafe {
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&wnd_pos),
            Some(&wnd_size),
            Some(state.dib.hdc),
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        if !state.visible {
            state.visible = true;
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

fn ensure_timer(hwnd: HWND, state: &mut CursorState) {
    let moving =
        (state.cur_x - state.target_x).abs() > 0.6 || (state.cur_y - state.target_y).abs() > 0.6;
    let rippling = state.ripple_started.is_some();
    let want = state.visible && (moving || rippling);
    if want && !state.timer_running {
        // SAFETY: Starts timer owned by our cursor HWND.
        unsafe {
            let _ = SetTimer(Some(hwnd), TIMER_ANIM_ID, TIMER_ANIM_MS, None);
        }
        state.timer_running = true;
    } else if !want && state.timer_running {
        // SAFETY: Kills timer owned by our cursor HWND.
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_ANIM_ID);
        }
        state.timer_running = false;
    }
}

fn run_cursor_thread(
    alive: std::sync::Arc<AtomicBool>,
    sprite: Vec<u8>,
    init_tx: mpsc::SyncSender<Result<isize, DesktopError>>,
) {
    let Some(dib) = create_dib() else {
        alive.store(false, Ordering::Release);
        let _ = init_tx.send(Err(DesktopError::PlatformError {
            operation: "AgentCursor::create_dib",
            detail: "CreateDIBSection failed".to_string(),
        }));
        return;
    };
    // SAFETY: Isolated Win32 HWND message loop for Seadive's click-through virtual cursor.
    unsafe {
        let hinstance = match GetModuleHandleW(None) {
            Ok(m) => m,
            Err(err) => {
                alive.store(false, Ordering::Release);
                let _ = init_tx.send(Err(DesktopError::PlatformError {
                    operation: "AgentCursor::GetModuleHandleW",
                    detail: err.to_string(),
                }));
                return;
            }
        };
        let class_name = w!("SeadiveAgentCursorClass");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(cursor_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let ncdestroy_freed = std::sync::Arc::new(AtomicBool::new(false));
        let raw_ptr = Box::into_raw(Box::new(RefCell::new(CursorState {
            alive: std::sync::Arc::clone(&alive),
            ncdestroy_freed: std::sync::Arc::clone(&ncdestroy_freed),
            sprite,
            dib,
            visible: false,
            cur_x: 0.0,
            cur_y: 0.0,
            target_x: 0.0,
            target_y: 0.0,
            ripple_started: None,
            timer_running: false,
        })));
        let hwnd = match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class_name,
            w!("Seadive Agent Cursor"),
            WS_POPUP,
            0,
            0,
            CANVAS_PX,
            CANVAS_PX,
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
                    operation: "AgentCursor::CreateWindowExW",
                    detail: err.to_string(),
                }));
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
    }
}

unsafe extern "system" fn cursor_wndproc(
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

    // SAFETY: `GWLP_USERDATA` owns `*mut RefCell<CursorState>` from `WM_CREATE` until `WM_NCDESTROY`.
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RefCell<CursorState> };
    if !state_ptr.is_null() {
        let cell = unsafe { &*state_ptr };
        match msg {
            WM_APP_MOVE | WM_APP_PULSE => {
                let tx = (wparam.0 as u32 as i32) as f32;
                let ty = (lparam.0 as i32) as f32;
                if let Ok(mut state) = cell.try_borrow_mut() {
                    if !state.visible {
                        state.cur_x = tx;
                        state.cur_y = ty;
                    }
                    state.target_x = tx;
                    state.target_y = ty;
                    if msg == WM_APP_PULSE {
                        state.ripple_started = Some(Instant::now());
                    }
                    render_cursor(hwnd, &mut state);
                    ensure_timer(hwnd, &mut state);
                }
                return LRESULT(0);
            }
            WM_APP_HIDE => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    state.visible = false;
                    state.ripple_started = None;
                    ensure_timer(hwnd, &mut state);
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == TIMER_ANIM_ID => {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    let dx = state.target_x - state.cur_x;
                    let dy = state.target_y - state.cur_y;
                    if dx.abs() < 0.6 && dy.abs() < 0.6 {
                        state.cur_x = state.target_x;
                        state.cur_y = state.target_y;
                    } else {
                        state.cur_x += dx * 0.35;
                        state.cur_y += dy * 0.35;
                    }
                    render_cursor(hwnd, &mut state);
                    ensure_timer(hwnd, &mut state);
                }
                return LRESULT(0);
            }
            WM_CLOSE => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                unsafe {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_cursor_png_decodes_and_packs_coords() {
        let sprite = decode_cursor_sprite();
        assert!(sprite.is_some());
        let bytes = sprite.unwrap_or_default();
        assert_eq!(bytes.len(), CURSOR_DRAW_PX * CURSOR_DRAW_PX * 4);
        // Must contain visible opaque/semi-opaque pixels.
        assert!(bytes.chunks_exact(4).any(|px| px[3] > 200));

        let p = ScreenPoint { x: -120, y: 840 };
        assert_eq!(unpack_point(pack_point(p)), Some(p));
    }
}
