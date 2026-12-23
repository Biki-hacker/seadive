use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::desktop::{Rect, ScreenPoint, UiQuery, UiTargetRef, WindowId, WindowPoint};
use crate::error::CoreError;

const MAX_TYPE_TEXT_CHARS: usize = 8192;
const MAX_KEY_COMBO_LEN: usize = 5;
const MAX_DRAG_POINTS: usize = 256;
const MAX_CANVAS_STROKES: usize = 64;
const MAX_CANVAS_VERTICES: usize = 64;
const MAX_SCROLL_NOTCHES: i32 = 50;
const MAX_WAIT_MS: u64 = 60_000;
const MAX_ANNOTATIONS: usize = 32;
const MAX_ANNOTATION_COORD: i32 = 32_768;
const MAX_ANNOTATION_RADIUS: i32 = 1_000;

const fn default_left_button() -> MouseButtonKind {
    MouseButtonKind::Left
}

fn validate_key_names(keys: &[String]) -> Result<(), CoreError> {
    if keys.is_empty() || keys.len() > MAX_KEY_COMBO_LEN {
        return Err(CoreError::InvalidArgument {
            field: "action.keys",
            reason: format!("key combo length must be 1..={MAX_KEY_COMBO_LEN}"),
        });
    }
    if keys.iter().any(|k| k.trim().is_empty()) {
        return Err(CoreError::InvalidArgument {
            field: "action.keys",
            reason: "key name must not be empty".to_string(),
        });
    }
    Ok(())
}

fn validate_path_arg(field: &'static str, path: &Path) -> Result<(), CoreError> {
    let raw = path.to_string_lossy();
    if path.as_os_str().is_empty() || raw.trim().is_empty() || raw.contains('\0') {
        return Err(CoreError::InvalidArgument {
            field,
            reason: "path must not be empty or contain NUL".to_string(),
        });
    }
    Ok(())
}

/// Unique identifier for a Seadive task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TaskId(pub u64);

impl fmt::Display for TaskId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "task-{}", self.0)
    }
}

/// Unique identifier for a single action step within a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ActionId(pub u64);

impl fmt::Display for ActionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "action-{}", self.0)
    }
}

/// Agent orchestration task lifecycle states per `SPEC.md` §10.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TaskState {
    Idle,
    Understanding,
    Planning,
    Authorization,
    Execution,
    Observation,
    Verification,
    Recovery,
    Replanning,
    Completed,
    Failed,
    Cancelled,
}

impl fmt::Display for TaskState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Idle => "IDLE",
            Self::Understanding => "UNDERSTANDING",
            Self::Planning => "PLANNING",
            Self::Authorization => "AUTHORIZATION",
            Self::Execution => "EXECUTION",
            Self::Observation => "OBSERVATION",
            Self::Verification => "VERIFICATION",
            Self::Recovery => "RECOVERY",
            Self::Replanning => "REPLANNING",
            Self::Completed => "COMPLETED",
            Self::Failed => "FAILED",
            Self::Cancelled => "CANCELLED",
        };
        f.write_str(s)
    }
}

impl TaskState {
    /// Returns `true` when no further state transitions are permitted.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }

    /// Returns `true` if `next` is a valid lifecycle transition from `self`.
    #[must_use]
    pub const fn can_transition_to(self, next: Self) -> bool {
        if self.is_terminal() {
            return false;
        }
        if matches!(next, Self::Cancelled | Self::Failed) {
            return true;
        }
        matches!(
            (self, next),
            (Self::Idle, Self::Understanding)
                | (Self::Understanding, Self::Planning)
                | (Self::Planning, Self::Authorization)
                | (Self::Authorization, Self::Execution)
                | (Self::Execution, Self::Observation)
                | (Self::Observation, Self::Verification)
                | (
                    Self::Verification,
                    Self::Completed | Self::Authorization | Self::Recovery
                )
                | (Self::Execution, Self::Recovery)
                | (
                    Self::Recovery,
                    Self::Verification | Self::Replanning | Self::Authorization
                )
                | (Self::Replanning, Self::Authorization)
        )
    }

    /// Transitions `self` to `next`, returning [`CoreError::InvalidStateTransition`] if illegal.
    pub fn transition(self, next: Self) -> Result<Self, CoreError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(CoreError::InvalidStateTransition {
                from: self,
                to: next,
            })
        }
    }
}

/// Security permission classes per `SPEC.md` §11.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PermissionClass {
    Read,
    Reversible,
    Modifying,
    Consequential,
}

impl fmt::Display for PermissionClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Read => "READ",
            Self::Reversible => "REVERSIBLE",
            Self::Modifying => "MODIFYING",
            Self::Consequential => "CONSEQUENTIAL",
        };
        f.write_str(s)
    }
}

/// Visual shape drawn by [`ActionKind::AnnotateScreen`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationShape {
    #[default]
    #[serde(alias = "rectangle", alias = "rounded_box")]
    Box,
    #[serde(alias = "ellipse")]
    Circle,
    Arrow,
    Text,
}

/// Semantic accent color for [`ScreenAnnotation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationColor {
    #[default]
    Cyan,
    Amber,
    Green,
    Red,
}

/// Single shape, arrow, or floating label item inside [`ActionKind::AnnotateScreen`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenAnnotation {
    #[serde(default)]
    pub shape: AnnotationShape,
    #[serde(default)]
    pub color: AnnotationColor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<ScreenPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<ScreenPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<ScreenPoint>,
    #[serde(default, alias = "text", skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
}

impl ScreenAnnotation {
    /// Resolves bounding rectangle from explicit `rect` or centered `point` + `radius`.
    #[must_use]
    pub fn resolved_rect(&self) -> Option<Rect> {
        if let Some(r) = self.rect {
            return r.is_valid().then_some(r);
        }
        let pt = self.point?;
        let r = self.radius.unwrap_or(24).clamp(4, MAX_ANNOTATION_RADIUS);
        Some(Rect {
            left: pt.x.saturating_sub(r),
            top: pt.y.saturating_sub(r),
            right: pt.x.saturating_add(r),
            bottom: pt.y.saturating_add(r),
        })
    }

    fn validate(&self) -> Result<(), CoreError> {
        let check_pt = |pt: ScreenPoint, field: &'static str| -> Result<(), CoreError> {
            if !(-MAX_ANNOTATION_COORD..=MAX_ANNOTATION_COORD).contains(&pt.x)
                || !(-MAX_ANNOTATION_COORD..=MAX_ANNOTATION_COORD).contains(&pt.y)
            {
                return Err(CoreError::InvalidArgument {
                    field,
                    reason: format!("coordinate exceeds +/-{MAX_ANNOTATION_COORD}"),
                });
            }
            Ok(())
        };
        if let Some(pt) = self.point {
            check_pt(pt, "action.annotations.point")?;
        }
        if let Some(from) = self.from {
            check_pt(from, "action.annotations.from")?;
        }
        if let Some(to) = self.to {
            check_pt(to, "action.annotations.to")?;
        }
        if let Some(radius) = self.radius
            && !(4..=MAX_ANNOTATION_RADIUS).contains(&radius)
        {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.radius",
                reason: format!("radius must be within 4..={MAX_ANNOTATION_RADIUS}"),
            });
        }
        if let Some(label) = &self.label
            && label.chars().count() > 120
        {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.label",
                reason: "annotation label exceeds 120 chars".to_string(),
            });
        }
        if let Some(r) = self.rect {
            check_pt(
                ScreenPoint {
                    x: r.left,
                    y: r.top,
                },
                "action.annotations.rect",
            )?;
            check_pt(
                ScreenPoint {
                    x: r.right,
                    y: r.bottom,
                },
                "action.annotations.rect",
            )?;
            if !r.is_valid() {
                return Err(CoreError::InvalidArgument {
                    field: "action.annotations.rect",
                    reason: "rect must satisfy left < right and top < bottom".to_string(),
                });
            }
        }
        match self.shape {
            AnnotationShape::Box | AnnotationShape::Circle => {
                if self.resolved_rect().is_none() {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations",
                        reason: "box/circle requires valid rect or point".to_string(),
                    });
                }
            }
            AnnotationShape::Arrow => match (self.from, self.to) {
                (Some(a), Some(b)) if a != b => {}
                _ => {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations",
                        reason: "arrow requires distinct 'from' and 'to' points".to_string(),
                    });
                }
            },
            AnnotationShape::Text => {
                let has_text = self.label.as_deref().is_some_and(|s| !s.trim().is_empty());
                if !has_text || self.resolved_rect().is_none() {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations",
                        reason: "text annotation requires non-empty label and point or rect"
                            .to_string(),
                    });
                }
            }
        }
        Ok(())
    }
}

const fn default_true() -> bool {
    true
}

/// Parametric vector drawing primitive in normalized `[0..=1000]` canvas coordinates,
/// compiled locally into smooth virtual-desktop pointer paths for [`ActionKind::DrawCanvas`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CanvasPrimitive {
    /// Straight segment between two canvas coordinates.
    Line { from: ScreenPoint, to: ScreenPoint },
    /// Connected straight-segment polyline or closed polygon (`points.len() >= 2`).
    Polyline {
        points: Vec<ScreenPoint>,
        #[serde(default)]
        closed: bool,
    },
    /// Smooth Catmull-Rom spline through control waypoints (`points.len() >= 3`).
    Spline {
        points: Vec<ScreenPoint>,
        #[serde(default)]
        closed: bool,
    },
    /// True isotropic circle centered at `center` with normalized radius `radius`.
    Circle { center: ScreenPoint, radius: i32 },
    /// Axis-aligned ellipse centered at `center` with horizontal/vertical radii.
    Ellipse {
        center: ScreenPoint,
        rx: i32,
        ry: i32,
    },
    /// Elliptical arc swept clockwise from `start_deg` to `end_deg` (screen Y-down, `0` = right, `90` = down).
    Arc {
        center: ScreenPoint,
        rx: i32,
        ry: i32,
        start_deg: i32,
        end_deg: i32,
    },
    /// Closed axis-aligned rectangle.
    Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    },
    /// Smooth quadratic Bezier curve from `start` toward `end` pulled by `control`.
    QuadraticBezier {
        start: ScreenPoint,
        control: ScreenPoint,
        end: ScreenPoint,
    },
}

impl CanvasPrimitive {
    fn validate(&self) -> Result<(), CoreError> {
        let check_pt = |pt: ScreenPoint| -> Result<(), CoreError> {
            if !(0..=1000).contains(&pt.x) || !(0..=1000).contains(&pt.y) {
                return Err(CoreError::InvalidArgument {
                    field: "action.strokes",
                    reason: "normalized canvas coordinates must lie within 0..=1000".to_string(),
                });
            }
            Ok(())
        };
        match self {
            Self::Line { from, to } => {
                check_pt(*from)?;
                check_pt(*to)?;
            }
            Self::Polyline { points, .. } => {
                if !(2..=MAX_CANVAS_VERTICES).contains(&points.len()) {
                    return Err(CoreError::InvalidArgument {
                        field: "action.strokes",
                        reason: format!("polyline requires 2..={MAX_CANVAS_VERTICES} points"),
                    });
                }
                for pt in points {
                    check_pt(*pt)?;
                }
            }
            Self::Spline { points, .. } => {
                if !(3..=MAX_CANVAS_VERTICES).contains(&points.len()) {
                    return Err(CoreError::InvalidArgument {
                        field: "action.strokes",
                        reason: format!("spline requires 3..={MAX_CANVAS_VERTICES} control points"),
                    });
                }
                for pt in points {
                    check_pt(*pt)?;
                }
            }
            Self::Circle { center, radius } => {
                check_pt(*center)?;
                if !(1..=500).contains(radius) {
                    return Err(CoreError::InvalidArgument {
                        field: "action.strokes",
                        reason: "circle radius must be within 1..=500".to_string(),
                    });
                }
            }
            Self::Ellipse { center, rx, ry } => {
                check_pt(*center)?;
                if !(1..=500).contains(rx) || !(1..=500).contains(ry) {
                    return Err(CoreError::InvalidArgument {
                        field: "action.strokes",
                        reason: "ellipse rx and ry must be within 1..=500".to_string(),
                    });
                }
            }
            Self::Arc {
                center,
                rx,
                ry,
                start_deg,
                end_deg,
            } => {
                check_pt(*center)?;
                if !(1..=500).contains(rx) || !(1..=500).contains(ry) {
                    return Err(CoreError::InvalidArgument {
                        field: "action.strokes",
                        reason: "arc rx and ry must be within 1..=500".to_string(),
                    });
                }
                let sweep = i64::from(*end_deg) - i64::from(*start_deg);
                if sweep == 0 || sweep.abs() > 720 {
                    return Err(CoreError::InvalidArgument {
                        field: "action.strokes",
                        reason: "arc sweep must be non-zero and <= 720 degrees".to_string(),
                    });
                }
            }
            Self::Rect {
                left,
                top,
                right,
                bottom,
            } => {
                check_pt(ScreenPoint { x: *left, y: *top })?;
                check_pt(ScreenPoint {
                    x: *right,
                    y: *bottom,
                })?;
                if right <= left || bottom <= top {
                    return Err(CoreError::InvalidArgument {
                        field: "action.strokes",
                        reason: "canvas rect must have left < right and top < bottom".to_string(),
                    });
                }
            }
            Self::QuadraticBezier {
                start,
                control,
                end,
            } => {
                check_pt(*start)?;
                check_pt(*control)?;
                check_pt(*end)?;
            }
        }
        Ok(())
    }
}

/// Mouse button kind for structured action schemas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButtonKind {
    Left,
    Right,
    Middle,
}

/// Deterministic native window arrangement mode for [`ActionKind::WindowArrange`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowArrangeKind {
    Minimize,
    Maximize,
    Restore,
    SnapLeft,
    SnapRight,
    SnapTop,
    SnapBottom,
    Center,
}

/// Explicitly typed target without silent conversion between target representations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ActionTarget {
    UiaElement(UiTargetRef),
    ScreenPoint(ScreenPoint),
    WindowPoint(WindowPoint),
    WindowHandle(WindowId),
    BrowserDom { target_id: String, selector: String },
    ElementId(usize),
}

fn validate_uia_target(target: &UiTargetRef) -> Result<(), CoreError> {
    if target.window.0 == 0 {
        return Err(CoreError::InvalidArgument {
            field: "target.window",
            reason: "window handle must be non-zero".to_string(),
        });
    }
    let has_identity = !target.runtime_id.is_empty()
        || target
            .fallback_query
            .name
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        || target
            .fallback_query
            .automation_id
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        || target.fallback_query.control_type.is_some();
    if !has_identity {
        return Err(CoreError::InvalidArgument {
            field: "target.uia_element",
            reason:
                "UIA target requires runtime_id or a fallback_query name/automation_id/control_type"
                    .to_string(),
        });
    }
    Ok(())
}

impl ActionTarget {
    /// Validates target invariants.
    pub fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::UiaElement(target) => validate_uia_target(target)?,
            Self::WindowPoint(pt) => {
                if pt.window.0 == 0 || pt.x < 0 || pt.y < 0 {
                    return Err(CoreError::InvalidArgument {
                        field: "target.window_point",
                        reason: "window handle must be non-zero and coordinates non-negative"
                            .to_string(),
                    });
                }
            }
            Self::WindowHandle(id) => {
                if id.0 == 0 {
                    return Err(CoreError::InvalidArgument {
                        field: "target.window_handle",
                        reason: "window handle must be non-zero".to_string(),
                    });
                }
            }
            Self::BrowserDom {
                target_id,
                selector,
            } => {
                if target_id.trim().is_empty() || selector.trim().is_empty() {
                    return Err(CoreError::InvalidArgument {
                        field: "target.browser_dom",
                        reason: "target_id and selector must not be empty".to_string(),
                    });
                }
            }
            Self::ElementId(id) => {
                if *id == 0 {
                    return Err(CoreError::InvalidArgument {
                        field: "target.element_id",
                        reason: "element_id must be >= 1".to_string(),
                    });
                }
            }
            Self::ScreenPoint(_) => {}
        }
        Ok(())
    }

    /// Returns a concise human-readable summary of the target.
    #[must_use]
    pub fn summary(&self) -> String {
        match self {
            Self::UiaElement(t) => format!(
                "uia({}, name={:?}, id={:?})",
                t.window, t.fallback_query.name, t.fallback_query.automation_id
            ),
            Self::ScreenPoint(p) => format!("screen({}, {})", p.x, p.y),
            Self::WindowPoint(p) => format!("window({}, {}, {})", p.window, p.x, p.y),
            Self::WindowHandle(w) => format!("hwnd({w})"),
            Self::BrowserDom {
                target_id,
                selector,
            } => format!("dom({target_id}: {selector})"),
            Self::ElementId(id) => format!("element(#{id})"),
        }
    }
}

/// Typed desktop and runtime actions supported by the orchestration engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ActionKind {
    MoveMouse {
        target: ActionTarget,
    },
    Click {
        target: ActionTarget,
        #[serde(default = "default_left_button")]
        button: MouseButtonKind,
    },
    DoubleClick {
        target: ActionTarget,
    },
    Drag {
        #[serde(default = "default_left_button")]
        button: MouseButtonKind,
        points: Vec<ScreenPoint>,
    },
    DrawCanvas {
        canvas_rect: Rect,
        #[serde(default = "default_true")]
        preserve_aspect: bool,
        strokes: Vec<CanvasPrimitive>,
    },
    Scroll {
        target: Option<ActionTarget>,
        #[serde(default)]
        delta_x: i32,
        #[serde(default)]
        delta_y: i32,
    },
    MouseHold {
        target: Option<ActionTarget>,
        #[serde(default = "default_left_button")]
        button: MouseButtonKind,
        down: bool,
    },
    TypeText {
        target: Option<ActionTarget>,
        text: String,
    },
    PressKey {
        keys: Vec<String>,
    },
    KeyHold {
        keys: Vec<String>,
        down: bool,
    },
    FocusWindow {
        window: WindowId,
    },
    InvokeControl {
        target: UiTargetRef,
    },
    SetControlValue {
        target: UiTargetRef,
        value: String,
    },
    SelectControlItem {
        target: UiTargetRef,
    },
    Observe {
        window: Option<WindowId>,
        #[serde(default)]
        capture: bool,
    },
    /// Requests a high-resolution cropped vision frame for `rect` on the next planning turn.
    LookAtRegion {
        rect: Rect,
    },
    Wait {
        duration_ms: u64,
    },
    LaunchApp {
        executable: String,
        #[serde(default)]
        args: Vec<String>,
        working_dir: Option<PathBuf>,
    },
    FsList {
        path: PathBuf,
    },
    FsRead {
        path: PathBuf,
    },
    FsWrite {
        path: PathBuf,
        content: String,
        #[serde(default)]
        create_dirs: bool,
    },
    FsDelete {
        path: PathBuf,
    },
    /// Moves/renames a file strictly within authorized roots.
    FsMove {
        from: PathBuf,
        to: PathBuf,
        #[serde(default)]
        create_dirs: bool,
    },
    /// Copies a file strictly within authorized roots.
    FsCopy {
        from: PathBuf,
        to: PathBuf,
        #[serde(default)]
        create_dirs: bool,
    },
    /// Surgical search-and-replace edit inside an authorized UTF-8 file (zero-pixel Tier 1).
    EditFile {
        path: PathBuf,
        old_text: String,
        new_text: String,
        #[serde(default)]
        replace_all: bool,
    },
    /// Reads plain Unicode text from the Windows clipboard.
    ClipboardRead,
    /// Writes plain Unicode text to the Windows clipboard.
    ClipboardWrite {
        text: String,
    },
    /// Deterministically minimizes, maximizes, restores, centers, or snaps a window via Win32.
    WindowArrange {
        window: WindowId,
        mode: WindowArrangeKind,
    },
    RunProcess {
        executable: String,
        #[serde(default)]
        args: Vec<String>,
        working_dir: Option<PathBuf>,
    },
    BrowserNavigate {
        endpoint_port: u16,
        target_id: Option<String>,
        url: String,
    },
    BrowserExtract {
        endpoint_port: u16,
        target_id: Option<String>,
        selector: String,
    },
    BrowserClick {
        endpoint_port: u16,
        target_id: Option<String>,
        selector: String,
    },
    BrowserType {
        endpoint_port: u16,
        target_id: Option<String>,
        selector: String,
        text: String,
    },
    AnnotateScreen {
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        message: Option<String>,
        #[serde(default)]
        annotations: Vec<ScreenAnnotation>,
        #[serde(default)]
        clear: bool,
    },
}

impl ActionKind {
    /// Classifies the action's security permission level.
    #[must_use]
    pub fn permission_class(&self) -> PermissionClass {
        match self {
            Self::Observe { .. }
            | Self::LookAtRegion { .. }
            | Self::Wait { .. }
            | Self::FsList { .. }
            | Self::FsRead { .. }
            | Self::ClipboardRead
            | Self::BrowserExtract { .. }
            | Self::AnnotateScreen { .. } => PermissionClass::Read,
            Self::FocusWindow { .. }
            | Self::WindowArrange { .. }
            | Self::BrowserNavigate { .. }
            | Self::MoveMouse { .. } => PermissionClass::Reversible,
            Self::LaunchApp { args, .. } if args.is_empty() => PermissionClass::Reversible,
            Self::LaunchApp { .. }
            | Self::Click { .. }
            | Self::DoubleClick { .. }
            | Self::Drag { .. }
            | Self::DrawCanvas { .. }
            | Self::Scroll { .. }
            | Self::MouseHold { .. }
            | Self::TypeText { .. }
            | Self::PressKey { .. }
            | Self::KeyHold { .. }
            | Self::InvokeControl { .. }
            | Self::SetControlValue { .. }
            | Self::SelectControlItem { .. }
            | Self::FsWrite { .. }
            | Self::FsMove { .. }
            | Self::FsCopy { .. }
            | Self::EditFile { .. }
            | Self::ClipboardWrite { .. }
            | Self::RunProcess { .. }
            | Self::BrowserClick { .. }
            | Self::BrowserType { .. } => PermissionClass::Modifying,
            Self::FsDelete { .. } => PermissionClass::Consequential,
        }
    }

    /// Returns `true` when re-executing after a transient/stale failure is idempotent/safe.
    #[must_use]
    pub const fn is_safe_to_retry(&self) -> bool {
        matches!(
            self,
            Self::Observe { .. }
                | Self::LookAtRegion { .. }
                | Self::Wait { .. }
                | Self::FocusWindow { .. }
                | Self::WindowArrange { .. }
                | Self::MoveMouse { .. }
                | Self::SetControlValue { .. }
                | Self::SelectControlItem { .. }
                | Self::FsList { .. }
                | Self::FsRead { .. }
                | Self::ClipboardRead
                | Self::BrowserExtract { .. }
                | Self::AnnotateScreen { .. }
        )
    }

    /// Validates action arguments before authorization or execution.
    pub fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::MoveMouse { target }
            | Self::Click { target, .. }
            | Self::DoubleClick { target } => target.validate(),
            Self::Drag { points, .. } => {
                if !(2..=MAX_DRAG_POINTS).contains(&points.len()) {
                    return Err(CoreError::InvalidArgument {
                        field: "action.points",
                        reason: format!("drag path must contain 2..={MAX_DRAG_POINTS} points"),
                    });
                }
                Ok(())
            }
            Self::DrawCanvas {
                canvas_rect,
                strokes,
                ..
            } => {
                if !canvas_rect.is_valid() || canvas_rect.width() < 16 || canvas_rect.height() < 16
                {
                    return Err(CoreError::InvalidArgument {
                        field: "action.canvas_rect",
                        reason: "canvas_rect must be valid and at least 16x16 pixels".to_string(),
                    });
                }
                if strokes.is_empty() || strokes.len() > MAX_CANVAS_STROKES {
                    return Err(CoreError::InvalidArgument {
                        field: "action.strokes",
                        reason: format!("draw_canvas requires 1..={MAX_CANVAS_STROKES} strokes"),
                    });
                }
                for stroke in strokes {
                    stroke.validate()?;
                }
                Ok(())
            }
            Self::Scroll {
                target,
                delta_x,
                delta_y,
            } => {
                if let Some(t) = target {
                    t.validate()?;
                }
                if *delta_x == 0 && *delta_y == 0 {
                    return Err(CoreError::InvalidArgument {
                        field: "action.delta_y",
                        reason: "at least one of delta_x or delta_y must be non-zero".to_string(),
                    });
                }
                if !(-MAX_SCROLL_NOTCHES..=MAX_SCROLL_NOTCHES).contains(delta_x) {
                    return Err(CoreError::InvalidArgument {
                        field: "action.delta_x",
                        reason: format!(
                            "scroll deltas must stay within -{MAX_SCROLL_NOTCHES}..={MAX_SCROLL_NOTCHES} notches"
                        ),
                    });
                }
                if !(-MAX_SCROLL_NOTCHES..=MAX_SCROLL_NOTCHES).contains(delta_y) {
                    return Err(CoreError::InvalidArgument {
                        field: "action.delta_y",
                        reason: format!(
                            "scroll deltas must stay within -{MAX_SCROLL_NOTCHES}..={MAX_SCROLL_NOTCHES} notches"
                        ),
                    });
                }
                Ok(())
            }
            Self::MouseHold { target, .. } => {
                if let Some(t) = target {
                    t.validate()?;
                }
                Ok(())
            }
            Self::TypeText { target, text } => {
                if let Some(t) = target {
                    t.validate()?;
                }
                if text.is_empty() || text.chars().count() > MAX_TYPE_TEXT_CHARS {
                    return Err(CoreError::InvalidArgument {
                        field: "action.text",
                        reason: format!("text length must be 1..={MAX_TYPE_TEXT_CHARS}"),
                    });
                }
                Ok(())
            }
            Self::PressKey { keys } | Self::KeyHold { keys, .. } => validate_key_names(keys),
            Self::FocusWindow { window } => {
                if window.0 == 0 {
                    return Err(CoreError::InvalidArgument {
                        field: "action.window",
                        reason: "window handle must be non-zero".to_string(),
                    });
                }
                Ok(())
            }
            Self::InvokeControl { target } | Self::SelectControlItem { target } => {
                validate_uia_target(target)
            }
            Self::SetControlValue { target, value } => {
                validate_uia_target(target)?;
                if value.chars().count() > MAX_TYPE_TEXT_CHARS {
                    return Err(CoreError::InvalidArgument {
                        field: "action.value",
                        reason: format!("value length must be <= {MAX_TYPE_TEXT_CHARS}"),
                    });
                }
                Ok(())
            }
            Self::Observe { .. } => Ok(()),
            Self::LookAtRegion { rect } => {
                if !rect.is_valid() || rect.width() < 16 || rect.height() < 16 {
                    return Err(CoreError::InvalidArgument {
                        field: "action.rect",
                        reason: "look_at_region rect must be valid and at least 16x16 pixels"
                            .to_string(),
                    });
                }
                Ok(())
            }
            Self::Wait { duration_ms } => {
                if *duration_ms == 0 || *duration_ms > MAX_WAIT_MS {
                    return Err(CoreError::InvalidArgument {
                        field: "action.duration_ms",
                        reason: format!("wait duration must be 1..={MAX_WAIT_MS} ms"),
                    });
                }
                Ok(())
            }
            Self::LaunchApp {
                executable,
                args,
                working_dir,
            }
            | Self::RunProcess {
                executable,
                args,
                working_dir,
            } => {
                if executable.trim().is_empty() || executable.contains('\0') {
                    return Err(CoreError::InvalidArgument {
                        field: "action.executable",
                        reason: "executable must not be empty or contain NUL".to_string(),
                    });
                }
                if args.len() > 64 || args.iter().any(|a| a.contains('\0')) {
                    return Err(CoreError::InvalidArgument {
                        field: "action.args",
                        reason: "invalid argument array".to_string(),
                    });
                }
                if let Some(dir) = working_dir {
                    validate_path_arg("action.working_dir", dir)?;
                }
                Ok(())
            }
            Self::FsList { path } | Self::FsRead { path } | Self::FsDelete { path } => {
                validate_path_arg("action.path", path)
            }
            Self::FsMove { from, to, .. } | Self::FsCopy { from, to, .. } => {
                validate_path_arg("action.from", from)?;
                validate_path_arg("action.to", to)
            }
            Self::FsWrite { path, content, .. } => {
                validate_path_arg("action.path", path)?;
                if content.len() > 1024 * 1024 {
                    return Err(CoreError::InvalidArgument {
                        field: "action.content",
                        reason: "content exceeds 1 MiB write limit".to_string(),
                    });
                }
                Ok(())
            }
            Self::EditFile {
                path,
                old_text,
                new_text,
                ..
            } => {
                validate_path_arg("action.path", path)?;
                if old_text.is_empty() {
                    return Err(CoreError::InvalidArgument {
                        field: "action.old_text",
                        reason: "old_text must not be empty".to_string(),
                    });
                }
                if old_text.len() > 256 * 1024 || new_text.len() > 256 * 1024 {
                    return Err(CoreError::InvalidArgument {
                        field: "action.edit_file",
                        reason: "edit patch text exceeds 256 KiB limit".to_string(),
                    });
                }
                Ok(())
            }
            Self::ClipboardRead => Ok(()),
            Self::ClipboardWrite { text } => {
                if text.len() > 256 * 1024 {
                    return Err(CoreError::InvalidArgument {
                        field: "action.text",
                        reason: "clipboard text exceeds 256 KiB limit".to_string(),
                    });
                }
                Ok(())
            }
            Self::WindowArrange { window, .. } => {
                if window.0 == 0 {
                    return Err(CoreError::InvalidArgument {
                        field: "action.window",
                        reason: "window handle must be non-zero".to_string(),
                    });
                }
                Ok(())
            }
            Self::BrowserNavigate {
                endpoint_port, url, ..
            } => {
                if *endpoint_port == 0 {
                    return Err(CoreError::InvalidArgument {
                        field: "action.endpoint_port",
                        reason: "CDP port must be non-zero".to_string(),
                    });
                }
                if !crate::config::is_valid_http_url(url) {
                    return Err(CoreError::InvalidArgument {
                        field: "action.url",
                        reason: "URL must be a valid http:// or https:// URL without control chars"
                            .to_string(),
                    });
                }
                Ok(())
            }
            Self::BrowserExtract {
                endpoint_port,
                selector,
                ..
            }
            | Self::BrowserClick {
                endpoint_port,
                selector,
                ..
            } => {
                if *endpoint_port == 0 {
                    return Err(CoreError::InvalidArgument {
                        field: "action.endpoint_port",
                        reason: "CDP port must be non-zero".to_string(),
                    });
                }
                if selector.trim().is_empty() {
                    return Err(CoreError::InvalidArgument {
                        field: "action.selector",
                        reason: "CSS selector must be non-empty".to_string(),
                    });
                }
                Ok(())
            }
            Self::BrowserType {
                endpoint_port,
                selector,
                text,
                ..
            } => {
                if *endpoint_port == 0
                    || selector.trim().is_empty()
                    || text.chars().count() > MAX_TYPE_TEXT_CHARS
                {
                    return Err(CoreError::InvalidArgument {
                        field: "action.browser_type",
                        reason: "invalid CDP port, selector, or text length".to_string(),
                    });
                }
                Ok(())
            }
            Self::AnnotateScreen {
                title,
                message,
                annotations,
                clear,
            } => {
                if annotations.len() > MAX_ANNOTATIONS {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations",
                        reason: format!("annotation count exceeds max {MAX_ANNOTATIONS}"),
                    });
                }
                if title.as_deref().is_some_and(|t| t.chars().count() > 120) {
                    return Err(CoreError::InvalidArgument {
                        field: "action.title",
                        reason: "overlay title exceeds 120 chars".to_string(),
                    });
                }
                if message.as_deref().is_some_and(|m| m.chars().count() > 512) {
                    return Err(CoreError::InvalidArgument {
                        field: "action.message",
                        reason: "overlay message exceeds 512 chars".to_string(),
                    });
                }
                let has_text = title.as_deref().is_some_and(|t| !t.trim().is_empty())
                    || message.as_deref().is_some_and(|m| !m.trim().is_empty());
                if !*clear && annotations.is_empty() && !has_text {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations",
                        reason:
                            "annotate_screen requires annotations, title/message, or clear=true"
                                .to_string(),
                    });
                }
                for item in annotations {
                    item.validate()?;
                }
                Ok(())
            }
        }
    }

    /// Returns a concise non-secret summary for audit logging.
    #[must_use]
    pub fn target_summary(&self) -> String {
        match self {
            Self::MoveMouse { target } => format!("move_mouse({})", target.summary()),
            Self::Click { target, .. } | Self::DoubleClick { target } => target.summary(),
            Self::Drag { button, points } => match (points.first(), points.last()) {
                (Some(start), Some(end)) => format!(
                    "drag({button:?}, pts={}, ({},{})->({},{}))",
                    points.len(),
                    start.x,
                    start.y,
                    end.x,
                    end.y
                ),
                _ => format!("drag({button:?}, pts={})", points.len()),
            },
            Self::DrawCanvas {
                canvas_rect,
                strokes,
                ..
            } => format!(
                "draw_canvas({}x{} @ [{},{}], strokes={})",
                canvas_rect.width(),
                canvas_rect.height(),
                canvas_rect.left,
                canvas_rect.top,
                strokes.len()
            ),
            Self::Scroll {
                target,
                delta_x,
                delta_y,
            } => {
                let target_desc = target
                    .as_ref()
                    .map_or_else(|| "cursor".to_string(), ActionTarget::summary);
                format!("scroll({target_desc}, dx={delta_x}, dy={delta_y})")
            }
            Self::MouseHold {
                target,
                button,
                down,
            } => {
                let state = if *down { "down" } else { "up" };
                let target_desc = target
                    .as_ref()
                    .map_or_else(|| "cursor".to_string(), ActionTarget::summary);
                format!("mouse_hold({button:?}, {state}, {target_desc})")
            }
            Self::TypeText { target, text } => {
                let target_desc = target
                    .as_ref()
                    .map_or_else(|| "focused".to_string(), ActionTarget::summary);
                format!("{target_desc} (chars={})", text.chars().count())
            }
            Self::PressKey { keys } => keys.join("+"),
            Self::KeyHold { keys, down } => {
                let state = if *down { "down" } else { "up" };
                format!("key_hold({state}, {})", keys.join("+"))
            }
            Self::FocusWindow { window } => format!("hwnd({window})"),
            Self::InvokeControl { target }
            | Self::SetControlValue { target, .. }
            | Self::SelectControlItem { target } => {
                ActionTarget::UiaElement(target.clone()).summary()
            }
            Self::Observe { window, capture } => format!(
                "observe(window={}, capture={capture})",
                window.map_or_else(|| "active".to_string(), |w| w.to_string())
            ),
            Self::LookAtRegion { rect } => format!(
                "look_at_region([{},{}..{},{}])",
                rect.left, rect.top, rect.right, rect.bottom
            ),
            Self::Wait { duration_ms } => format!("wait({duration_ms}ms)"),
            Self::LaunchApp { executable, .. } => format!("launch({executable})"),
            Self::FsList { path } => format!("fs_list({})", path.display()),
            Self::FsRead { path } => format!("fs_read({})", path.display()),
            Self::FsWrite { path, content, .. } => {
                format!("fs_write({}, bytes={})", path.display(), content.len())
            }
            Self::FsDelete { path } => format!("fs_delete({})", path.display()),
            Self::FsMove { from, to, .. } => {
                format!("fs_move({} -> {})", from.display(), to.display())
            }
            Self::FsCopy { from, to, .. } => {
                format!("fs_copy({} -> {})", from.display(), to.display())
            }
            Self::EditFile {
                path, replace_all, ..
            } => format!("edit_file({}, all={replace_all})", path.display()),
            Self::ClipboardRead => "clipboard_read".to_string(),
            Self::ClipboardWrite { text } => format!("clipboard_write(bytes={})", text.len()),
            Self::WindowArrange { window, mode } => format!("window_arrange({window}, {mode:?})"),
            Self::RunProcess {
                executable, args, ..
            } => {
                format!("exec({executable}, args={})", args.len())
            }
            Self::BrowserNavigate {
                endpoint_port, url, ..
            } => format!("cdp:{endpoint_port} navigate({url})"),
            Self::BrowserExtract {
                endpoint_port,
                selector,
                ..
            } => format!("cdp:{endpoint_port} extract({selector})"),
            Self::BrowserClick {
                endpoint_port,
                selector,
                ..
            } => format!("cdp:{endpoint_port} click({selector})"),
            Self::BrowserType {
                endpoint_port,
                selector,
                text,
                ..
            } => format!(
                "cdp:{endpoint_port} type({selector}, chars={})",
                text.chars().count()
            ),
            Self::AnnotateScreen {
                annotations, clear, ..
            } => {
                if *clear && annotations.is_empty() {
                    "annotate_screen(clear)".to_string()
                } else {
                    format!("annotate_screen(items={})", annotations.len())
                }
            }
        }
    }

    /// Returns a clear, non-technical description of this action for interactive user prompts.
    #[must_use]
    pub fn friendly_description(&self) -> String {
        match self {
            Self::Observe { .. } => "Inspect active window & controls".to_string(),
            Self::LookAtRegion { rect } => format!(
                "Zoom in on screen region ({}x{})",
                rect.width(),
                rect.height()
            ),
            Self::Wait { duration_ms } => format!("Wait {duration_ms} ms"),
            Self::FocusWindow { window } => format!("Bring window {window} to front"),
            Self::MoveMouse { target } => format!("Move cursor to {}", target.summary()),
            Self::Click { target, button } => {
                format!("{button:?} click on {}", target.summary())
            }
            Self::DoubleClick { target } => format!("Double-click on {}", target.summary()),
            Self::Drag { button, points } => {
                format!("{button:?} drag across {} point(s)", points.len())
            }
            Self::DrawCanvas { strokes, .. } => {
                format!("Draw {} vector shape(s) on canvas", strokes.len())
            }
            Self::Scroll {
                target,
                delta_x,
                delta_y,
            } => format!(
                "Scroll (x={delta_x}, y={delta_y}) at {}",
                target
                    .as_ref()
                    .map_or_else(|| "cursor".to_string(), ActionTarget::summary)
            ),
            Self::MouseHold {
                target,
                button,
                down,
            } => {
                let verb = if *down { "Hold" } else { "Release" };
                format!(
                    "{verb} {button:?} mouse button at {}",
                    target
                        .as_ref()
                        .map_or_else(|| "cursor".to_string(), ActionTarget::summary)
                )
            }
            Self::TypeText { text, .. } => {
                format!(
                    "Type {} character(s) into focused input",
                    text.chars().count()
                )
            }
            Self::PressKey { keys } => format!("Press key combination: {}", keys.join(" + ")),
            Self::KeyHold { keys, down } => {
                let verb = if *down { "Hold" } else { "Release" };
                format!("{verb} key(s): {}", keys.join(" + "))
            }
            Self::InvokeControl { target } => format!(
                "Activate UI control ({})",
                target.fallback_query.name.as_deref().unwrap_or("element")
            ),
            Self::SetControlValue { value, .. } => {
                format!("Set UI field value ({} chars)", value.chars().count())
            }
            Self::SelectControlItem { target } => format!(
                "Select UI item ({})",
                target.fallback_query.name.as_deref().unwrap_or("item")
            ),
            Self::LaunchApp { executable, .. } => format!("Open application: {executable}"),
            Self::FsList { path } => format!("List files in: {}", path.display()),
            Self::FsRead { path } => format!("Read file: {}", path.display()),
            Self::FsWrite { path, content, .. } => {
                format!(
                    "Create/update file: {} ({} bytes)",
                    path.display(),
                    content.len()
                )
            }
            Self::FsDelete { path } => format!("Delete file: {}", path.display()),
            Self::FsMove { from, to, .. } => {
                format!("Move file: {} -> {}", from.display(), to.display())
            }
            Self::FsCopy { from, to, .. } => {
                format!("Copy file: {} -> {}", from.display(), to.display())
            }
            Self::EditFile { path, .. } => format!("Patch file: {}", path.display()),
            Self::ClipboardRead => "Read clipboard text".to_string(),
            Self::ClipboardWrite { text } => format!("Write clipboard ({} bytes)", text.len()),
            Self::WindowArrange { window, mode } => format!("Arrange window {window} ({mode:?})"),
            Self::RunProcess {
                executable, args, ..
            } => {
                if args.is_empty() {
                    format!("Run program: {executable}")
                } else {
                    format!("Run program: {executable} ({} argument(s))", args.len())
                }
            }
            Self::BrowserNavigate { url, .. } => format!("Open web page: {url}"),
            Self::BrowserExtract { selector, .. } => format!("Read browser content ({selector})"),
            Self::BrowserClick { selector, .. } => format!("Click web element ({selector})"),
            Self::BrowserType { selector, text, .. } => {
                format!(
                    "Type into web field ({selector}, {} chars)",
                    text.chars().count()
                )
            }
            Self::AnnotateScreen {
                annotations, clear, ..
            } => {
                if *clear && annotations.is_empty() {
                    "Clear on-screen overlay drawings".to_string()
                } else {
                    format!(
                        "Draw {} highlight/annotation(s) on screen",
                        annotations.len().max(1)
                    )
                }
            }
        }
    }
}

/// Declarative verification expectation checked after executing an [`ActionStep`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VerificationSpec {
    #[default]
    None,
    WindowActive {
        window: WindowId,
    },
    WindowClosed {
        window: WindowId,
    },
    BrowserTabClosed {
        endpoint_port: u16,
        target_id: String,
    },
    ElementPresent {
        window: WindowId,
        query: UiQuery,
    },
    ElementValueEquals {
        target: UiTargetRef,
        expected: String,
    },
    FileExists {
        path: PathBuf,
    },
    /// Passes once the active page DOM changes (via `MutationObserver` or semantic signature).
    AssertDomChange {
        endpoint_port: u16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_id: Option<String>,
    },
    /// Passes once pixels change in `rect` (or primary monitor) by at least `min_change_ratio_bps` (1/100%).
    AssertScreenChange {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<Rect>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_change_ratio_bps: Option<u16>,
    },
    /// Passes once either the active window or focused UIA element changes.
    AssertFocusChanged,
}

impl VerificationSpec {
    /// Returns `true` when verifying this assertion requires capturing pre-action state.
    #[must_use]
    pub const fn needs_baseline(&self) -> bool {
        matches!(
            self,
            Self::AssertDomChange { .. }
                | Self::AssertScreenChange { .. }
                | Self::AssertFocusChanged
        )
    }

    /// Validates assertion arguments before orchestration.
    pub fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::AssertDomChange { endpoint_port, .. } if *endpoint_port == 0 => {
                Err(CoreError::InvalidArgument {
                    field: "verification.endpoint_port",
                    reason: "CDP port must be non-zero".to_string(),
                })
            }
            Self::AssertScreenChange {
                rect,
                min_change_ratio_bps,
            } => {
                if let Some(r) = rect
                    && !r.is_valid()
                {
                    return Err(CoreError::InvalidArgument {
                        field: "verification.rect",
                        reason: "rect must satisfy left < right and top < bottom".to_string(),
                    });
                }
                if let Some(bps) = min_change_ratio_bps
                    && !(1..=10_000).contains(bps)
                {
                    return Err(CoreError::InvalidArgument {
                        field: "verification.min_change_ratio_bps",
                        reason: "min_change_ratio_bps must be within 1..=10000".to_string(),
                    });
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

/// Single executable step in a task plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionStep {
    pub id: ActionId,
    pub action: ActionKind,
    pub timeout_ms: u64,
    #[serde(default)]
    pub verification: VerificationSpec,
}

/// Failure category guiding recovery decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FailureClass {
    Transient,
    StaleTarget,
    Timeout,
    PermissionDenied,
    ValidationFailed,
    Cancelled,
    Fatal,
}

impl FailureClass {
    /// Returns `true` only when retrying a safe action may succeed.
    #[must_use]
    pub const fn is_retryable(self) -> bool {
        matches!(self, Self::Transient | Self::StaleTarget | Self::Timeout)
    }
}

impl fmt::Display for FailureClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Transient => "TRANSIENT",
            Self::StaleTarget => "STALE_TARGET",
            Self::Timeout => "TIMEOUT",
            Self::PermissionDenied => "PERMISSION_DENIED",
            Self::ValidationFailed => "VALIDATION_FAILED",
            Self::Cancelled => "CANCELLED",
            Self::Fatal => "FATAL",
        };
        f.write_str(s)
    }
}
