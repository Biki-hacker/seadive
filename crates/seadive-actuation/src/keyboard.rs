use std::mem::size_of;
use std::time::Duration;

use seadive_core::DesktopError;
use seadive_windows::{ClipboardSwapGuard, HighResTimer};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VIRTUAL_KEY,
    VK_ADD, VK_APPS, VK_BACK, VK_BROWSER_BACK, VK_BROWSER_FORWARD, VK_BROWSER_REFRESH, VK_CAPITAL,
    VK_CONTROL, VK_DECIMAL, VK_DELETE, VK_DIVIDE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_INSERT,
    VK_LEFT, VK_LWIN, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP,
    VK_MENU, VK_MULTIPLY, VK_NEXT, VK_NUMLOCK, VK_NUMPAD0, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4,
    VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PAUSE,
    VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SCROLL, VK_SHIFT,
    VK_SNAPSHOT, VK_SUBTRACT, VK_TAB, VK_UP, VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP,
};

const MAX_TYPE_CHARS: usize = 8192;
/// Minimum text length to prefer atomic clipboard swap (`Ctrl+V`) over per-char `KEYEVENTF_UNICODE`.
const CLIPBOARD_SWAP_MIN_CHARS: usize = 25;
/// Modern WinUI/Chromium input handlers resolve modifier state asynchronously; holding the chord
/// down briefly prevents key-up events from being queued before the target processes key-down.
const KEY_COMBO_DWELL: Duration = Duration::from_millis(15);

/// Typed keyboard keys supported for combinations, holds, navigation, media, and OEM keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Control,
    Shift,
    Alt,
    Win,
    Enter,
    Tab,
    Escape,
    Backspace,
    Space,
    Up,
    Down,
    Left,
    Right,
    Insert,
    Delete,
    Home,
    End,
    PageUp,
    PageDown,
    Function(u8),
    Ascii(char),
    Vk(u16),
}

impl Key {
    /// Parses a named key token (`ctrl`, `shift`, `up`, `delete`, `f1..f24`, `+`, `numpad5`, etc.).
    pub fn from_name(raw: &str) -> Result<Self, DesktopError> {
        let trimmed = raw.trim();
        if raw == " " {
            return Ok(Self::Space);
        }
        let bytes = trimmed.as_bytes();
        // Zero-alloc ASCII lowercase normalization on the stack (longest known token is 17 bytes).
        let mut stack_buf = [0u8; 24];
        let lower_str = if bytes.len() <= stack_buf.len() && bytes.is_ascii() {
            for (dst, &src) in stack_buf[..bytes.len()].iter_mut().zip(bytes) {
                *dst = src.to_ascii_lowercase();
            }
            std::str::from_utf8(&stack_buf[..bytes.len()]).unwrap_or("")
        } else {
            let mut chars = trimmed.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                return Ok(Self::Ascii(ch));
            }
            return Err(DesktopError::InputInjectionFailed {
                detail: format!("unknown key name `{raw}`"),
            });
        };
        let key = match lower_str {
            "ctrl" | "control" | "lctrl" => Self::Control,
            "rctrl" | "rcontrol" => Self::Vk(VK_RCONTROL.0),
            "shift" | "lshift" => Self::Shift,
            "rshift" => Self::Vk(VK_RSHIFT.0),
            "alt" | "lalt" | "menu" => Self::Alt,
            "ralt" | "altgr" => Self::Vk(VK_RMENU.0),
            "win" | "lwin" | "super" | "meta" => Self::Win,
            "rwin" => Self::Vk(VK_RWIN.0),
            "enter" | "return" => Self::Enter,
            "tab" => Self::Tab,
            "esc" | "escape" => Self::Escape,
            "backspace" | "back" => Self::Backspace,
            "space" | "spacebar" | " " => Self::Space,
            "up" | "arrowup" | "arrow_up" => Self::Up,
            "down" | "arrowdown" | "arrow_down" => Self::Down,
            "left" | "arrowleft" | "arrow_left" => Self::Left,
            "right" | "arrowright" | "arrow_right" => Self::Right,
            "ins" | "insert" => Self::Insert,
            "del" | "delete" => Self::Delete,
            "home" => Self::Home,
            "end" => Self::End,
            "pgup" | "pageup" | "page_up" => Self::PageUp,
            "pgdn" | "pagedown" | "page_down" => Self::PageDown,
            "capslock" | "caps_lock" => Self::Vk(VK_CAPITAL.0),
            "numlock" | "num_lock" => Self::Vk(VK_NUMLOCK.0),
            "scrolllock" | "scroll_lock" => Self::Vk(VK_SCROLL.0),
            "printscreen" | "prtsc" | "print_screen" | "snapshot" => Self::Vk(VK_SNAPSHOT.0),
            "pause" | "break" => Self::Vk(VK_PAUSE.0),
            "apps" | "contextmenu" | "context_menu" => Self::Vk(VK_APPS.0),
            "plus" | "+" | "=" | "equals" => Self::Vk(VK_OEM_PLUS.0),
            "minus" | "-" | "_" | "dash" => Self::Vk(VK_OEM_MINUS.0),
            "comma" | "," => Self::Vk(VK_OEM_COMMA.0),
            "period" | "dot" | "." => Self::Vk(VK_OEM_PERIOD.0),
            "semicolon" | ";" => Self::Vk(VK_OEM_1.0),
            "slash" | "/" => Self::Vk(VK_OEM_2.0),
            "backtick" | "grave" | "`" | "~" => Self::Vk(VK_OEM_3.0),
            "lbracket" | "[" => Self::Vk(VK_OEM_4.0),
            "backslash" | "\\" => Self::Vk(VK_OEM_5.0),
            "rbracket" | "]" => Self::Vk(VK_OEM_6.0),
            "quote" | "apostrophe" | "'" => Self::Vk(VK_OEM_7.0),
            "numadd" | "num_add" => Self::Vk(VK_ADD.0),
            "numsub" | "num_sub" => Self::Vk(VK_SUBTRACT.0),
            "nummul" | "num_mul" => Self::Vk(VK_MULTIPLY.0),
            "numdiv" | "num_div" => Self::Vk(VK_DIVIDE.0),
            "numdec" | "num_dec" => Self::Vk(VK_DECIMAL.0),
            "mute" | "volume_mute" => Self::Vk(VK_VOLUME_MUTE.0),
            "volume_down" | "vol_down" => Self::Vk(VK_VOLUME_DOWN.0),
            "volume_up" | "vol_up" => Self::Vk(VK_VOLUME_UP.0),
            "next_track" | "media_next" => Self::Vk(VK_MEDIA_NEXT_TRACK.0),
            "prev_track" | "media_prev" => Self::Vk(VK_MEDIA_PREV_TRACK.0),
            "media_stop" => Self::Vk(VK_MEDIA_STOP.0),
            "play_pause" | "media_play_pause" => Self::Vk(VK_MEDIA_PLAY_PAUSE.0),
            "browser_back" => Self::Vk(VK_BROWSER_BACK.0),
            "browser_forward" => Self::Vk(VK_BROWSER_FORWARD.0),
            "browser_refresh" => Self::Vk(VK_BROWSER_REFRESH.0),
            other => {
                if let Some(num) = other.strip_prefix('f')
                    && let Ok(idx) = num.parse::<u8>()
                {
                    return Ok(Self::Function(idx));
                }
                if let Some(digit) = other
                    .strip_prefix("numpad")
                    .or_else(|| other.strip_prefix("num"))
                    && digit.len() == 1
                    && let Some(d @ b'0'..=b'9') = digit.as_bytes().first().copied()
                {
                    return Ok(Self::Vk(VK_NUMPAD0.0 + u16::from(d - b'0')));
                }
                let mut chars = trimmed.chars();
                if let (Some(ch), None) = (chars.next(), chars.next()) {
                    return Ok(Self::Ascii(ch));
                }
                return Err(DesktopError::InputInjectionFailed {
                    detail: format!("unknown key name `{raw}`"),
                });
            }
        };
        Ok(key)
    }

    fn to_virtual_key(self) -> Result<VIRTUAL_KEY, DesktopError> {
        match self {
            Self::Control => Ok(VK_CONTROL),
            Self::Shift => Ok(VK_SHIFT),
            Self::Alt => Ok(VK_MENU),
            Self::Win => Ok(VK_LWIN),
            Self::Enter => Ok(VK_RETURN),
            Self::Tab => Ok(VK_TAB),
            Self::Escape => Ok(VK_ESCAPE),
            Self::Backspace => Ok(VK_BACK),
            Self::Space => Ok(VIRTUAL_KEY(0x20)),
            Self::Up => Ok(VK_UP),
            Self::Down => Ok(VK_DOWN),
            Self::Left => Ok(VK_LEFT),
            Self::Right => Ok(VK_RIGHT),
            Self::Insert => Ok(VK_INSERT),
            Self::Delete => Ok(VK_DELETE),
            Self::Home => Ok(VK_HOME),
            Self::End => Ok(VK_END),
            Self::PageUp => Ok(VK_PRIOR),
            Self::PageDown => Ok(VK_NEXT),
            Self::Function(n @ 1..=24) => Ok(VIRTUAL_KEY(0x70 + u16::from(n - 1))),
            Self::Function(n) => Err(DesktopError::InputInjectionFailed {
                detail: format!("invalid function key F{n}; expected F1..=F24"),
            }),
            Self::Ascii(ch) => match ch.to_ascii_uppercase() {
                c @ ('0'..='9' | 'A'..='Z') => Ok(VIRTUAL_KEY(u16::from(c as u8))),
                '+' | '=' => Ok(VK_OEM_PLUS),
                '-' | '_' => Ok(VK_OEM_MINUS),
                ',' => Ok(VK_OEM_COMMA),
                '.' => Ok(VK_OEM_PERIOD),
                ';' => Ok(VK_OEM_1),
                '/' => Ok(VK_OEM_2),
                '`' | '~' => Ok(VK_OEM_3),
                '[' => Ok(VK_OEM_4),
                '\\' => Ok(VK_OEM_5),
                ']' => Ok(VK_OEM_6),
                '\'' => Ok(VK_OEM_7),
                other => Err(DesktopError::InputInjectionFailed {
                    detail: format!(
                        "unsupported ASCII virtual key `{other}`; use `type_text` for arbitrary characters"
                    ),
                }),
            },
            Self::Vk(code) if code != 0 => Ok(VIRTUAL_KEY(code)),
            Self::Vk(_) => Err(DesktopError::InputInjectionFailed {
                detail: "virtual key code must be non-zero".to_string(),
            }),
        }
    }
}

fn is_extended_vk(vk: VIRTUAL_KEY) -> bool {
    matches!(
        vk,
        VK_RCONTROL
            | VK_RMENU
            | VK_LWIN
            | VK_RWIN
            | VK_APPS
            | VK_INSERT
            | VK_DELETE
            | VK_HOME
            | VK_END
            | VK_PRIOR
            | VK_NEXT
            | VK_LEFT
            | VK_UP
            | VK_RIGHT
            | VK_DOWN
            | VK_NUMLOCK
            | VK_SNAPSHOT
            | VK_DIVIDE
    )
}

fn dispatch_keyboard(inputs: &[INPUT]) -> Result<(), DesktopError> {
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY: `inputs` is a contiguous slice of properly initialized `INPUT` structs.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        return Err(DesktopError::InputInjectionFailed {
            detail: format!(
                "SendInput injected {sent} of {} keyboard events",
                inputs.len()
            ),
        });
    }
    Ok(())
}

fn vk_input(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let ext = if is_extended_vk(vk) {
        KEYEVENTF_EXTENDEDKEY
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    // Populate hardware scancode so DirectInput, VMs, games, and raw-input hooks accept the event.
    // SAFETY: Pure keyboard layout lookup with no pointer arguments.
    let scan = unsafe { MapVirtualKeyW(u32::from(vk.0), MAPVK_VK_TO_VSC) } as u16;
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags | ext,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn unicode_input(code_unit: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: code_unit,
                dwFlags: flags | KEYEVENTF_UNICODE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

const STACK_KEY_COMBO_CAP: usize = 8;

/// Presses and releases a single [`Key`].
pub fn press_key(key: Key) -> Result<(), DesktopError> {
    key_combo(&[key])
}

fn send_vk_batch(vks: &[VIRTUAL_KEY], keyup: bool, reversed: bool) -> Result<(), DesktopError> {
    if vks.is_empty() {
        return Ok(());
    }
    let flags = if keyup {
        KEYEVENTF_KEYUP
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    if vks.len() <= STACK_KEY_COMBO_CAP {
        // SAFETY: `INPUT` is a plain Win32 C union; zero-initialization is valid and slots `0..vks.len()` are written before `SendInput`.
        let mut buf = [unsafe { std::mem::zeroed::<INPUT>() }; STACK_KEY_COMBO_CAP];
        for (idx, &vk) in vks.iter().enumerate() {
            let slot = if reversed { vks.len() - 1 - idx } else { idx };
            buf[slot] = vk_input(vk, flags);
        }
        return dispatch_keyboard(&buf[..vks.len()]);
    }
    let mut events = Vec::with_capacity(vks.len());
    if reversed {
        for &vk in vks.iter().rev() {
            events.push(vk_input(vk, flags));
        }
    } else {
        for &vk in vks {
            events.push(vk_input(vk, flags));
        }
    }
    dispatch_keyboard(&events)
}

/// Guarantees held virtual keys are always released in reverse order if a chord exits early.
struct KeyReleaseGuard<'a> {
    vks: &'a [VIRTUAL_KEY],
    armed: bool,
}

impl Drop for KeyReleaseGuard<'_> {
    fn drop(&mut self) {
        if self.armed && !self.vks.is_empty() {
            let _ = send_vk_batch(self.vks, true, true);
        }
    }
}

fn send_vk_events(vks: &[VIRTUAL_KEY], emit_down: bool, emit_up: bool) -> Result<(), DesktopError> {
    // Single non-chord taps need no modifier dwell and can be injected atomically in one `SendInput`.
    if emit_down && emit_up && vks.len() == 1 {
        let vk = vks[0];
        return dispatch_keyboard(&[
            vk_input(vk, KEYBD_EVENT_FLAGS(0)),
            vk_input(vk, KEYEVENTF_KEYUP),
        ]);
    }
    let mut guard = KeyReleaseGuard { vks, armed: false };
    if emit_down {
        guard.armed = emit_up;
        send_vk_batch(vks, false, false)?;
    }
    if emit_up {
        if emit_down && !vks.is_empty() {
            thread_local! {
                static COMBO_TIMER: HighResTimer = HighResTimer::new();
            }
            COMBO_TIMER.with(|t| t.sleep(KEY_COMBO_DWELL));
        }
        guard.armed = false;
        send_vk_batch(vks, true, true)?;
    }
    Ok(())
}

fn dispatch_keys(keys: &[Key], emit_down: bool, emit_up: bool) -> Result<(), DesktopError> {
    if keys.is_empty() {
        return Err(DesktopError::InputInjectionFailed {
            detail: "key list must contain at least one key".to_string(),
        });
    }
    if keys.len() <= STACK_KEY_COMBO_CAP {
        let mut vks = [VIRTUAL_KEY(0); STACK_KEY_COMBO_CAP];
        for (slot, k) in vks.iter_mut().zip(keys) {
            *slot = k.to_virtual_key()?;
        }
        return send_vk_events(&vks[..keys.len()], emit_down, emit_up);
    }
    let vks: Vec<VIRTUAL_KEY> = keys
        .iter()
        .map(|k| k.to_virtual_key())
        .collect::<Result<_, _>>()?;
    send_vk_events(&vks, emit_down, emit_up)
}

/// Presses `keys` in order, holds briefly for WinUI/Chromium async input processing, and
/// releases them in reverse order (guarded by RAII so modifiers cannot stick on abort/error).
pub fn key_combo(keys: &[Key]) -> Result<(), DesktopError> {
    dispatch_keys(keys, true, true)
}

/// Presses (`down = true`) or releases (`down = false`) `keys` without releasing/re-pressing.
pub fn key_state(keys: &[Key], down: bool) -> Result<(), DesktopError> {
    dispatch_keys(keys, down, !down)
}

fn should_use_clipboard_swap(text: &str) -> bool {
    let chars = text.chars().count();
    if chars < CLIPBOARD_SWAP_MIN_CHARS {
        return false;
    }
    if text.chars().any(|c| matches!(c, '\0' | '\t' | '\r' | '\n')) {
        return false;
    }
    // Avoid putting apparent secret tokens/keys onto the shared clipboard even transiently.
    let lower = text.to_ascii_lowercase();
    !(lower.contains("sk-")
        || lower.contains("bearer ")
        || lower.contains("password")
        || lower.contains("secret")
        || lower.contains("token"))
}

/// Injects Unicode text into the currently focused control.
///
/// Uses an atomic clipboard swap (`save -> CF_UNICODETEXT -> Ctrl+V -> restore`) for longer
/// non-sensitive single-line text so Electron/Word/Chrome do not drop characters or trigger IME
/// churn, falling back cleanly to chunked `KEYEVENTF_UNICODE` otherwise.
pub fn type_text(text: &str) -> Result<(), DesktopError> {
    if text.is_empty() {
        return Ok(());
    }
    if text.len() > MAX_TYPE_CHARS {
        let char_count = text.chars().count();
        if char_count > MAX_TYPE_CHARS {
            return Err(DesktopError::InputInjectionFailed {
                detail: format!(
                    "text length {char_count} exceeds max batch limit {MAX_TYPE_CHARS}"
                ),
            });
        }
    }

    if should_use_clipboard_swap(text)
        && let Ok(swap) = ClipboardSwapGuard::swap_temporary(text)
    {
        let paste_res = key_combo(&[Key::Control, Key::Ascii('v')]);
        // Brief settle so the target app reads `CF_UNICODETEXT` before the previous clipboard is restored.
        thread_local! {
            static PASTE_TIMER: HighResTimer = HighResTimer::new();
        }
        PASTE_TIMER.with(|t| t.sleep(Duration::from_millis(25)));
        swap.restore();
        if paste_res.is_ok() {
            return Ok(());
        }
    }

    // Send bounded chunks (<= 128 UTF-16 code units = 256 INPUT events) without splitting surrogate pairs.
    const MAX_EVENTS_PER_BATCH: usize = 256;
    let mut events = Vec::with_capacity(MAX_EVENTS_PER_BATCH);
    let mut utf16_pair = [0u16; 2];
    for ch in text.chars() {
        let encoded = ch.encode_utf16(&mut utf16_pair);
        if events.len() + encoded.len() * 2 > MAX_EVENTS_PER_BATCH {
            dispatch_keyboard(&events)?;
            events.clear();
        }
        for &unit in &*encoded {
            events.push(unicode_input(unit, KEYBD_EVENT_FLAGS(0)));
            events.push(unicode_input(unit, KEYEVENTF_KEYUP));
        }
    }
    if !events.is_empty() {
        dispatch_keyboard(&events)?;
    }
    Ok(())
}
