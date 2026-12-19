//! Parametric vector-to-pixel compiler and visual ink pixel-diff analyzer (`#![forbid(unsafe_code)]`).

use std::fmt::Write;

use seadive_core::{CanvasPrimitive, CapturedFrame, Rect, ScreenPoint};

/// Compiled screen-space pointer stroke ready for smooth mouse drag execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledStroke {
    pub label: String,
    pub points: Vec<ScreenPoint>,
    pub bbox: Rect,
}

/// Quantitative comparison of screen pixels before and after drawing strokes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InkChangeSummary {
    pub changed_pixels: usize,
    pub sampled_pixels: usize,
    pub changed_bbox: Option<Rect>,
}

/// Per-stroke interior pixel verification report checking whether curves actually painted along their paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrokeRenderReport {
    pub total_strokes: usize,
    pub strokes_with_interior_ink: usize,
    pub expected_bbox: Option<Rect>,
    pub missing_labels: Vec<String>,
}

struct CanvasTransform {
    origin_x: f64,
    origin_y: f64,
    scale_x: f64,
    scale_y: f64,
    clamp_rect: Rect,
}

impl CanvasTransform {
    fn new(canvas_rect: Rect, preserve_aspect: bool) -> Self {
        let inset = 2;
        let clamp_rect = if canvas_rect.width() > 8 && canvas_rect.height() > 8 {
            Rect {
                left: canvas_rect.left + inset,
                top: canvas_rect.top + inset,
                right: canvas_rect.right - inset,
                bottom: canvas_rect.bottom - inset,
            }
        } else {
            canvas_rect
        };
        let cw = f64::from(clamp_rect.width().max(1));
        let ch = f64::from(clamp_rect.height().max(1));
        if preserve_aspect {
            let side = cw.min(ch);
            let ox = f64::from(clamp_rect.left) + (cw - side) * 0.5;
            let oy = f64::from(clamp_rect.top) + (ch - side) * 0.5;
            Self {
                origin_x: ox,
                origin_y: oy,
                scale_x: side / 1000.0,
                scale_y: side / 1000.0,
                clamp_rect,
            }
        } else {
            Self {
                origin_x: f64::from(clamp_rect.left),
                origin_y: f64::from(clamp_rect.top),
                scale_x: cw / 1000.0,
                scale_y: ch / 1000.0,
                clamp_rect,
            }
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    fn map_f64(&self, nx: f64, ny: f64) -> ScreenPoint {
        let sx = (self.origin_x + nx * self.scale_x).round() as i32;
        let sy = (self.origin_y + ny * self.scale_y).round() as i32;
        ScreenPoint {
            x: sx.clamp(self.clamp_rect.left, self.clamp_rect.right),
            y: sy.clamp(self.clamp_rect.top, self.clamp_rect.bottom),
        }
    }

    fn map_pt(&self, pt: ScreenPoint) -> ScreenPoint {
        self.map_f64(f64::from(pt.x), f64::from(pt.y))
    }
}

fn push_dedup(pts: &mut Vec<ScreenPoint>, p: ScreenPoint) {
    if pts.last().copied() != Some(p) {
        pts.push(p);
    }
}

fn compute_points_bbox(pts: &[ScreenPoint]) -> Rect {
    let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for pt in pts {
        l = l.min(pt.x);
        t = t.min(pt.y);
        r = r.max(pt.x);
        b = b.max(pt.y);
    }
    if l > r || t > b {
        Rect::default()
    } else {
        Rect {
            left: l,
            top: t,
            right: r.max(l + 1),
            bottom: b.max(t + 1),
        }
    }
}

fn catmull_rom(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

fn sample_ellipse_arc(
    tx: &CanvasTransform,
    center: ScreenPoint,
    rx: i32,
    ry: i32,
    start_deg: i32,
    end_deg: i32,
    close_loop: bool,
) -> Vec<ScreenPoint> {
    let span = (end_deg - start_deg).abs();
    let max_r_px = (f64::from(rx) * tx.scale_x).max(f64::from(ry) * tx.scale_y);
    let target_steps =
        ((max_r_px * (span as f64).to_radians() / 12.0).ceil() as usize).clamp(10, 48);
    let steps = if span >= 360 {
        target_steps.max(24)
    } else {
        target_steps
    };

    let mut pts = Vec::with_capacity(steps + 2);
    let start_rad = f64::from(start_deg).to_radians();
    let sweep_rad = f64::from(end_deg - start_deg).to_radians();
    let cx = f64::from(center.x);
    let cy = f64::from(center.y);
    let frx = f64::from(rx);
    let fry = f64::from(ry);

    for i in 0..=steps {
        let frac = i as f64 / steps as f64;
        let angle = start_rad + sweep_rad * frac;
        let nx = cx + frx * angle.cos();
        let ny = cy + fry * angle.sin();
        push_dedup(&mut pts, tx.map_f64(nx, ny));
    }
    if close_loop
        && let Some(&first) = pts.first()
        && pts.last().copied() != Some(first)
    {
        pts.push(first);
    }
    pts
}

fn compile_spline(tx: &CanvasTransform, raw_pts: &[ScreenPoint], closed: bool) -> Vec<ScreenPoint> {
    if raw_pts.len() < 3 {
        return raw_pts.iter().map(|&p| tx.map_pt(p)).collect();
    }
    let n = raw_pts.len();
    let mut ctrl: Vec<(f64, f64)> = Vec::with_capacity(n + 3);
    if closed {
        ctrl.push((f64::from(raw_pts[n - 1].x), f64::from(raw_pts[n - 1].y)));
        for p in raw_pts {
            ctrl.push((f64::from(p.x), f64::from(p.y)));
        }
        ctrl.push((f64::from(raw_pts[0].x), f64::from(raw_pts[0].y)));
        ctrl.push((f64::from(raw_pts[1].x), f64::from(raw_pts[1].y)));
    } else {
        let p0 = (f64::from(raw_pts[0].x), f64::from(raw_pts[0].y));
        let p1 = (f64::from(raw_pts[1].x), f64::from(raw_pts[1].y));
        let pn1 = (f64::from(raw_pts[n - 2].x), f64::from(raw_pts[n - 2].y));
        let pn = (f64::from(raw_pts[n - 1].x), f64::from(raw_pts[n - 1].y));
        ctrl.push((2.0 * p0.0 - p1.0, 2.0 * p0.1 - p1.1));
        for p in raw_pts {
            ctrl.push((f64::from(p.x), f64::from(p.y)));
        }
        ctrl.push((2.0 * pn.0 - pn1.0, 2.0 * pn.1 - pn1.1));
    }

    const SUBDIV: usize = 8;
    let spans = if closed { n } else { n - 1 };
    let mut out = Vec::with_capacity(spans * SUBDIV + 2);
    for seg in 0..spans {
        let (p0, p1, p2, p3) = (ctrl[seg], ctrl[seg + 1], ctrl[seg + 2], ctrl[seg + 3]);
        for s in 0..SUBDIV {
            let t = s as f64 / SUBDIV as f64;
            let nx = catmull_rom(p0.0, p1.0, p2.0, p3.0, t);
            let ny = catmull_rom(p0.1, p1.1, p2.1, p3.1, t);
            push_dedup(&mut out, tx.map_f64(nx, ny));
        }
    }
    let last_src = if closed { raw_pts[0] } else { raw_pts[n - 1] };
    push_dedup(&mut out, tx.map_pt(last_src));
    out
}

/// Compiles parametric [`CanvasPrimitive`] strokes inside `canvas_rect` into smooth virtual-screen
/// pointer waypoint strokes ready for mouse actuation.
#[must_use]
pub fn compile_canvas_strokes_to_screen(
    canvas_rect: Rect,
    preserve_aspect: bool,
    strokes: &[CanvasPrimitive],
) -> Vec<CompiledStroke> {
    let tx = CanvasTransform::new(canvas_rect, preserve_aspect);
    let mut out = Vec::with_capacity(strokes.len());

    for stroke in strokes {
        let (label, mut points) = match stroke {
            CanvasPrimitive::Line { from, to } => (
                format!("Line({},{})->({},{})", from.x, from.y, to.x, to.y),
                vec![tx.map_pt(*from), tx.map_pt(*to)],
            ),
            CanvasPrimitive::Polyline { points, closed } => {
                let mut mapped = Vec::with_capacity(points.len() + usize::from(*closed));
                for &pt in points {
                    push_dedup(&mut mapped, tx.map_pt(pt));
                }
                if *closed
                    && mapped.len() >= 2
                    && let Some(&first) = mapped.first()
                    && mapped.last().copied() != Some(first)
                {
                    mapped.push(first);
                }
                (
                    format!("Polyline(n={},closed={closed})", points.len()),
                    mapped,
                )
            }
            CanvasPrimitive::Spline { points, closed } => (
                format!("Spline(n={},closed={closed})", points.len()),
                compile_spline(&tx, points, *closed),
            ),
            CanvasPrimitive::Circle { center, radius } => (
                format!("Circle(c=({},{}),r={radius})", center.x, center.y),
                sample_ellipse_arc(&tx, *center, *radius, *radius, 0, 360, true),
            ),
            CanvasPrimitive::Ellipse { center, rx, ry } => (
                format!("Ellipse(c=({},{}),{rx}x{ry})", center.x, center.y),
                sample_ellipse_arc(&tx, *center, *rx, *ry, 0, 360, true),
            ),
            CanvasPrimitive::Arc {
                center,
                rx,
                ry,
                start_deg,
                end_deg,
            } => (
                format!("Arc(c=({},{}),{start_deg}..{end_deg})", center.x, center.y),
                sample_ellipse_arc(&tx, *center, *rx, *ry, *start_deg, *end_deg, false),
            ),
            CanvasPrimitive::Rect {
                left,
                top,
                right,
                bottom,
            } => {
                let tl = tx.map_pt(ScreenPoint { x: *left, y: *top });
                let tr = tx.map_pt(ScreenPoint { x: *right, y: *top });
                let br = tx.map_pt(ScreenPoint {
                    x: *right,
                    y: *bottom,
                });
                let bl = tx.map_pt(ScreenPoint {
                    x: *left,
                    y: *bottom,
                });
                (
                    format!("Rect({left},{top}..{right},{bottom})"),
                    vec![tl, tr, br, bl, tl],
                )
            }
            CanvasPrimitive::QuadraticBezier {
                start,
                control,
                end,
            } => {
                const STEPS: usize = 16;
                let mut mapped = Vec::with_capacity(STEPS + 1);
                for i in 0..=STEPS {
                    let t = i as f64 / STEPS as f64;
                    let u = 1.0 - t;
                    let nx = u * u * f64::from(start.x)
                        + 2.0 * u * t * f64::from(control.x)
                        + t * t * f64::from(end.x);
                    let ny = u * u * f64::from(start.y)
                        + 2.0 * u * t * f64::from(control.y)
                        + t * t * f64::from(end.y);
                    push_dedup(&mut mapped, tx.map_f64(nx, ny));
                }
                (
                    format!("QuadBezier({},{})->({},{})", start.x, start.y, end.x, end.y),
                    mapped,
                )
            }
        };

        if points.len() == 1 {
            let p = points[0];
            points.push(ScreenPoint {
                x: (p.x + 1).clamp(tx.clamp_rect.left, tx.clamp_rect.right),
                y: p.y,
            });
        }
        let bbox = compute_points_bbox(&points);
        out.push(CompiledStroke {
            label,
            points,
            bbox,
        });
    }

    out
}

/// Formats a compact mathematical summary of compiled screen pointer strokes for planner feedback.
#[must_use]
pub fn describe_compiled_strokes(strokes: &[CompiledStroke]) -> String {
    if strokes.is_empty() {
        return "0 strokes".to_string();
    }
    let total_pts: usize = strokes.iter().map(|s| s.points.len()).sum();
    let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for s in strokes {
        if s.bbox.is_valid() {
            l = l.min(s.bbox.left);
            t = t.min(s.bbox.top);
            r = r.max(s.bbox.right);
            b = b.max(s.bbox.bottom);
        }
    }
    let mut summary = String::with_capacity(256);
    if l < r && t < b {
        let _ = write!(
            summary,
            "strokes={} pts={} screen_bbox=[{l},{t}..{r},{b}] | ",
            strokes.len(),
            total_pts
        );
    } else {
        let _ = write!(
            summary,
            "strokes={} pts={} screen_bbox=invalid | ",
            strokes.len(),
            total_pts
        );
    }
    for (idx, st) in strokes.iter().take(12).enumerate() {
        if idx > 0 {
            summary.push_str("; ");
        }
        if let (Some(a), Some(z)) = (st.points.first(), st.points.last()) {
            let _ = write!(
                summary,
                "{}:({}, {})->({}, {})",
                st.label, a.x, a.y, z.x, z.y
            );
        }
    }
    if strokes.len() > 12 {
        let _ = write!(summary, "; +{} more", strokes.len() - 12);
    }
    summary
}

/// Computes changed pixels and screen bounding box between pre-draw and post-draw frames.
#[must_use]
pub fn compute_ink_change_summary(
    before: &CapturedFrame,
    before_origin: ScreenPoint,
    after: &CapturedFrame,
    after_origin: ScreenPoint,
    roi: Option<Rect>,
) -> InkChangeSummary {
    if before.width == 0
        || before.height == 0
        || after.width == 0
        || after.height == 0
        || before.bgra_pixels.len() != CapturedFrame::expected_len(before.width, before.height)
        || after.bgra_pixels.len() != CapturedFrame::expected_len(after.width, after.height)
    {
        return InkChangeSummary {
            changed_pixels: 0,
            sampled_pixels: 0,
            changed_bbox: None,
        };
    }

    let b_rect = Rect {
        left: before_origin.x,
        top: before_origin.y,
        right: before_origin.x.saturating_add(before.width as i32),
        bottom: before_origin.y.saturating_add(before.height as i32),
    };
    let a_rect = Rect {
        left: after_origin.x,
        top: after_origin.y,
        right: after_origin.x.saturating_add(after.width as i32),
        bottom: after_origin.y.saturating_add(after.height as i32),
    };
    let mut inter = Rect {
        left: b_rect.left.max(a_rect.left),
        top: b_rect.top.max(a_rect.top),
        right: b_rect.right.min(a_rect.right),
        bottom: b_rect.bottom.min(a_rect.bottom),
    };
    if let Some(r) = roi {
        inter = Rect {
            left: inter.left.max(r.left),
            top: inter.top.max(r.top),
            right: inter.right.min(r.right),
            bottom: inter.bottom.min(r.bottom),
        };
    }
    if inter.right <= inter.left || inter.bottom <= inter.top {
        return InkChangeSummary {
            changed_pixels: 0,
            sampled_pixels: 0,
            changed_bbox: None,
        };
    }

    const STRIDE: i32 = 2;
    const CHANNEL_THRESH: u8 = 20;
    let bw = before.width as usize;
    let aw = after.width as usize;
    let mut changed = 0usize;
    let mut sampled = 0usize;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);

    let mut sy = inter.top;
    while sy < inter.bottom {
        let by = (sy - before_origin.y) as usize;
        let ay = (sy - after_origin.y) as usize;
        let b_row = by * bw * 4;
        let a_row = ay * aw * 4;

        let mut sx = inter.left;
        while sx < inter.right {
            let bx = (sx - before_origin.x) as usize;
            let ax = (sx - after_origin.x) as usize;
            let bi = b_row + bx * 4;
            let ai = a_row + ax * 4;
            if bi + 3 < before.bgra_pixels.len() && ai + 3 < after.bgra_pixels.len() {
                sampled += 1;
                let db = before.bgra_pixels[bi].abs_diff(after.bgra_pixels[ai]);
                let dg = before.bgra_pixels[bi + 1].abs_diff(after.bgra_pixels[ai + 1]);
                let dr = before.bgra_pixels[bi + 2].abs_diff(after.bgra_pixels[ai + 2]);
                if db >= CHANNEL_THRESH || dg >= CHANNEL_THRESH || dr >= CHANNEL_THRESH {
                    changed += 1;
                    min_x = min_x.min(sx);
                    min_y = min_y.min(sy);
                    max_x = max_x.max(sx);
                    max_y = max_y.max(sy);
                }
            }
            sx += STRIDE;
        }
        sy += STRIDE;
    }

    let changed_bbox = if changed > 0 {
        Some(Rect {
            left: min_x,
            top: min_y,
            right: max_x.saturating_add(STRIDE),
            bottom: max_y.saturating_add(STRIDE),
        })
    } else {
        None
    };

    InkChangeSummary {
        changed_pixels: changed
            .saturating_mul((STRIDE * STRIDE) as usize)
            .min(sampled.saturating_mul((STRIDE * STRIDE) as usize)),
        sampled_pixels: sampled,
        changed_bbox,
    }
}

fn has_changed_pixel_near(
    before: &CapturedFrame,
    before_origin: ScreenPoint,
    after: &CapturedFrame,
    after_origin: ScreenPoint,
    pt: ScreenPoint,
    radius: i32,
) -> bool {
    const CHANNEL_THRESH: u8 = 18;
    let bw = before.width as i32;
    let bh = before.height as i32;
    let aw = after.width as i32;
    let ah = after.height as i32;
    let mut dy = -radius;
    while dy <= radius {
        let sy = pt.y + dy;
        let by = sy - before_origin.y;
        let ay = sy - after_origin.y;
        if by >= 0 && by < bh && ay >= 0 && ay < ah {
            let mut dx = -radius;
            while dx <= radius {
                let sx = pt.x + dx;
                let bx = sx - before_origin.x;
                let ax = sx - after_origin.x;
                if bx >= 0 && bx < bw && ax >= 0 && ax < aw {
                    let bi = ((by as usize) * (before.width as usize) + (bx as usize)) * 4;
                    let ai = ((ay as usize) * (after.width as usize) + (ax as usize)) * 4;
                    if bi + 3 < before.bgra_pixels.len() && ai + 3 < after.bgra_pixels.len() {
                        let db = before.bgra_pixels[bi].abs_diff(after.bgra_pixels[ai]);
                        let dg = before.bgra_pixels[bi + 1].abs_diff(after.bgra_pixels[ai + 1]);
                        let dr = before.bgra_pixels[bi + 2].abs_diff(after.bgra_pixels[ai + 2]);
                        if db >= CHANNEL_THRESH || dg >= CHANNEL_THRESH || dr >= CHANNEL_THRESH {
                            return true;
                        }
                    }
                }
                dx += 2;
            }
        }
        dy += 2;
    }
    false
}

/// Checks each compiled stroke's interior waypoints (`1/4`, `1/2`, `3/4` along path) against
/// before/after frames so empty canvases or Shape-tool endpoint boxes are detected numerically.
#[must_use]
pub fn verify_strokes_against_pixels(
    before: &CapturedFrame,
    before_origin: ScreenPoint,
    after: &CapturedFrame,
    after_origin: ScreenPoint,
    strokes: &[CompiledStroke],
) -> StrokeRenderReport {
    let valid_frames = before.width > 0
        && before.height > 0
        && after.width > 0
        && after.height > 0
        && before.bgra_pixels.len() == CapturedFrame::expected_len(before.width, before.height)
        && after.bgra_pixels.len() == CapturedFrame::expected_len(after.width, after.height);

    let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for st in strokes {
        if st.bbox.is_valid() {
            l = l.min(st.bbox.left);
            t = t.min(st.bbox.top);
            r = r.max(st.bbox.right);
            b = b.max(st.bbox.bottom);
        }
    }
    let expected_bbox = (l < r && t < b).then_some(Rect {
        left: l,
        top: t,
        right: r,
        bottom: b,
    });

    if !valid_frames || strokes.is_empty() {
        return StrokeRenderReport {
            total_strokes: strokes.len(),
            strokes_with_interior_ink: 0,
            expected_bbox,
            missing_labels: Vec::new(),
        };
    }

    let mut inked = 0usize;
    let mut missing = Vec::new();
    for st in strokes {
        let pts = &st.points;
        if pts.is_empty() {
            continue;
        }
        let samples: [ScreenPoint; 3] = if pts.len() >= 5 {
            [
                pts[pts.len() / 4],
                pts[pts.len() / 2],
                pts[(pts.len() * 3) / 4],
            ]
        } else if pts.len() == 2 {
            let a = pts[0];
            let z = pts[1];
            let lerp = |t_num: i64, t_den: i64| ScreenPoint {
                x: (i64::from(a.x) + (i64::from(z.x) - i64::from(a.x)) * t_num / t_den) as i32,
                y: (i64::from(a.y) + (i64::from(z.y) - i64::from(a.y)) * t_num / t_den) as i32,
            };
            [lerp(1, 4), lerp(1, 2), lerp(3, 4)]
        } else {
            let mid = pts[pts.len() / 2];
            [mid, pts[1.min(pts.len() - 1)], mid]
        };
        let hit = samples
            .iter()
            .any(|&pt| has_changed_pixel_near(before, before_origin, after, after_origin, pt, 7));
        if hit {
            inked += 1;
        } else if missing.len() < 4 {
            missing.push(st.label.clone());
        }
    }

    StrokeRenderReport {
        total_strokes: strokes.len(),
        strokes_with_interior_ink: inked,
        expected_bbox,
        missing_labels: missing,
    }
}

fn find_contiguous_uniform_rect(
    cols: usize,
    rows: usize,
    stride: usize,
    origin: ScreenPoint,
    mut matches: impl FnMut(usize, usize) -> bool,
) -> Option<Rect> {
    let mut row_counts = vec![0usize; rows];
    for (r, count_slot) in row_counts.iter_mut().enumerate() {
        let ly = r * stride;
        let mut c_hit = 0usize;
        for c in 0..cols {
            if matches(c * stride, ly) {
                c_hit += 1;
            }
        }
        *count_slot = c_hit;
    }

    let min_row_cols = (cols * 35) / 100;
    let (mut best_r0, mut best_r1) = (0usize, 0usize);
    let mut cur_start: Option<usize> = None;
    for (r, &cnt) in row_counts.iter().enumerate() {
        if cnt >= min_row_cols {
            if cur_start.is_none() {
                cur_start = Some(r);
            }
        } else if let Some(s) = cur_start.take()
            && r - s > best_r1 - best_r0
        {
            best_r0 = s;
            best_r1 = r;
        }
    }
    if let Some(s) = cur_start
        && rows - s > best_r1 - best_r0
    {
        best_r0 = s;
        best_r1 = rows;
    }
    let span_rows = best_r1.saturating_sub(best_r0);
    if span_rows * stride < 180 {
        return None;
    }

    let min_col_rows = (span_rows * 65) / 100;
    let mut col_counts = vec![0usize; cols];
    for (c, count_slot) in col_counts.iter_mut().enumerate() {
        let lx = c * stride;
        let mut r_hit = 0usize;
        for r in best_r0..best_r1 {
            if matches(lx, r * stride) {
                r_hit += 1;
            }
        }
        *count_slot = r_hit;
    }

    let (mut best_c0, mut best_c1) = (0usize, 0usize);
    let mut cur_c: Option<usize> = None;
    for (c, &cnt) in col_counts.iter().enumerate() {
        if cnt >= min_col_rows {
            if cur_c.is_none() {
                cur_c = Some(c);
            }
        } else if let Some(s) = cur_c.take()
            && c - s > best_c1 - best_c0
        {
            best_c0 = s;
            best_c1 = c;
        }
    }
    if let Some(s) = cur_c
        && cols - s > best_c1 - best_c0
    {
        best_c0 = s;
        best_c1 = cols;
    }
    let span_cols = best_c1.saturating_sub(best_c0);
    if span_cols * stride < 240 {
        return None;
    }

    Some(Rect {
        left: origin.x.saturating_add((best_c0 * stride) as i32),
        top: origin.y.saturating_add((best_r0 * stride) as i32),
        right: origin.x.saturating_add((best_c1 * stride) as i32),
        bottom: origin.y.saturating_add((best_r1 * stride) as i32),
    })
}

/// Detects the largest contiguous drawing canvas viewport inside `frame` (light/white canvas
/// first, with fallback to uniform dark/tinted surfaces such as dark-mode boards/editors),
/// returning virtual-desktop coordinates.
#[must_use]
pub fn detect_blank_canvas_rect(frame: &CapturedFrame, origin: ScreenPoint) -> Option<Rect> {
    if frame.width < 320
        || frame.height < 240
        || frame.bgra_pixels.len() != CapturedFrame::expected_len(frame.width, frame.height)
    {
        return None;
    }

    const STRIDE: usize = 8;
    let w = frame.width as usize;
    let h = frame.height as usize;
    let cols = w / STRIDE;
    let rows = h / STRIDE;
    if cols < 16 || rows < 12 {
        return None;
    }

    if let Some(light) = find_contiguous_uniform_rect(cols, rows, STRIDE, origin, |lx, ly| {
        let idx = (ly * w + lx) * 4;
        frame.bgra_pixels[idx] >= 238
            && frame.bgra_pixels[idx + 1] >= 238
            && frame.bgra_pixels[idx + 2] >= 238
    }) {
        return Some(light);
    }

    // Fallback for dark-mode or custom tinted drawing apps: sample 3x3 median around center.
    let mut b_vals = Vec::with_capacity(9);
    let mut g_vals = Vec::with_capacity(9);
    let mut r_vals = Vec::with_capacity(9);
    for dy in [-1i32, 0, 1] {
        for dx in [-1i32, 0, 1] {
            let sy = ((h as i32 / 2) + dy * (h as i32 / 12)).clamp(0, h as i32 - 1) as usize;
            let sx = ((w as i32 / 2) + dx * (w as i32 / 12)).clamp(0, w as i32 - 1) as usize;
            let idx = (sy * w + sx) * 4;
            b_vals.push(frame.bgra_pixels[idx]);
            g_vals.push(frame.bgra_pixels[idx + 1]);
            r_vals.push(frame.bgra_pixels[idx + 2]);
        }
    }
    b_vals.sort_unstable();
    g_vals.sort_unstable();
    r_vals.sort_unstable();
    let (rb, rg, rr) = (b_vals[4], g_vals[4], r_vals[4]);
    find_contiguous_uniform_rect(cols, rows, STRIDE, origin, |lx, ly| {
        let idx = (ly * w + lx) * 4;
        frame.bgra_pixels[idx].abs_diff(rb) <= 6
            && frame.bgra_pixels[idx + 1].abs_diff(rg) <= 6
            && frame.bgra_pixels[idx + 2].abs_diff(rr) <= 6
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_isotropic_circle_spline_and_arc_inside_wide_canvas() {
        let canvas = Rect {
            left: 200,
            top: 100,
            right: 1600,
            bottom: 900,
        };
        let strokes = vec![
            CanvasPrimitive::Circle {
                center: ScreenPoint { x: 500, y: 500 },
                radius: 250,
            },
            CanvasPrimitive::Arc {
                center: ScreenPoint { x: 500, y: 550 },
                rx: 80,
                ry: 50,
                start_deg: 20,
                end_deg: 160,
            },
            CanvasPrimitive::Spline {
                points: vec![
                    ScreenPoint { x: 200, y: 800 },
                    ScreenPoint { x: 400, y: 700 },
                    ScreenPoint { x: 600, y: 800 },
                ],
                closed: false,
            },
        ];
        let compiled = compile_canvas_strokes_to_screen(canvas, true, &strokes);
        assert_eq!(compiled.len(), 3);
        let circle = &compiled[0];
        assert!(circle.points.len() >= 25);
        // Circle must preserve equal horizontal & vertical diameter despite 1400x800 canvas ratio!
        assert!((circle.bbox.width() - circle.bbox.height()).abs() <= 4);
        // Center near (900, 500)
        assert!((circle.bbox.left + circle.bbox.right) / 2 >= 890);
        assert!((circle.bbox.left + circle.bbox.right) / 2 <= 910);
        assert_eq!(circle.points.first(), circle.points.last());

        let summary = describe_compiled_strokes(&compiled);
        assert!(summary.contains("strokes=3"));
        assert!(summary.contains("screen_bbox="));
    }

    #[test]
    fn ink_change_summary_detects_drawn_region_bbox() -> Result<(), &'static str> {
        let origin = ScreenPoint { x: 100, y: 50 };
        let before = CapturedFrame {
            width: 200,
            height: 200,
            bgra_pixels: vec![255u8; 200 * 200 * 4],
        };
        let mut after = before.clone();
        // Paint black ink block at local x=40..80, y=60..100 -> screen x=140..180, y=110..150
        for y in 60..100 {
            for x in 40..80 {
                let idx = (y * 200 + x) * 4;
                after.bgra_pixels[idx] = 0;
                after.bgra_pixels[idx + 1] = 0;
                after.bgra_pixels[idx + 2] = 0;
            }
        }
        let diff = compute_ink_change_summary(&before, origin, &after, origin, None);
        assert!(diff.changed_pixels > 1000);
        let bbox = diff.changed_bbox.ok_or("bbox missing")?;
        assert!(bbox.left >= 140 && bbox.left <= 142);
        assert!(bbox.top >= 110 && bbox.top <= 112);
        assert!(bbox.right >= 178 && bbox.right <= 182);
        assert!(bbox.bottom >= 148 && bbox.bottom <= 152);
        Ok(())
    }

    #[test]
    fn blank_canvas_detector_locates_white_paint_viewport_inside_dark_chrome()
    -> Result<(), &'static str> {
        let mut frame = CapturedFrame {
            width: 800,
            height: 600,
            bgra_pixels: vec![40u8; 800 * 600 * 4],
        };
        for y in 160..540 {
            for x in 120..700 {
                let idx = (y * 800 + x) * 4;
                frame.bgra_pixels[idx] = 255;
                frame.bgra_pixels[idx + 1] = 255;
                frame.bgra_pixels[idx + 2] = 255;
                frame.bgra_pixels[idx + 3] = 255;
            }
        }
        let rect =
            detect_blank_canvas_rect(&frame, ScreenPoint { x: 10, y: 20 }).ok_or("missing")?;
        assert!((rect.left - 130).abs() <= 16);
        assert!((rect.top - 180).abs() <= 16);
        assert!((rect.right - 710).abs() <= 16);
        assert!((rect.bottom - 560).abs() <= 16);
        Ok(())
    }

    #[test]
    fn dark_uniform_canvas_detector_locates_dark_mode_drawing_viewport() -> Result<(), &'static str>
    {
        let mut frame = CapturedFrame {
            width: 800,
            height: 600,
            bgra_pixels: vec![12u8; 800 * 600 * 4],
        };
        // Simulate sidebar & ribbon UI variation around a uniform #2B2B30 dark drawing canvas.
        for y in 0..140 {
            for x in 0..800 {
                let idx = (y * 800 + x) * 4;
                frame.bgra_pixels[idx] = ((x + y) % 90) as u8;
                frame.bgra_pixels[idx + 1] = 20;
                frame.bgra_pixels[idx + 2] = 20;
            }
        }
        for y in 150..560 {
            for x in 140..760 {
                let idx = (y * 800 + x) * 4;
                frame.bgra_pixels[idx] = 0x30;
                frame.bgra_pixels[idx + 1] = 0x2B;
                frame.bgra_pixels[idx + 2] = 0x2B;
                frame.bgra_pixels[idx + 3] = 255;
            }
        }
        let rect = detect_blank_canvas_rect(&frame, ScreenPoint { x: 0, y: 0 }).ok_or("missing")?;
        assert!((rect.left - 140).abs() <= 16);
        assert!((rect.top - 150).abs() <= 16);
        assert!((rect.right - 760).abs() <= 16);
        assert!((rect.bottom - 560).abs() <= 16);
        Ok(())
    }

    #[test]
    fn stroke_verifier_catches_shape_tool_missing_circle_interior() -> Result<(), &'static str> {
        let canvas = Rect {
            left: 100,
            top: 100,
            right: 500,
            bottom: 500,
        };
        let compiled = compile_canvas_strokes_to_screen(
            canvas,
            true,
            &[CanvasPrimitive::Circle {
                center: ScreenPoint { x: 500, y: 500 },
                radius: 250,
            }],
        );
        let origin = ScreenPoint { x: 100, y: 100 };
        let before = CapturedFrame {
            width: 400,
            height: 400,
            bgra_pixels: vec![255u8; 400 * 400 * 4],
        };
        let mut after = before.clone();
        // Simulate a Shape-tool dot near endpoint only (circle arc points remain blank).
        let start = compiled[0].points[0];
        let lx = (start.x - origin.x) as usize;
        let ly = (start.y - origin.y) as usize;
        let idx = (ly * 400 + lx) * 4;
        after.bgra_pixels[idx] = 0;
        after.bgra_pixels[idx + 1] = 0;
        after.bgra_pixels[idx + 2] = 0;

        let rep = verify_strokes_against_pixels(&before, origin, &after, origin, &compiled);
        assert_eq!(rep.total_strokes, 1);
        assert_eq!(rep.strokes_with_interior_ink, 0);
        assert_eq!(rep.missing_labels.len(), 1);
        Ok(())
    }
}
