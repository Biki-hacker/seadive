use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::DesktopError;

/// Opaque native window handle identifier (platform-independent representation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WindowId(pub isize);

impl fmt::Display for WindowId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0x{:X}", self.0)
    }
}

/// Screen-space rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    /// Returns the horizontal width in pixels, clamped at zero.
    #[must_use]
    pub const fn width(self) -> i32 {
        let diff = self.right.saturating_sub(self.left);
        if diff > 0 { diff } else { 0 }
    }

    /// Returns the vertical height in pixels, clamped at zero.
    #[must_use]
    pub const fn height(self) -> i32 {
        let diff = self.bottom.saturating_sub(self.top);
        if diff > 0 { diff } else { 0 }
    }

    /// Returns `true` when the rectangle has positive width and height.
    #[must_use]
    pub const fn is_valid(self) -> bool {
        self.right > self.left && self.bottom > self.top
    }

    /// Returns the center screen point if the rectangle has positive area.
    #[must_use]
    pub const fn center(self) -> Option<ScreenPoint> {
        if !self.is_valid() {
            return None;
        }
        Some(ScreenPoint {
            x: (self.left as i64 + (self.right as i64 - self.left as i64) / 2) as i32,
            y: (self.top as i64 + (self.bottom as i64 - self.top as i64) / 2) as i32,
        })
    }

    /// Returns `true` if `(x, y)` lies inside `[left, right) x [top, bottom)`.
    #[must_use]
    pub const fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// Physical screen coordinates (may be negative on multi-monitor setups).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenPoint {
    pub x: i32,
    pub y: i32,
}

/// Window-relative coordinates anchored to a specific [`WindowId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowPoint {
    pub window: WindowId,
    pub x: i32,
    pub y: i32,
}

/// Bounding box of the full Windows virtual desktop across all monitors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VirtualScreenBounds {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// Raw BGRA8 pixel buffer captured from a window or monitor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub bgra_pixels: Vec<u8>,
}

impl CapturedFrame {
    /// Expected tightly-packed byte length (`width * height * 4`), returning `None` on overflow.
    #[must_use]
    pub const fn checked_expected_len(width: u32, height: u32) -> Option<usize> {
        match (width as usize).checked_mul(height as usize) {
            Some(pixels) => pixels.checked_mul(4),
            None => None,
        }
    }

    /// Expected tightly-packed byte length (`width * height * 4`).
    #[must_use]
    pub const fn expected_len(width: u32, height: u32) -> usize {
        (width as usize) * (height as usize) * 4
    }
}

/// Metadata describing a top-level desktop window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: WindowId,
    pub pid: u32,
    pub process_name: Option<String>,
    pub title: String,
    pub class_name: String,
    pub rect: Rect,
    pub client_rect: Rect,
    pub dpi: u32,
    pub is_visible: bool,
    pub is_minimized: bool,
    pub is_foreground: bool,
}

const fn default_ui_query_max_results() -> usize {
    32
}

/// Query filter for targeted UI Automation subtree lookups.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiQuery {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub automation_id: Option<String>,
    #[serde(default)]
    pub control_type: Option<i32>,
    #[serde(default = "default_ui_query_max_results")]
    pub max_results: usize,
}

impl Default for UiQuery {
    fn default() -> Self {
        Self {
            name: None,
            automation_id: None,
            control_type: None,
            max_results: default_ui_query_max_results(),
        }
    }
}

/// Compact metadata extracted for an accessible UI element.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UiElementInfo {
    pub runtime_id: Vec<i32>,
    pub name: String,
    pub automation_id: String,
    pub class_name: String,
    pub control_type: i32,
    pub control_type_name: String,
    pub bounding_rect: Rect,
    pub is_enabled: bool,
    pub is_offscreen: bool,
    pub has_keyboard_focus: bool,
    pub pid: u32,
    /// Current `Value.Value` string if exposed by the control (cached in same COM round-trip).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Current `Toggle.ToggleState` (`0`=Off, `1`=On, `2`=Indeterminate) if exposed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggle_state: Option<i32>,
    /// Current `SelectionItem.IsSelected` flag if exposed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_selected: Option<bool>,
    /// Current `ExpandCollapse.ExpandCollapseState` (`0`=Collapsed, `1`=Expanded, `2`=Partial, `3`=Leaf).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expand_collapse_state: Option<i32>,
    /// Tooltip/help text (`UIA_HelpTextPropertyId`) for unlabeled icon controls.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help_text: String,
    /// Keyboard shortcut (`UIA_AcceleratorKeyPropertyId`) exposed by the control.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub accelerator_key: String,
}

/// Bounded tree traversal node pairing an element with its depth from the window root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiTreeNode {
    pub element: UiElementInfo,
    pub depth: usize,
}

/// Stable target descriptor supporting stale-element re-resolution within a verified window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiTargetRef {
    pub window: WindowId,
    #[serde(default)]
    pub runtime_id: Vec<i32>,
    pub fallback_query: UiQuery,
}

/// Maps physical screen coordinates (including negative multi-monitor coordinates) into
/// `[0, 65535]` normalized `MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK` space.
pub fn normalize_virtual_desktop_point(
    point: ScreenPoint,
    bounds: VirtualScreenBounds,
) -> Result<(i32, i32), DesktopError> {
    if bounds.width <= 0 || bounds.height <= 0 {
        return Err(DesktopError::InvalidCoordinates {
            reason: format!(
                "invalid virtual screen dimensions {}x{}",
                bounds.width, bounds.height
            ),
        });
    }

    let right = i64::from(bounds.left) + i64::from(bounds.width);
    let bottom = i64::from(bounds.top) + i64::from(bounds.height);
    let px = i64::from(point.x);
    let py = i64::from(point.y);

    if px < i64::from(bounds.left) || px >= right || py < i64::from(bounds.top) || py >= bottom {
        return Err(DesktopError::InvalidCoordinates {
            reason: format!(
                "screen point ({}, {}) is outside virtual desktop [{}, {}) x [{}, {})",
                point.x, point.y, bounds.left, right, bounds.top, bottom
            ),
        });
    }

    let norm_x = if bounds.width == 1 {
        0
    } else {
        let span = i64::from(bounds.width - 1);
        (((px - i64::from(bounds.left)) * 65_535) + span / 2) / span
    };

    let norm_y = if bounds.height == 1 {
        0
    } else {
        let span = i64::from(bounds.height - 1);
        (((py - i64::from(bounds.top)) * 65_535) + span / 2) / span
    };

    Ok((norm_x as i32, norm_y as i32))
}

/// Converts validated window-relative coordinates into physical screen coordinates.
pub fn resolve_window_relative_point(
    window_rect: Rect,
    point: WindowPoint,
) -> Result<ScreenPoint, DesktopError> {
    if !window_rect.is_valid() {
        return Err(DesktopError::InvalidCoordinates {
            reason: format!("target window {} has empty bounding rect", point.window),
        });
    }
    if point.x < 0 || point.y < 0 {
        return Err(DesktopError::InvalidCoordinates {
            reason: format!(
                "window-relative point ({}, {}) must be non-negative",
                point.x, point.y
            ),
        });
    }

    let sx =
        window_rect
            .left
            .checked_add(point.x)
            .ok_or_else(|| DesktopError::InvalidCoordinates {
                reason: "x coordinate overflow".to_string(),
            })?;
    let sy =
        window_rect
            .top
            .checked_add(point.y)
            .ok_or_else(|| DesktopError::InvalidCoordinates {
                reason: "y coordinate overflow".to_string(),
            })?;

    if !window_rect.contains(sx, sy) {
        return Err(DesktopError::InvalidCoordinates {
            reason: format!(
                "resolved point ({sx}, {sy}) is outside window {} bounds ({}, {})..({}, {})",
                point.window,
                window_rect.left,
                window_rect.top,
                window_rect.right,
                window_rect.bottom
            ),
        });
    }

    Ok(ScreenPoint { x: sx, y: sy })
}

/// Scales logical 96-DPI pixels to physical pixels at `dpi`.
pub fn scale_for_dpi(logical_px: i32, dpi: u32) -> Result<i32, DesktopError> {
    if dpi == 0 {
        return Err(DesktopError::InvalidCoordinates {
            reason: "DPI must be non-zero".to_string(),
        });
    }
    let numerator = i64::from(logical_px) * i64::from(dpi);
    let scaled = if numerator >= 0 {
        (numerator + 48) / 96
    } else {
        (numerator - 48) / 96
    };
    i32::try_from(scaled).map_err(|_| DesktopError::InvalidCoordinates {
        reason: "scaled pixel value overflows i32".to_string(),
    })
}
