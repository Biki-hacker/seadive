#![forbid(unsafe_code)]
//! Observation models and frame-difference detection for Seadive.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use seadive_capture::{capture_primary_monitor_shared, capture_window_shared};
use seadive_core::{
    CapturedFrame, DesktopError, Rect, UiElementInfo, UiTreeNode, WindowId, WindowInfo,
};
use seadive_windows::{UiaClient, active_window, enumerate_windows, inspect_window};
use serde::{Deserialize, Serialize};

const MAX_OBSERVED_WINDOWS: usize = 24;

/// Difference summary comparing two captured BGRA8 frames.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FrameDiff {
    pub dimension_changed: bool,
    pub changed_pixels: usize,
    pub total_pixels: usize,
    pub change_ratio: f64,
}

/// Computes per-pixel difference statistics between `prev` and `next`.
#[must_use]
pub fn compute_frame_diff(prev: &CapturedFrame, next: &CapturedFrame) -> FrameDiff {
    compute_frame_diff_bbox(prev, next).0
}

/// Computes per-pixel difference statistics plus the tight local bounding box of changed pixels.
#[must_use]
pub fn compute_frame_diff_bbox(
    prev: &CapturedFrame,
    next: &CapturedFrame,
) -> (FrameDiff, Option<Rect>) {
    let expected_len = CapturedFrame::checked_expected_len(next.width, next.height);
    if prev.width != next.width
        || prev.height != next.height
        || prev.bgra_pixels.len() != next.bgra_pixels.len()
        || expected_len != Some(next.bgra_pixels.len())
    {
        let total_pixels = (next.width as usize).saturating_mul(next.height as usize);
        let full = (next.width > 0 && next.height > 0).then_some(Rect {
            left: 0,
            top: 0,
            right: next.width as i32,
            bottom: next.height as i32,
        });
        return (
            FrameDiff {
                dimension_changed: true,
                changed_pixels: total_pixels,
                total_pixels,
                change_ratio: 1.0,
            },
            full,
        );
    }

    let total_pixels = (next.width as usize).saturating_mul(next.height as usize);
    if total_pixels == 0 {
        return (
            FrameDiff {
                dimension_changed: false,
                changed_pixels: 0,
                total_pixels: 0,
                change_ratio: 0.0,
            },
            None,
        );
    }

    let w = next.width as usize;
    let h = next.height as usize;
    let mut changed_pixels = 0usize;
    let mut min_x = usize::MAX;
    let mut min_y = usize::MAX;
    let mut max_x = 0usize;
    let mut max_y = 0usize;

    for y in 0..h {
        let row_off = y * w * 4;
        let prev_row = &prev.bgra_pixels[row_off..row_off + w * 4];
        let next_row = &next.bgra_pixels[row_off..row_off + w * 4];
        if prev_row == next_row {
            continue;
        }
        for (x, (a, b)) in prev_row
            .chunks_exact(4)
            .zip(next_row.chunks_exact(4))
            .enumerate()
        {
            if a != b {
                changed_pixels += 1;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }

    let bbox = (changed_pixels > 0).then_some(Rect {
        left: min_x as i32,
        top: min_y as i32,
        right: (max_x + 1) as i32,
        bottom: (max_y + 1) as i32,
    });

    (
        FrameDiff {
            dimension_changed: false,
            changed_pixels,
            total_pixels,
            change_ratio: changed_pixels as f64 / total_pixels as f64,
        },
        bbox,
    )
}

/// Computes difference statistics scanning only the provided `dirty_rects` (e.g. from DXGI
/// `GetFrameDirtyRects`). Falls back to full scan if dimensions differ.
#[must_use]
pub fn compute_frame_diff_dirty_rects(
    prev: &CapturedFrame,
    next: &CapturedFrame,
    dirty_rects: &[Rect],
) -> (FrameDiff, Option<Rect>) {
    let expected_len = CapturedFrame::checked_expected_len(next.width, next.height);
    if prev.width != next.width
        || prev.height != next.height
        || prev.bgra_pixels.len() != next.bgra_pixels.len()
        || expected_len != Some(next.bgra_pixels.len())
    {
        return compute_frame_diff_bbox(prev, next);
    }
    let total_pixels = (next.width as usize).saturating_mul(next.height as usize);
    if total_pixels == 0 || dirty_rects.is_empty() {
        return (
            FrameDiff {
                dimension_changed: false,
                changed_pixels: 0,
                total_pixels,
                change_ratio: 0.0,
            },
            None,
        );
    }

    let w = next.width as usize;
    let h = next.height as usize;
    let mut changed_pixels = 0usize;
    let mut min_x = usize::MAX;
    let mut min_y = usize::MAX;
    let mut max_x = 0usize;
    let mut max_y = 0usize;

    for r in dirty_rects {
        let x0 = (r.left.max(0) as usize).min(w);
        let x1 = (r.right.max(0) as usize).min(w);
        let y0 = (r.top.max(0) as usize).min(h);
        let y1 = (r.bottom.max(0) as usize).min(h);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let span_bytes = (x1 - x0) * 4;
        let x_off = x0 * 4;
        for y in y0..y1 {
            let off = y * w * 4 + x_off;
            let prev_span = &prev.bgra_pixels[off..off + span_bytes];
            let next_span = &next.bgra_pixels[off..off + span_bytes];
            if prev_span == next_span {
                continue;
            }
            for (dx, (a, b)) in prev_span
                .chunks_exact(4)
                .zip(next_span.chunks_exact(4))
                .enumerate()
            {
                if a != b {
                    let x = x0 + dx;
                    changed_pixels += 1;
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
        }
    }

    let bbox = (changed_pixels > 0).then_some(Rect {
        left: min_x as i32,
        top: min_y as i32,
        right: (max_x + 1) as i32,
        bottom: (max_y + 1) as i32,
    });

    (
        FrameDiff {
            dimension_changed: false,
            changed_pixels,
            total_pixels,
            change_ratio: changed_pixels as f64 / total_pixels as f64,
        },
        bbox,
    )
}

/// Summary metadata of an on-demand screen capture (without embedding raw pixels in JSON).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureSummary {
    pub width: u32,
    pub height: u32,
    pub byte_len: usize,
}

/// Compact observation snapshot combining active/target window metadata, open windows list,
/// UIA state, and optional capture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopObservation {
    pub active_window: Option<WindowInfo>,
    pub target_window: Option<WindowInfo>,
    #[serde(default)]
    pub windows: Vec<WindowInfo>,
    pub focused_element: Option<UiElementInfo>,
    pub tree: Vec<UiTreeNode>,
    #[serde(default)]
    pub uia_error: Option<String>,
    pub capture: Option<CaptureSummary>,
    pub timestamp_ms: u64,
}

/// Collects a compact observation for `target_window` (or the active foreground window when `None`).
///
/// Screenshots are taken only when `capture_timeout` is `Some(...)`.
pub fn observe_desktop(
    uia: &UiaClient,
    target_window: Option<WindowId>,
    tree_depth: usize,
    max_nodes: usize,
    capture_timeout: Option<Duration>,
) -> Result<DesktopObservation, DesktopError> {
    let active = active_window().ok();
    let target = match (target_window, active.as_ref()) {
        (Some(id), Some(w)) if w.id == id => Some(w.clone()),
        (Some(id), _) => Some(inspect_window(id)?),
        (None, _) => active.clone(),
    };
    let target_id = target.as_ref().map(|w| w.id);

    // Run independent OS queries concurrently (`EnumWindows`, `WGC` capture, and `UIA` MTA worker)
    // so capture latency hides window enumeration and UIA traversal completely.
    let (windows_res, capture_res, uia_res) = std::thread::scope(|scope| {
        let win_handle = scope.spawn(move || {
            enumerate_windows()
                .unwrap_or_else(|err| {
                    tracing::debug!(error = %err, "enumerate_windows failed during observation");
                    Vec::new()
                })
                .into_iter()
                .filter(|w| {
                    let is_shell_desktop = matches!(w.class_name.as_str(), "Progman" | "WorkerW");
                    (!is_shell_desktop && !w.title.trim().is_empty() && w.rect.is_valid())
                        || Some(w.id) == target_id
                })
                .take(MAX_OBSERVED_WINDOWS)
                .collect::<Vec<_>>()
        });

        let cap_handle = capture_timeout.map(|timeout| {
            scope.spawn(move || -> Result<CaptureSummary, DesktopError> {
                let frame = match target_id {
                    Some(id) => capture_window_shared(id, timeout)?,
                    None => capture_primary_monitor_shared(timeout)?,
                };
                Ok(CaptureSummary {
                    width: frame.width,
                    height: frame.height,
                    byte_len: frame.bgra_pixels.len(),
                })
            })
        });

        let mut uia_error = None;
        let mut uia_timed_out = false;
        let tree = match target_id {
            Some(id) if max_nodes > 0 => match uia.shallow_tree(id, tree_depth, max_nodes) {
                Ok(nodes) => nodes,
                Err(
                    err @ (DesktopError::ElementUnavailable { .. }
                    | DesktopError::PlatformError { .. }),
                ) => {
                    let msg = err.to_string();
                    uia_timed_out = msg.contains("timed out") || msg.contains("queue is full");
                    uia_error = Some(msg);
                    Vec::new()
                }
                Err(DesktopError::WindowNotFound { .. }) if target_window.is_none() => {
                    uia_error = Some("foreground window closed during observation".to_string());
                    Vec::new()
                }
                Err(other) => return (win_handle.join().unwrap_or_default(), None, Err(other)),
            },
            _ => Vec::new(),
        };
        let focused_element = if uia_timed_out {
            None
        } else {
            uia.focused_element()
                .map_err(|err| tracing::debug!(error = %err, "focused_element lookup failed"))
                .ok()
        };

        let windows = win_handle.join().unwrap_or_default();
        let cap_res = cap_handle.map(|h| {
            h.join().unwrap_or_else(|_| {
                Err(DesktopError::CaptureUnavailable {
                    reason: "capture worker thread panicked".to_string(),
                })
            })
        });
        (windows, cap_res, Ok((tree, focused_element, uia_error)))
    });

    let (tree, focused_element, uia_error) = uia_res?;
    let capture = match capture_res {
        Some(res) => Some(res?),
        None => None,
    };
    let windows = windows_res;

    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    Ok(DesktopObservation {
        active_window: active,
        target_window: target,
        windows,
        focused_element,
        tree,
        uia_error,
        capture,
        timestamp_ms,
    })
}
