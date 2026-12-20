//! Non-conflicting virtual mouse actuation using Seadive's distinct `cursor.png` overlay
//! and background `PostMessageW` dispatch so the user's physical OS cursor is never moved.

use std::time::Duration;

use seadive_core::{
    DesktopError, ScreenPoint, WindowPoint, normalize_virtual_desktop_point,
    resolve_window_relative_point,
};
use seadive_windows::{
    HighResTimer, inspect_window, last_agent_cursor_pos, move_agent_cursor, pulse_agent_cursor,
    virtual_screen_bounds,
};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    CWP_SKIPDISABLED, CWP_SKIPINVISIBLE, CWP_SKIPTRANSPARENT, ChildWindowFromPointEx,
    GetForegroundWindow, GetWindowThreadProcessId, PostMessageW, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WindowFromPoint,
};

const WHEEL_DELTA_NOTCH: i32 = 120;
const MK_LBUTTON: usize = 0x0001;
const MK_RBUTTON: usize = 0x0002;
const MK_MBUTTON: usize = 0x0010;

/// Mouse button for click and drag actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

const fn button_msgs(button: MouseButton) -> (u32, u32, usize) {
    match button {
        MouseButton::Left => (WM_LBUTTONDOWN, WM_LBUTTONUP, MK_LBUTTON),
        MouseButton::Right => (WM_RBUTTONDOWN, WM_RBUTTONUP, MK_RBUTTON),
        MouseButton::Middle => (WM_MBUTTONDOWN, WM_MBUTTONUP, MK_MBUTTON),
    }
}

fn validate_screen_point(point: ScreenPoint) -> Result<(), DesktopError> {
    let bounds = virtual_screen_bounds()?;
    let _ = normalize_virtual_desktop_point(point, bounds)?;
    Ok(())
}

fn pack_xy_lparam(x: i32, y: i32) -> LPARAM {
    LPARAM((((y as u16 as u32) << 16) | (x as u16 as u32)) as isize)
}

fn client_lparam(hwnd: HWND, point: ScreenPoint) -> LPARAM {
    let mut pt = POINT {
        x: point.x,
        y: point.y,
    };
    // SAFETY: `pt` is valid stack storage; `hwnd` was resolved via Win32 hit-testing.
    unsafe {
        let _ = ScreenToClient(hwnd, &mut pt);
    }
    pack_xy_lparam(pt.x, pt.y)
}

fn target_hwnd_at(point: ScreenPoint) -> Result<HWND, DesktopError> {
    // SAFETY: Standard Win32 hit-testing skipping invisible/disabled/transparent windows.
    let mut hwnd = unsafe {
        WindowFromPoint(POINT {
            x: point.x,
            y: point.y,
        })
    };
    if hwnd.0.is_null() {
        return Err(DesktopError::InputInjectionFailed {
            detail: format!("no target window found at ({}, {})", point.x, point.y),
        });
    }

    let own_pid = unsafe { GetCurrentProcessId() };
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == own_pid {
        let fg = unsafe { GetForegroundWindow() };
        if !fg.0.is_null() {
            let mut fg_pid = 0u32;
            unsafe {
                GetWindowThreadProcessId(fg, Some(&mut fg_pid));
            }
            if fg_pid != own_pid {
                hwnd = fg;
            }
        }
    }

    // Descend to the deepest child control receiving pointer input at `point`.
    let flags = CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT;
    for _ in 0..8 {
        let mut cpt = POINT {
            x: point.x,
            y: point.y,
        };
        unsafe {
            let _ = ScreenToClient(hwnd, &mut cpt);
        }
        let child = unsafe { ChildWindowFromPointEx(hwnd, cpt, flags) };
        if child.0.is_null() || child == hwnd {
            break;
        }
        hwnd = child;
    }
    Ok(hwnd)
}

fn post_msg(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Result<(), DesktopError> {
    // SAFETY: Posts standard mouse message to a validated target `HWND` without moving the user's cursor.
    unsafe { PostMessageW(Some(hwnd), msg, wparam, lparam) }.map_err(|err| {
        DesktopError::InputInjectionFailed {
            detail: format!(
                "PostMessageW(0x{msg:x}) failed (possible UIPI or closed window): {err}"
            ),
        }
    })
}

/// Moves Seadive's virtual `cursor.png` overlay to `point` without disturbing the user's cursor.
pub fn move_to(point: ScreenPoint) -> Result<(), DesktopError> {
    validate_screen_point(point)?;
    move_agent_cursor(point);
    Ok(())
}

/// Moves Seadive's virtual cursor and dispatches a background click without moving the user's cursor.
pub fn click_screen(point: ScreenPoint, button: MouseButton) -> Result<(), DesktopError> {
    validate_screen_point(point)?;
    let hwnd = target_hwnd_at(point)?;
    pulse_agent_cursor(point);
    let lp = client_lparam(hwnd, point);
    let (down_msg, up_msg, mk_flag) = button_msgs(button);
    post_msg(hwnd, WM_MOUSEMOVE, WPARAM(0), lp)?;
    post_msg(hwnd, down_msg, WPARAM(mk_flag), lp)?;
    post_msg(hwnd, up_msg, WPARAM(0), lp)
}

/// Double-clicks the left mouse button via background window messages at `point`.
pub fn double_click_screen(point: ScreenPoint) -> Result<(), DesktopError> {
    validate_screen_point(point)?;
    let hwnd = target_hwnd_at(point)?;
    pulse_agent_cursor(point);
    let lp = client_lparam(hwnd, point);
    post_msg(hwnd, WM_MOUSEMOVE, WPARAM(0), lp)?;
    post_msg(hwnd, WM_LBUTTONDOWN, WPARAM(MK_LBUTTON), lp)?;
    post_msg(hwnd, WM_LBUTTONUP, WPARAM(0), lp)?;
    post_msg(hwnd, WM_LBUTTONDBLCLK, WPARAM(MK_LBUTTON), lp)?;
    post_msg(hwnd, WM_LBUTTONUP, WPARAM(0), lp)
}

/// Presses or releases `button` at `point` (or Seadive's last virtual cursor coordinate).
pub fn mouse_button_state(
    point: Option<ScreenPoint>,
    button: MouseButton,
    down: bool,
) -> Result<(), DesktopError> {
    let target_pt =
        point
            .or_else(last_agent_cursor_pos)
            .ok_or_else(|| DesktopError::InvalidCoordinates {
                reason: "mouse_button_state requires a point before the agent cursor has moved"
                    .to_string(),
            })?;
    validate_screen_point(target_pt)?;
    let hwnd = target_hwnd_at(target_pt)?;
    if down {
        pulse_agent_cursor(target_pt);
    } else {
        move_agent_cursor(target_pt);
    }
    let lp = client_lparam(hwnd, target_pt);
    let (down_msg, up_msg, mk_flag) = button_msgs(button);
    if down {
        post_msg(hwnd, WM_MOUSEMOVE, WPARAM(0), lp)?;
        post_msg(hwnd, down_msg, WPARAM(mk_flag), lp)
    } else {
        post_msg(hwnd, up_msg, WPARAM(0), lp)
    }
}

/// Holds `button` down across `points` (`points.len() >= 2`) via background messages while moving
/// Seadive's virtual cursor along the path (leaving the user's physical cursor unbothered).
pub fn drag_path(points: &[ScreenPoint], button: MouseButton) -> Result<(), DesktopError> {
    if points.len() < 2 {
        return Err(DesktopError::InvalidCoordinates {
            reason: "drag path requires at least 2 points".to_string(),
        });
    }
    let bounds = virtual_screen_bounds()?;
    for &pt in points {
        let _ = normalize_virtual_desktop_point(pt, bounds)?;
    }

    let hwnd = target_hwnd_at(points[0])?;
    let (down_msg, up_msg, mk_flag) = button_msgs(button);
    let timer = HighResTimer::new();

    let start_lp = client_lparam(hwnd, points[0]);
    move_agent_cursor(points[0]);
    post_msg(hwnd, WM_MOUSEMOVE, WPARAM(0), start_lp)?;
    timer.sleep(Duration::from_millis(5));

    struct DragReleaseGuard {
        armed: bool,
        hwnd: HWND,
        last_lp: LPARAM,
        up_msg: u32,
    }
    impl Drop for DragReleaseGuard {
        fn drop(&mut self) {
            if self.armed {
                let _ = post_msg(self.hwnd, self.up_msg, WPARAM(0), self.last_lp);
            }
        }
    }

    post_msg(hwnd, down_msg, WPARAM(mk_flag), start_lp)?;
    let mut release_guard = DragReleaseGuard {
        armed: true,
        hwnd,
        last_lp: start_lp,
        up_msg,
    };
    timer.sleep(Duration::from_millis(4));

    let mut last_pt = points[0];
    for seg in points.windows(2) {
        let (a, b) = (seg[0], seg[1]);
        if a == b {
            continue;
        }
        let dx = f64::from(b.x) - f64::from(a.x);
        let dy = f64::from(b.y) - f64::from(a.y);
        let dist = dx.hypot(dy);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let steps = ((dist / 8.0).ceil() as usize).clamp(2, 64);
        let inv_steps = 1.0 / (steps as f64);
        for step in 1..=steps {
            let t = (step as f64) * inv_steps;
            #[allow(clippy::cast_possible_truncation)]
            let ix = (f64::from(a.x) + dx * t).round() as i32;
            #[allow(clippy::cast_possible_truncation)]
            let iy = (f64::from(a.y) + dy * t).round() as i32;
            let ipt = ScreenPoint { x: ix, y: iy };
            if ipt != last_pt {
                let lp = client_lparam(hwnd, ipt);
                post_msg(hwnd, WM_MOUSEMOVE, WPARAM(mk_flag), lp)?;
                move_agent_cursor(ipt);
                release_guard.last_lp = lp;
                last_pt = ipt;
                timer.sleep(Duration::from_millis(1));
            }
        }
    }

    let &end_pt = points
        .last()
        .ok_or_else(|| DesktopError::InvalidCoordinates {
            reason: "drag path missing end point".to_string(),
        })?;
    let end_lp = client_lparam(hwnd, end_pt);
    timer.sleep(Duration::from_millis(4));
    release_guard.armed = false;
    move_agent_cursor(end_pt);
    post_msg(hwnd, up_msg, WPARAM(0), end_lp)?;
    timer.sleep(Duration::from_millis(6));
    Ok(())
}

/// Validates target window identity and bounds, then clicks the resolved screen coordinate.
pub fn click_window_point(point: WindowPoint, button: MouseButton) -> Result<(), DesktopError> {
    let info = inspect_window(point.window)?;
    if info.is_minimized || !info.is_visible {
        return Err(DesktopError::InvalidCoordinates {
            reason: format!("target window {} is minimized or hidden", point.window),
        });
    }
    let screen = resolve_window_relative_point(info.rect, point)?;
    click_screen(screen, button)
}

/// Scrolls horizontal and/or vertical wheel notches via background messages at `point`
/// (or Seadive's last virtual cursor coordinate / foreground window center).
pub fn scroll_notches(
    point: Option<ScreenPoint>,
    delta_x: i32,
    delta_y: i32,
) -> Result<(), DesktopError> {
    if delta_x == 0 && delta_y == 0 {
        return Err(DesktopError::InputInjectionFailed {
            detail: "scroll requires non-zero delta_x or delta_y".to_string(),
        });
    }
    let target_pt = match point.or_else(last_agent_cursor_pos) {
        Some(pt) => {
            validate_screen_point(pt)?;
            pt
        }
        None => {
            let fg = unsafe { GetForegroundWindow() };
            if fg.0.is_null() {
                return Err(DesktopError::InputInjectionFailed {
                    detail: "no target window found for scroll".to_string(),
                });
            }
            let info = inspect_window(seadive_core::WindowId(fg.0 as isize))?;
            ScreenPoint {
                x: info.rect.left + info.rect.width() / 2,
                y: info.rect.top + info.rect.height() / 2,
            }
        }
    };
    let hwnd = target_hwnd_at(target_pt)?;
    pulse_agent_cursor(target_pt);
    // Win32 WM_MOUSEWHEEL / WM_MOUSEHWHEEL encode SCREEN coordinates in lParam.
    let lp = pack_xy_lparam(target_pt.x, target_pt.y);
    if delta_y != 0 {
        let raw = delta_y.saturating_mul(WHEEL_DELTA_NOTCH) as i16 as u16;
        post_msg(hwnd, WM_MOUSEWHEEL, WPARAM(usize::from(raw) << 16), lp)?;
    }
    if delta_x != 0 {
        let raw = delta_x.saturating_mul(WHEEL_DELTA_NOTCH) as i16 as u16;
        post_msg(hwnd, WM_MOUSEHWHEEL, WPARAM(usize::from(raw) << 16), lp)?;
    }
    Ok(())
}

/// Scrolls the vertical wheel at `point` (`wheel_delta > 0` scrolls up, `< 0` scrolls down).
pub fn scroll_at(point: ScreenPoint, wheel_delta: i32) -> Result<(), DesktopError> {
    validate_screen_point(point)?;
    let hwnd = target_hwnd_at(point)?;
    pulse_agent_cursor(point);
    let lp = pack_xy_lparam(point.x, point.y);
    let raw = wheel_delta as i16 as u16;
    post_msg(hwnd, WM_MOUSEWHEEL, WPARAM(usize::from(raw) << 16), lp)
}
