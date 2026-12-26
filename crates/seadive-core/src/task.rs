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
const MAX_ANNOTATIONS: usize = 64;
const MAX_ANNOTATION_COORD: i32 = 32_768;
const MAX_ANNOTATION_RADIUS: i32 = 2_000;
const MAX_ANNOTATION_POINTS: usize = 128;
const MAX_ANNOTATION_PATH_CHARS: usize = 8_192;
const MAX_ANNOTATION_SVG_BYTES: usize = 32_768;
const MAX_SPOTLIGHT_CUTOUTS: usize = 8;
pub const MAX_SPOTLIGHT_OPACITY_BPS: u16 = 6_500;
const MAX_OVERLAY_TTL_MS: u32 = 600_000;
const MAX_OVERLAY_ID_CHARS: usize = 64;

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

/// Parses `#RRGGBB` or `#RRGGBBAA` into `[r, g, b, a]` bytes without allocations.
#[must_use]
pub fn parse_hex_color(raw: &str) -> Option<[u8; 4]> {
    let hex = raw.trim().strip_prefix('#')?;
    let bytes = hex.as_bytes();
    let nibble = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(10 + (b - b'a')),
            b'A'..=b'F' => Some(10 + (b - b'A')),
            _ => None,
        }
    };
    let byte_at = |idx: usize| -> Option<u8> {
        Some((nibble(*bytes.get(idx)?)? << 4) | nibble(*bytes.get(idx + 1)?)?)
    };
    match bytes.len() {
        6 => Some([byte_at(0)?, byte_at(2)?, byte_at(4)?, 255]),
        8 => Some([byte_at(0)?, byte_at(2)?, byte_at(4)?, byte_at(6)?]),
        _ => None,
    }
}

fn validate_overlay_ident(raw: &str, field: &'static str) -> Result<(), CoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_OVERLAY_ID_CHARS {
        return Err(CoreError::InvalidArgument {
            field,
            reason: format!("identifier must be 1..={MAX_OVERLAY_ID_CHARS} chars"),
        });
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    {
        return Err(CoreError::InvalidArgument {
            field,
            reason: "identifier may only contain ASCII alphanumeric, '-', '_', '.', ':'"
                .to_string(),
        });
    }
    Ok(())
}

fn validate_annotation_coord(pt: ScreenPoint, field: &'static str) -> Result<(), CoreError> {
    if !(-MAX_ANNOTATION_COORD..=MAX_ANNOTATION_COORD).contains(&pt.x)
        || !(-MAX_ANNOTATION_COORD..=MAX_ANNOTATION_COORD).contains(&pt.y)
    {
        return Err(CoreError::InvalidArgument {
            field,
            reason: format!("coordinate exceeds +/-{MAX_ANNOTATION_COORD}"),
        });
    }
    Ok(())
}

fn validate_annotation_rect(r: Rect, field: &'static str) -> Result<(), CoreError> {
    validate_annotation_coord(
        ScreenPoint {
            x: r.left,
            y: r.top,
        },
        field,
    )?;
    validate_annotation_coord(
        ScreenPoint {
            x: r.right,
            y: r.bottom,
        },
        field,
    )?;
    if !r.is_valid() {
        return Err(CoreError::InvalidArgument {
            field,
            reason: "rect must satisfy left < right and top < bottom".to_string(),
        });
    }
    Ok(())
}

const fn is_false_flag(v: &bool) -> bool {
    !*v
}

const fn is_zero_i16(v: &i16) -> bool {
    *v == 0
}

const fn is_anim_none(v: &OverlayAnimation) -> bool {
    matches!(v, OverlayAnimation::None)
}

/// Update semantics for [`ActionKind::AnnotateScreen`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationMode {
    /// Replace the target layer (or entire overlay when `layer` is `None`).
    #[default]
    Replace,
    /// Add or update items by `id` while leaving untouched items on screen.
    Upsert,
    /// Remove specific item `ids` or the named `layer`.
    Remove,
}

/// Arrowhead style for [`AnnotationShape::Arrow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowHeadStyle {
    #[default]
    End,
    None,
    Both,
    Curved,
}

/// Self-terminating CPU animation style for overlay elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayAnimation {
    #[default]
    None,
    FadeIn,
    Pulse,
    DrawIn,
}

/// Coordinate anchor keeping overlays locked to moving/resizing windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OverlayAnchor {
    #[default]
    Screen,
    Window {
        window: WindowId,
    },
}

/// Cutout shape punched out of an [`OverlaySpotlight`] scrim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpotlightShape {
    #[default]
    RoundedBox,
    Circle,
}

/// Single illuminated hole inside an [`OverlaySpotlight`] backdrop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpotlightCutout {
    pub rect: Rect,
    #[serde(default)]
    pub shape: SpotlightShape,
}

/// Anti-spoofing-capped translucent backdrop dimming everything except `cutouts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverlaySpotlight {
    pub cutouts: Vec<SpotlightCutout>,
    /// Dimming opacity in basis points (`500..=6500`, hard-capped at `65%` so real UI stays visible).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dim_opacity_bps: Option<u16>,
}

impl OverlaySpotlight {
    /// Validates cutout count, coordinate bounds, and anti-spoofing opacity cap.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.cutouts.is_empty() || self.cutouts.len() > MAX_SPOTLIGHT_CUTOUTS {
            return Err(CoreError::InvalidArgument {
                field: "action.spotlight.cutouts",
                reason: format!("cutouts count must be 1..={MAX_SPOTLIGHT_CUTOUTS}"),
            });
        }
        for c in &self.cutouts {
            validate_annotation_rect(c.rect, "action.spotlight.cutouts.rect")?;
        }
        if let Some(bps) = self.dim_opacity_bps
            && !(500..=MAX_SPOTLIGHT_OPACITY_BPS).contains(&bps)
        {
            return Err(CoreError::InvalidArgument {
                field: "action.spotlight.dim_opacity_bps",
                reason: format!("dim_opacity_bps must be within 500..={MAX_SPOTLIGHT_OPACITY_BPS}"),
            });
        }
        Ok(())
    }
}

/// Visual shape drawn by [`ActionKind::AnnotateScreen`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationShape {
    #[default]
    #[serde(alias = "rectangle", alias = "rounded_box")]
    Box,
    #[serde(alias = "circle_highlight")]
    Circle,
    Ellipse,
    Line,
    Arrow,
    Polyline,
    Spline,
    Arc,
    #[serde(alias = "quadratic_bezier", alias = "cubic_bezier")]
    Bezier,
    Path,
    Text,
    Badge,
    Card,
    Progress,
    Svg,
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

/// Single shape, arrow, curve, HUD widget, label, or sanitized SVG item inside [`ActionKind::AnnotateScreen`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenAnnotation {
    #[serde(default)]
    pub shape: AnnotationShape,
    #[serde(default)]
    pub color: AnnotationColor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
    #[serde(default, alias = "center", skip_serializing_if = "Option::is_none")]
    pub point: Option<ScreenPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rx: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ry: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_deg: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_deg: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<ScreenPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<ScreenPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<ScreenPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control2: Option<ScreenPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<ScreenPoint>>,
    #[serde(default, skip_serializing_if = "is_false_flag")]
    pub closed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub d: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg: Option<String>,
    #[serde(default, alias = "text", skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_pct: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_hex: Option<String>,
    /// Stroke thickness in tenths of a pixel (`5..=240`, e.g. `30` = `3.0 px`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_width_tenths: Option<u16>,
    #[serde(default, skip_serializing_if = "is_false_flag")]
    pub dashed: bool,
    #[serde(default, skip_serializing_if = "is_false_flag")]
    pub filled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity_pct: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<u8>,
    #[serde(default, skip_serializing_if = "is_false_flag")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrow_head: Option<ArrowHeadStyle>,
    #[serde(default, skip_serializing_if = "is_zero_i16")]
    pub z_index: i16,
    #[serde(default, skip_serializing_if = "is_zero_i16")]
    pub rotation_deg: i16,
    #[serde(default, skip_serializing_if = "is_anim_none")]
    pub animation: OverlayAnimation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_ms: Option<u32>,
}

impl ScreenAnnotation {
    /// Resolves bounding rectangle from explicit `rect` or centered `point` + `radius`/`rx`/`ry`.
    #[must_use]
    pub fn resolved_rect(&self) -> Option<Rect> {
        if let Some(r) = self.rect {
            return r.is_valid().then_some(r);
        }
        let pt = self.point?;
        let rx = self
            .rx
            .or(self.radius)
            .unwrap_or(24)
            .clamp(4, MAX_ANNOTATION_RADIUS);
        let ry = self
            .ry
            .or(self.radius)
            .unwrap_or(24)
            .clamp(4, MAX_ANNOTATION_RADIUS);
        Some(Rect {
            left: pt.x.saturating_sub(rx),
            top: pt.y.saturating_sub(ry),
            right: pt.x.saturating_add(rx),
            bottom: pt.y.saturating_add(ry),
        })
    }

    fn validate(&self) -> Result<(), CoreError> {
        if let Some(id) = &self.id {
            validate_overlay_ident(id, "action.annotations.id")?;
        }
        if let Some(pt) = self.point {
            validate_annotation_coord(pt, "action.annotations.point")?;
        }
        if let Some(from) = self.from {
            validate_annotation_coord(from, "action.annotations.from")?;
        }
        if let Some(to) = self.to {
            validate_annotation_coord(to, "action.annotations.to")?;
        }
        if let Some(c) = self.control {
            validate_annotation_coord(c, "action.annotations.control")?;
        }
        if let Some(c2) = self.control2 {
            validate_annotation_coord(c2, "action.annotations.control2")?;
        }
        if let Some(radius) = self.radius
            && !(4..=MAX_ANNOTATION_RADIUS).contains(&radius)
        {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.radius",
                reason: format!("radius must be within 4..={MAX_ANNOTATION_RADIUS}"),
            });
        }
        if let Some(rx) = self.rx
            && !(4..=MAX_ANNOTATION_RADIUS).contains(&rx)
        {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.rx",
                reason: format!("rx must be within 4..={MAX_ANNOTATION_RADIUS}"),
            });
        }
        if let Some(ry) = self.ry
            && !(4..=MAX_ANNOTATION_RADIUS).contains(&ry)
        {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.ry",
                reason: format!("ry must be within 4..={MAX_ANNOTATION_RADIUS}"),
            });
        }
        if let Some(label) = &self.label
            && label.chars().count() > 240
        {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.label",
                reason: "annotation label exceeds 240 chars".to_string(),
            });
        }
        if let Some(val) = &self.value
            && val.chars().count() > 160
        {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.value",
                reason: "annotation value exceeds 160 chars".to_string(),
            });
        }
        if let Some(hex) = &self.stroke_hex
            && parse_hex_color(hex).is_none()
        {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.stroke_hex",
                reason: "expected #RRGGBB or #RRGGBBAA hex color".to_string(),
            });
        }
        if let Some(hex) = &self.fill_hex
            && parse_hex_color(hex).is_none()
        {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.fill_hex",
                reason: "expected #RRGGBB or #RRGGBBAA hex color".to_string(),
            });
        }
        if let Some(sw) = self.stroke_width_tenths
            && !(5..=240).contains(&sw)
        {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.stroke_width_tenths",
                reason: "stroke_width_tenths must be within 5..=240".to_string(),
            });
        }
        if let Some(op) = self.opacity_pct
            && !(5..=100).contains(&op)
        {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.opacity_pct",
                reason: "opacity_pct must be within 5..=100".to_string(),
            });
        }
        if let Some(fs) = self.font_size
            && !(9..=96).contains(&fs)
        {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.font_size",
                reason: "font_size must be within 9..=96".to_string(),
            });
        }
        if let Some(pct) = self.progress_pct
            && pct > 100
        {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.progress_pct",
                reason: "progress_pct must be within 0..=100".to_string(),
            });
        }
        if !(-100..=100).contains(&self.z_index) {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.z_index",
                reason: "z_index must be within -100..=100".to_string(),
            });
        }
        if !(-360..=360).contains(&self.rotation_deg) {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.rotation_deg",
                reason: "rotation_deg must be within -360..=360".to_string(),
            });
        }
        if let Some(ttl) = self.ttl_ms
            && !(100..=MAX_OVERLAY_TTL_MS).contains(&ttl)
        {
            return Err(CoreError::InvalidArgument {
                field: "action.annotations.ttl_ms",
                reason: format!("ttl_ms must be within 100..={MAX_OVERLAY_TTL_MS}"),
            });
        }
        if let Some(r) = self.rect {
            validate_annotation_rect(r, "action.annotations.rect")?;
        }
        match self.shape {
            AnnotationShape::Box | AnnotationShape::Circle | AnnotationShape::Ellipse => {
                if self.resolved_rect().is_none() {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations",
                        reason: "box/circle/ellipse requires valid rect or point".to_string(),
                    });
                }
            }
            AnnotationShape::Arrow | AnnotationShape::Line => match (self.from, self.to) {
                (Some(a), Some(b)) if a != b => {}
                _ => {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations",
                        reason: "arrow/line requires distinct 'from' and 'to' points".to_string(),
                    });
                }
            },
            AnnotationShape::Polyline | AnnotationShape::Spline => {
                let min_pts = if matches!(self.shape, AnnotationShape::Spline) {
                    3
                } else {
                    2
                };
                let Some(pts) = &self.points else {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations.points",
                        reason: "polyline/spline requires 'points'".to_string(),
                    });
                };
                if !(min_pts..=MAX_ANNOTATION_POINTS).contains(&pts.len()) {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations.points",
                        reason: format!(
                            "points count must be within {min_pts}..={MAX_ANNOTATION_POINTS}"
                        ),
                    });
                }
                for pt in pts {
                    validate_annotation_coord(*pt, "action.annotations.points")?;
                }
            }
            AnnotationShape::Arc => {
                let Some(_pt) = self.point else {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations.point",
                        reason: "arc requires center 'point'".to_string(),
                    });
                };
                let rx = self.rx.or(self.radius).unwrap_or(0);
                let ry = self.ry.or(self.radius).unwrap_or(0);
                if !(4..=MAX_ANNOTATION_RADIUS).contains(&rx)
                    || !(4..=MAX_ANNOTATION_RADIUS).contains(&ry)
                {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations",
                        reason: "arc requires rx/ry or radius within bounds".to_string(),
                    });
                }
                let s = self.start_deg.unwrap_or(0);
                let e = self.end_deg.unwrap_or(180);
                if !(-720..=720).contains(&s) || !(-720..=720).contains(&e) || s == e {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations",
                        reason: "arc start_deg/end_deg must be distinct and within -720..=720"
                            .to_string(),
                    });
                }
            }
            AnnotationShape::Bezier => {
                if self.from.is_none() || self.control.is_none() || self.to.is_none() {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations",
                        reason: "bezier requires from, control, and to points".to_string(),
                    });
                }
            }
            AnnotationShape::Path => {
                let Some(d) = self.d.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations.d",
                        reason: "path requires non-empty SVG path 'd' string".to_string(),
                    });
                };
                if d.len() > MAX_ANNOTATION_PATH_CHARS {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations.d",
                        reason: format!("path 'd' exceeds {MAX_ANNOTATION_PATH_CHARS} bytes"),
                    });
                }
                if !d.bytes().all(|b| {
                    matches!(
                        b,
                        b'0'..=b'9'
                            | b'.'
                            | b','
                            | b'-'
                            | b'+'
                            | b'e'
                            | b'E'
                            | b' '
                            | b'\t'
                            | b'\n'
                            | b'\r'
                            | b'M'
                            | b'm'
                            | b'L'
                            | b'l'
                            | b'H'
                            | b'h'
                            | b'V'
                            | b'v'
                            | b'C'
                            | b'c'
                            | b'S'
                            | b's'
                            | b'Q'
                            | b'q'
                            | b'T'
                            | b't'
                            | b'Z'
                            | b'z'
                    )
                }) {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations.d",
                        reason: "path 'd' contains unsupported command or character".to_string(),
                    });
                }
            }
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
            AnnotationShape::Badge => {
                let has_badge = self.step.is_some()
                    || self.label.as_deref().is_some_and(|s| !s.trim().is_empty());
                if !has_badge || self.resolved_rect().is_none() {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations",
                        reason: "badge requires step or label and point or rect".to_string(),
                    });
                }
            }
            AnnotationShape::Card => {
                let has_body = self.label.as_deref().is_some_and(|s| !s.trim().is_empty())
                    || self.value.as_deref().is_some_and(|s| !s.trim().is_empty());
                if !has_body || self.resolved_rect().is_none() {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations",
                        reason: "card requires label or value and point or rect".to_string(),
                    });
                }
            }
            AnnotationShape::Progress => {
                if self.rect.is_none() || self.progress_pct.is_none() {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations",
                        reason: "progress requires rect and progress_pct (0..=100)".to_string(),
                    });
                }
            }
            AnnotationShape::Svg => {
                let Some(svg) = self.svg.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations.svg",
                        reason: "svg shape requires non-empty 'svg' markup".to_string(),
                    });
                };
                if svg.len() > MAX_ANNOTATION_SVG_BYTES {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations.svg",
                        reason: format!("svg exceeds max {MAX_ANNOTATION_SVG_BYTES} bytes"),
                    });
                }
                if self.rect.is_none() {
                    return Err(CoreError::InvalidArgument {
                        field: "action.annotations.rect",
                        reason: "svg shape requires explicit bounding 'rect'".to_string(),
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
        #[serde(default)]
        mode: AnnotationMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ids: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ttl_ms: Option<u32>,
        #[serde(default)]
        anchor: OverlayAnchor,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spotlight: Option<OverlaySpotlight>,
        #[serde(default, skip_serializing_if = "is_false_flag")]
        verify_overlay: bool,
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
                mode,
                layer,
                ids,
                ttl_ms,
                anchor,
                spotlight,
                ..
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
                if let Some(layer_name) = layer {
                    validate_overlay_ident(layer_name, "action.layer")?;
                }
                if ids.len() > MAX_ANNOTATIONS {
                    return Err(CoreError::InvalidArgument {
                        field: "action.ids",
                        reason: format!("ids count exceeds max {MAX_ANNOTATIONS}"),
                    });
                }
                for id in ids {
                    validate_overlay_ident(id, "action.ids")?;
                }
                if let Some(ttl) = ttl_ms
                    && !(100..=MAX_OVERLAY_TTL_MS).contains(ttl)
                {
                    return Err(CoreError::InvalidArgument {
                        field: "action.ttl_ms",
                        reason: format!("ttl_ms must be within 100..={MAX_OVERLAY_TTL_MS}"),
                    });
                }
                if let OverlayAnchor::Window { window } = anchor
                    && window.0 == 0
                {
                    return Err(CoreError::InvalidArgument {
                        field: "action.anchor.window",
                        reason: "window anchor handle must be nonzero".to_string(),
                    });
                }
                if let Some(sp) = spotlight {
                    sp.validate()?;
                }
                let has_text = title.as_deref().is_some_and(|t| !t.trim().is_empty())
                    || message.as_deref().is_some_and(|m| !m.trim().is_empty());
                match mode {
                    AnnotationMode::Remove => {
                        if !*clear && ids.is_empty() && layer.is_none() {
                            return Err(CoreError::InvalidArgument {
                                field: "action.ids",
                                reason: "remove mode requires ids, layer, or clear=true"
                                    .to_string(),
                            });
                        }
                    }
                    AnnotationMode::Replace | AnnotationMode::Upsert => {
                        if !*clear && annotations.is_empty() && !has_text && spotlight.is_none() {
                            return Err(CoreError::InvalidArgument {
                                field: "action.annotations",
                                reason: "annotate_screen requires annotations, spotlight, title/message, or clear=true"
                                    .to_string(),
                            });
                        }
                    }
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
