use std::mem::size_of;
use std::time::Duration;

use seadive_core::{
    DesktopError, ScreenPoint, WindowPoint, normalize_virtual_desktop_point,
    resolve_window_relative_point,
};
use seadive_windows::{HighResTimer, inspect_window, virtual_screen_bounds};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput,
};

const WHEEL_DELTA_NOTCH: i32 = 120;

/// Mouse button for click and drag actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

const fn button_flags(button: MouseButton) -> (MOUSE_EVENT_FLAGS, MOUSE_EVENT_FLAGS) {
    match button {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    }
}

fn dispatch_mouse(inputs: &[INPUT]) -> Result<(), DesktopError> {
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY: `inputs` is a non-empty contiguous slice of properly initialized `INPUT` structs.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        return Err(DesktopError::InputInjectionFailed {
            detail: format!(
                "SendInput injected {sent} of {} mouse events (possible UIPI or desktop lock)",
                inputs.len()
            ),
        });
    }
    Ok(())
}

fn abs_mouse_input(norm_x: i32, norm_y: i32, flags: MOUSE_EVENT_FLAGS, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: norm_x,
                dy: norm_y,
                mouseData: data,
                dwFlags: flags | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn rel_mouse_input(flags: MOUSE_EVENT_FLAGS, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Moves the mouse cursor to a validated virtual-desktop screen coordinate.
pub fn move_to(point: ScreenPoint) -> Result<(), DesktopError> {
    let bounds = virtual_screen_bounds()?;
    let (nx, ny) = normalize_virtual_desktop_point(point, bounds)?;
    dispatch_mouse(&[abs_mouse_input(nx, ny, MOUSEEVENTF_MOVE, 0)])
}

/// Moves to and clicks `button` at a validated virtual-desktop screen coordinate.
pub fn click_screen(point: ScreenPoint, button: MouseButton) -> Result<(), DesktopError> {
    let bounds = virtual_screen_bounds()?;
    let (nx, ny) = normalize_virtual_desktop_point(point, bounds)?;
    let (down, up) = button_flags(button);
    dispatch_mouse(&[
        abs_mouse_input(nx, ny, MOUSEEVENTF_MOVE, 0),
        abs_mouse_input(nx, ny, down, 0),
        abs_mouse_input(nx, ny, up, 0),
    ])
}

/// Double-clicks the left mouse button at a validated screen coordinate.
pub fn double_click_screen(point: ScreenPoint) -> Result<(), DesktopError> {
    let bounds = virtual_screen_bounds()?;
    let (nx, ny) = normalize_virtual_desktop_point(point, bounds)?;
    dispatch_mouse(&[
        abs_mouse_input(nx, ny, MOUSEEVENTF_MOVE, 0),
        abs_mouse_input(nx, ny, MOUSEEVENTF_LEFTDOWN, 0),
        abs_mouse_input(nx, ny, MOUSEEVENTF_LEFTUP, 0),
        abs_mouse_input(nx, ny, MOUSEEVENTF_LEFTDOWN, 0),
        abs_mouse_input(nx, ny, MOUSEEVENTF_LEFTUP, 0),
    ])
}

/// Presses or releases `button`, optionally moving to `point` first.
pub fn mouse_button_state(
    point: Option<ScreenPoint>,
    button: MouseButton,
    down: bool,
) -> Result<(), DesktopError> {
    let (down_flag, up_flag) = button_flags(button);
    let flag = if down { down_flag } else { up_flag };
    if let Some(pt) = point {
        let bounds = virtual_screen_bounds()?;
        let (nx, ny) = normalize_virtual_desktop_point(pt, bounds)?;
        dispatch_mouse(&[
            abs_mouse_input(nx, ny, MOUSEEVENTF_MOVE, 0),
            abs_mouse_input(nx, ny, flag, 0),
        ])
    } else {
        dispatch_mouse(&[rel_mouse_input(flag, 0)])
    }
}

/// Holds `button` down across `points` (`points.len() >= 2`) with smooth pointer interpolation.
pub fn drag_path(points: &[ScreenPoint], button: MouseButton) -> Result<(), DesktopError> {
    if points.len() < 2 {
        return Err(DesktopError::InvalidCoordinates {
            reason: "drag path requires at least 2 points".to_string(),
        });
    }
    let bounds = virtual_screen_bounds()?;
    // Pre-validate every waypoint up front so out-of-bounds paths never partially inject input.
    let mut normalized = Vec::with_capacity(points.len());
    for &pt in points {
        normalized.push(normalize_virtual_desktop_point(pt, bounds)?);
    }

    let timer = HighResTimer::new();
    let (down_flag, up_flag) = button_flags(button);
    let (sx, sy) = normalized[0];
    // Move and settle briefly before pressing down so WinUI Ink / HTML5 canvas PointerEvents
    // latch the exact start coordinates without coalescing from the prior cursor location.
    dispatch_mouse(&[abs_mouse_input(sx, sy, MOUSEEVENTF_MOVE, 0)])?;
    timer.sleep(Duration::from_millis(5));
    struct DragReleaseGuard {
        armed: bool,
        ex: i32,
        ey: i32,
        up_flag: MOUSE_EVENT_FLAGS,
    }
    impl Drop for DragReleaseGuard {
        fn drop(&mut self) {
            if self.armed {
                let _ = dispatch_mouse(&[abs_mouse_input(self.ex, self.ey, self.up_flag, 0)]);
            }
        }
    }

    dispatch_mouse(&[abs_mouse_input(sx, sy, down_flag, 0)])?;
    let mut release_guard = DragReleaseGuard {
        armed: true,
        ex: sx,
        ey: sy,
        up_flag,
    };
    timer.sleep(Duration::from_millis(4));

    let mut prev_norm = (sx, sy);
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
            let norm = normalize_virtual_desktop_point(ScreenPoint { x: ix, y: iy }, bounds)?;
            if norm != prev_norm {
                dispatch_mouse(&[abs_mouse_input(norm.0, norm.1, MOUSEEVENTF_MOVE, 0)])?;
                prev_norm = norm;
                release_guard.ex = norm.0;
                release_guard.ey = norm.1;
                timer.sleep(Duration::from_millis(1));
            }
        }
    }

    let &(ex, ey) = normalized
        .last()
        .ok_or_else(|| DesktopError::InvalidCoordinates {
            reason: "drag path missing end point".to_string(),
        })?;
    timer.sleep(Duration::from_millis(4));
    release_guard.armed = false;
    dispatch_mouse(&[abs_mouse_input(ex, ey, up_flag, 0)])?;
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

/// Scrolls horizontal and/or vertical wheel notches, optionally moving to `point` first.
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
    let mut events = Vec::with_capacity(3);
    if let Some(pt) = point {
        let bounds = virtual_screen_bounds()?;
        let (nx, ny) = normalize_virtual_desktop_point(pt, bounds)?;
        events.push(abs_mouse_input(nx, ny, MOUSEEVENTF_MOVE, 0));
    }
    if delta_y != 0 {
        let raw = delta_y.saturating_mul(WHEEL_DELTA_NOTCH);
        events.push(rel_mouse_input(MOUSEEVENTF_WHEEL, raw as u32));
    }
    if delta_x != 0 {
        let raw = delta_x.saturating_mul(WHEEL_DELTA_NOTCH);
        events.push(rel_mouse_input(MOUSEEVENTF_HWHEEL, raw as u32));
    }
    dispatch_mouse(&events)
}

/// Scrolls the vertical wheel at `point` (`wheel_delta > 0` scrolls up, `< 0` scrolls down).
pub fn scroll_at(point: ScreenPoint, wheel_delta: i32) -> Result<(), DesktopError> {
    let bounds = virtual_screen_bounds()?;
    let (nx, ny) = normalize_virtual_desktop_point(point, bounds)?;
    dispatch_mouse(&[
        abs_mouse_input(nx, ny, MOUSEEVENTF_MOVE, 0),
        rel_mouse_input(MOUSEEVENTF_WHEEL, wheel_delta as u32),
    ])
}
