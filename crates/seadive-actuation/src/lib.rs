//! Validated Windows input injection and post-action verification.

pub mod keyboard;
pub mod mouse;
pub mod verify;

pub use keyboard::{Key, key_combo, key_state, press_key, type_text};
pub use mouse::{
    MouseButton, click_screen, click_window_point, double_click_screen, drag_path,
    mouse_button_state, move_to, scroll_at, scroll_notches,
};
pub use verify::{VerificationCondition, verify_condition, verify_until};
