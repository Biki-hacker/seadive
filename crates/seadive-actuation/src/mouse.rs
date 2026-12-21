//! Native OS-level mouse actuation via `SendInput` using multi-monitor virtual-desktop
//! absolute coordinates (`MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_ABSOLUTE`).

use std::mem::size_of;
use std::time::Duration;

use seadive_core::{
    DesktopError, ScreenPoint, WindowPoint, normalize_virtual_desktop_point,
    resolve_window_relative_point,
};
use seadive_windows::{HighResTimer, cursor_position, virtual_screen_bounds, window_bounds_state};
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

fn mouse_input(dx: i32, dy: i32, mouse_data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn abs_move_input(point: ScreenPoint) -> Result<INPUT, DesktopError> {
    let bounds = virtual_screen_bounds()?;
    let (nx, ny) = normalize_virtual_desktop_point(point, bounds)?;
    Ok(mouse_input(
        nx,
        ny,
        0,
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
    ))
}

fn dispatch_mouse(inputs: &[INPUT]) -> Result<(), DesktopError> {
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY: `inputs` is a contiguous slice of fully initialized `INPUT` structs.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        return Err(DesktopError::InputInjectionFailed {
            detail: format!("SendInput injected {sent} of {} mouse events", inputs.len()),
        });
    }
    Ok(())
}

/// Moves the OS pointer to physical virtual-desktop coordinate `point`.
pub fn move_to(point: ScreenPoint) -> Result<(), DesktopError> {
    dispatch_mouse(&[abs_move_input(point)?])
}

/// Moves the OS pointer to `point` and clicks `button` atomically via `SendInput`.
pub fn click_screen(point: ScreenPoint, button: MouseButton) -> Result<(), DesktopError> {
    let mv = abs_move_input(point)?;
    let (down, up) = button_flags(button);
    dispatch_mouse(&[mv, mouse_input(0, 0, 0, down), mouse_input(0, 0, 0, up)])
}

/// Double-clicks the left mouse button at `point` via `SendInput`.
pub fn double_click_screen(point: ScreenPoint) -> Result<(), DesktopError> {
    let mv = abs_move_input(point)?;
    dispatch_mouse(&[
        mv,
        mouse_input(0, 0, 0, MOUSEEVENTF_LEFTDOWN),
        mouse_input(0, 0, 0, MOUSEEVENTF_LEFTUP),
        mouse_input(0, 0, 0, MOUSEEVENTF_LEFTDOWN),
        mouse_input(0, 0, 0, MOUSEEVENTF_LEFTUP),
    ])
}

/// Presses or releases `button` at `point` (or the current cursor position when `None`).
pub fn mouse_button_state(
    point: Option<ScreenPoint>,
    button: MouseButton,
    down: bool,
) -> Result<(), DesktopError> {
    let (down_flag, up_flag) = button_flags(button);
    let flag = if down { down_flag } else { up_flag };
    match point {
        Some(pt) => {
            let mv = abs_move_input(pt)?;
            dispatch_mouse(&[mv, mouse_input(0, 0, 0, flag)])
        }
        None => {
            let _ = cursor_position()?;
            dispatch_mouse(&[mouse_input(0, 0, 0, flag)])
        }
    }
}

/// Holds `button` down across `points` (`points.len() >= 2`) via `SendInput`,
/// releasing the button cleanly even if an intermediate injection fails.
pub fn drag_path(points: &[ScreenPoint], button: MouseButton) -> Result<(), DesktopError> {
    if points.len() < 2 {
        return Err(DesktopError::InvalidCoordinates {
            reason: "drag path requires at least 2 points".to_string(),
        });
    }
    let bounds = virtual_screen_bounds()?;
    let mut normalized = Vec::with_capacity(points.len());
    for &pt in points {
        normalized.push((pt, normalize_virtual_desktop_point(pt, bounds)?));
    }

    let (down_flag, up_flag) = button_flags(button);
    let move_flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    let timer = HighResTimer::new();

    struct DragReleaseGuard {
        armed: bool,
        up_flag: MOUSE_EVENT_FLAGS,
    }
    impl Drop for DragReleaseGuard {
        fn drop(&mut self) {
            if self.armed {
                let _ = dispatch_mouse(&[mouse_input(0, 0, 0, self.up_flag)]);
            }
        }
    }

    let (_, (sx, sy)) = normalized[0];
    dispatch_mouse(&[
        mouse_input(sx, sy, 0, move_flags),
        mouse_input(0, 0, 0, down_flag),
    ])?;
    let mut release_guard = DragReleaseGuard {
        armed: true,
        up_flag,
    };
    timer.sleep(Duration::from_millis(8));

    let mut batch = Vec::with_capacity(8);
    let mut last_norm = (sx, sy);
    for seg in normalized.windows(2) {
        let (a, _) = seg[0];
        let (b, _) = seg[1];
        if a == b {
            continue;
        }
        let dx = f64::from(b.x) - f64::from(a.x);
        let dy = f64::from(b.y) - f64::from(a.y);
        let dist = dx.hypot(dy);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let steps = ((dist / 16.0).ceil() as usize).clamp(1, 24);
        let inv_steps = 1.0 / (steps as f64);
        for step in 1..=steps {
            let t = (step as f64) * inv_steps;
            #[allow(clippy::cast_possible_truncation)]
            let ipt = ScreenPoint {
                x: (f64::from(a.x) + dx * t).round() as i32,
                y: (f64::from(a.y) + dy * t).round() as i32,
            };
            let norm = normalize_virtual_desktop_point(ipt, bounds)?;
            if norm != last_norm {
                batch.push(mouse_input(norm.0, norm.1, 0, move_flags));
                last_norm = norm;
                // Pace small batches so WinUI 3 / Chromium ink pipelines do not coalesce away strokes.
                if batch.len() >= 4 {
                    dispatch_mouse(&batch)?;
                    batch.clear();
                    timer.sleep(Duration::from_millis(1));
                }
            }
        }
    }
    if !batch.is_empty() {
        dispatch_mouse(&batch)?;
    }

    timer.sleep(Duration::from_millis(8));
    release_guard.armed = false;
    dispatch_mouse(&[mouse_input(0, 0, 0, up_flag)])
}

/// Validates target window identity and bounds, then clicks the resolved screen coordinate.
pub fn click_window_point(point: WindowPoint, button: MouseButton) -> Result<(), DesktopError> {
    let (is_visible, is_minimized, rect) = window_bounds_state(point.window)?;
    if is_minimized || !is_visible {
        return Err(DesktopError::InvalidCoordinates {
            reason: format!("target window {} is minimized or hidden", point.window),
        });
    }
    let screen = resolve_window_relative_point(rect, point)?;
    click_screen(screen, button)
}

/// Scrolls horizontal and/or vertical wheel notches via `SendInput` at `point`
/// (or the current cursor position when `None`).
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
        events.push(abs_move_input(pt)?);
    }
    if delta_y != 0 {
        let raw = delta_y.saturating_mul(WHEEL_DELTA_NOTCH) as i16 as u16;
        events.push(mouse_input(0, 0, u32::from(raw), MOUSEEVENTF_WHEEL));
    }
    if delta_x != 0 {
        let raw = delta_x.saturating_mul(WHEEL_DELTA_NOTCH) as i16 as u16;
        events.push(mouse_input(0, 0, u32::from(raw), MOUSEEVENTF_HWHEEL));
    }
    dispatch_mouse(&events)
}

/// Scrolls the vertical wheel at `point` (`wheel_delta > 0` scrolls up, `< 0` scrolls down).
pub fn scroll_at(point: ScreenPoint, wheel_delta: i32) -> Result<(), DesktopError> {
    let mv = abs_move_input(point)?;
    let raw = wheel_delta as i16 as u16;
    dispatch_mouse(&[mv, mouse_input(0, 0, u32::from(raw), MOUSEEVENTF_WHEEL)])
}
