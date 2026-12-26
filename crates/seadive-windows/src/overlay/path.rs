//! Pure-Rust SVG path `d` command parser, Catmull-Rom spline converter, and arc sampler.

use seadive_core::{Rect, ScreenPoint};

pub(crate) const MAX_PATH_COMMANDS: usize = 256;

/// Parsed absolute vector path instruction ready for CPU Direct2D `ID2D1GeometrySink`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PathCmd {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    QuadTo(f32, f32, f32, f32),
    Close,
}

/// Parses a bounded SVG path `d` string (`M/m L/l H/h V/v C/c S/s Q/q T/t Z/z`).
pub(crate) fn parse_svg_path_d(d: &str) -> Vec<PathCmd> {
    let bytes = d.as_bytes();
    let mut i = 0usize;
    let mut cmds = Vec::new();
    let mut cur = (0.0f32, 0.0f32);
    let mut start = (0.0f32, 0.0f32);
    let mut last_cubic_ctrl: Option<(f32, f32)> = None;
    let mut last_quad_ctrl: Option<(f32, f32)> = None;
    let mut active_cmd: Option<u8> = None;

    let skip_sep = |idx: &mut usize| {
        while *idx < bytes.len() && matches!(bytes[*idx], b' ' | b'\t' | b'\n' | b'\r' | b',') {
            *idx += 1;
        }
    };

    let parse_num = |idx: &mut usize| -> Option<f32> {
        skip_sep(idx);
        let begin = *idx;
        if *idx < bytes.len() && matches!(bytes[*idx], b'+' | b'-') {
            *idx += 1;
        }
        let mut saw_digit = false;
        while *idx < bytes.len() && bytes[*idx].is_ascii_digit() {
            saw_digit = true;
            *idx += 1;
        }
        if *idx < bytes.len() && bytes[*idx] == b'.' {
            *idx += 1;
            while *idx < bytes.len() && bytes[*idx].is_ascii_digit() {
                saw_digit = true;
                *idx += 1;
            }
        }
        if !saw_digit {
            *idx = begin;
            return None;
        }
        if *idx < bytes.len() && matches!(bytes[*idx], b'e' | b'E') {
            let exp_start = *idx;
            *idx += 1;
            if *idx < bytes.len() && matches!(bytes[*idx], b'+' | b'-') {
                *idx += 1;
            }
            let mut exp_digits = false;
            while *idx < bytes.len() && bytes[*idx].is_ascii_digit() {
                exp_digits = true;
                *idx += 1;
            }
            if !exp_digits {
                *idx = exp_start;
            }
        }
        let slice = std::str::from_utf8(&bytes[begin..*idx]).ok()?;
        let val = slice.parse::<f32>().ok()?;
        if val.is_finite() {
            Some(val.clamp(-32_768.0, 32_768.0))
        } else {
            None
        }
    };

    while cmds.len() < MAX_PATH_COMMANDS {
        skip_sep(&mut i);
        if i >= bytes.len() {
            break;
        }
        let ch = bytes[i];
        let cmd = if ch.is_ascii_alphabetic() {
            i += 1;
            active_cmd = Some(ch);
            ch
        } else if let Some(prev) = active_cmd {
            prev
        } else {
            break;
        };

        let rel = cmd.is_ascii_lowercase();
        let ox = if rel { cur.0 } else { 0.0 };
        let oy = if rel { cur.1 } else { 0.0 };

        match cmd.to_ascii_uppercase() {
            b'M' => {
                let (Some(x), Some(y)) = (parse_num(&mut i), parse_num(&mut i)) else {
                    break;
                };
                cur = (ox + x, oy + y);
                start = cur;
                cmds.push(PathCmd::MoveTo(cur.0, cur.1));
                active_cmd = Some(if rel { b'l' } else { b'L' });
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'L' => {
                let (Some(x), Some(y)) = (parse_num(&mut i), parse_num(&mut i)) else {
                    break;
                };
                cur = (ox + x, oy + y);
                cmds.push(PathCmd::LineTo(cur.0, cur.1));
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'H' => {
                let Some(x) = parse_num(&mut i) else {
                    break;
                };
                cur = (ox + x, cur.1);
                cmds.push(PathCmd::LineTo(cur.0, cur.1));
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'V' => {
                let Some(y) = parse_num(&mut i) else {
                    break;
                };
                cur = (cur.0, oy + y);
                cmds.push(PathCmd::LineTo(cur.0, cur.1));
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'C' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                ) else {
                    break;
                };
                let (c1, c2, end) = ((ox + x1, oy + y1), (ox + x2, oy + y2), (ox + x, oy + y));
                cmds.push(PathCmd::CubicTo(c1.0, c1.1, c2.0, c2.1, end.0, end.1));
                cur = end;
                last_cubic_ctrl = Some(c2);
                last_quad_ctrl = None;
            }
            b'S' => {
                let (Some(x2), Some(y2), Some(x), Some(y)) = (
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                ) else {
                    break;
                };
                let c1 =
                    last_cubic_ctrl.map_or(cur, |(lx, ly)| (2.0 * cur.0 - lx, 2.0 * cur.1 - ly));
                let c2 = (ox + x2, oy + y2);
                let end = (ox + x, oy + y);
                cmds.push(PathCmd::CubicTo(c1.0, c1.1, c2.0, c2.1, end.0, end.1));
                cur = end;
                last_cubic_ctrl = Some(c2);
                last_quad_ctrl = None;
            }
            b'Q' => {
                let (Some(x1), Some(y1), Some(x), Some(y)) = (
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                ) else {
                    break;
                };
                let c = (ox + x1, oy + y1);
                let end = (ox + x, oy + y);
                cmds.push(PathCmd::QuadTo(c.0, c.1, end.0, end.1));
                cur = end;
                last_quad_ctrl = Some(c);
                last_cubic_ctrl = None;
            }
            b'T' => {
                let (Some(x), Some(y)) = (parse_num(&mut i), parse_num(&mut i)) else {
                    break;
                };
                let c = last_quad_ctrl.map_or(cur, |(lx, ly)| (2.0 * cur.0 - lx, 2.0 * cur.1 - ly));
                let end = (ox + x, oy + y);
                cmds.push(PathCmd::QuadTo(c.0, c.1, end.0, end.1));
                cur = end;
                last_quad_ctrl = Some(c);
                last_cubic_ctrl = None;
            }
            b'Z' => {
                cmds.push(PathCmd::Close);
                cur = start;
                active_cmd = None;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            _ => break,
        }
    }
    cmds
}

/// Computes the tight axis-aligned bounding box of parsed path commands.
#[must_use]
pub(crate) fn path_bounds(cmds: &[PathCmd]) -> Option<Rect> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut include = |x: f32, y: f32| {
        if x.is_finite() && y.is_finite() {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    };
    for cmd in cmds {
        match *cmd {
            PathCmd::MoveTo(x, y) | PathCmd::LineTo(x, y) => include(x, y),
            PathCmd::QuadTo(cx, cy, x, y) => {
                include(cx, cy);
                include(x, y);
            }
            PathCmd::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                include(c1x, c1y);
                include(c2x, c2y);
                include(x, y);
            }
            PathCmd::Close => {}
        }
    }
    if !min_x.is_finite() {
        return None;
    }
    let left = min_x.floor() as i32;
    let top = min_y.floor() as i32;
    let right = max_x.ceil().max(min_x + 1.0) as i32;
    let bottom = max_y.ceil().max(min_y + 1.0) as i32;
    Some(Rect {
        left,
        top,
        right: right.max(left.saturating_add(1)),
        bottom: bottom.max(top.saturating_add(1)),
    })
}

/// Converts a Catmull-Rom spline through `pts` into smooth cubic Bezier segments.
pub(crate) fn catmull_rom_to_cubics(pts: &[ScreenPoint], closed: bool) -> Vec<PathCmd> {
    if pts.len() < 3 {
        return Vec::new();
    }
    let n = pts.len();
    let segs = if closed { n } else { n - 1 };
    let at = |idx: isize| -> (f32, f32) {
        let clamped = if closed {
            idx.rem_euclid(n as isize) as usize
        } else {
            idx.clamp(0, (n - 1) as isize) as usize
        };
        (pts[clamped].x as f32, pts[clamped].y as f32)
    };
    let mut out = Vec::with_capacity(segs + 2);
    out.push(PathCmd::MoveTo(pts[0].x as f32, pts[0].y as f32));
    for i in 0..segs {
        let p0 = at(i as isize - 1);
        let p1 = at(i as isize);
        let p2 = at(i as isize + 1);
        let p3 = at(i as isize + 2);
        let c1x = p1.0 + (p2.0 - p0.0) / 6.0;
        let c1y = p1.1 + (p2.1 - p0.1) / 6.0;
        let c2x = p2.0 - (p3.0 - p1.0) / 6.0;
        let c2y = p2.1 - (p3.1 - p1.1) / 6.0;
        out.push(PathCmd::CubicTo(c1x, c1y, c2x, c2y, p2.0, p2.1));
    }
    if closed {
        out.push(PathCmd::Close);
    }
    out
}

/// Samples an elliptical arc clockwise in Y-down screen coordinates (`0` = right, `90` = down).
pub(crate) fn sample_arc_points(
    center: ScreenPoint,
    rx: i32,
    ry: i32,
    start_deg: i32,
    end_deg: i32,
) -> Vec<(f32, f32)> {
    let sweep = (end_deg - start_deg) as f32;
    let steps = (sweep.abs() / 6.0).ceil().clamp(8.0, 96.0) as usize;
    let mut pts = Vec::with_capacity(steps + 1);
    for s in 0..=steps {
        let t = s as f32 / steps as f32;
        let rad = (start_deg as f32 + sweep * t).to_radians();
        pts.push((
            center.x as f32 + rx as f32 * rad.cos(),
            center.y as f32 + ry as f32 * rad.sin(),
        ));
    }
    pts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_path_parser_handles_abs_rel_curves_and_bounds() {
        let cmds = parse_svg_path_d("M 10 20 l 30 0 Q 60 20 60 50 C 60 80 30 90 10 80 Z");
        assert_eq!(cmds.len(), 5);
        assert!(matches!(cmds[0], PathCmd::MoveTo(10.0, 20.0)));
        assert!(matches!(cmds[1], PathCmd::LineTo(40.0, 20.0)));
        assert!(matches!(cmds[2], PathCmd::QuadTo(60.0, 20.0, 60.0, 50.0)));
        assert!(matches!(cmds[4], PathCmd::Close));
        let b = path_bounds(&cmds);
        assert!(b.is_some());
        let r = b.unwrap_or(Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        });
        assert_eq!(r.left, 10);
        assert_eq!(r.top, 20);
        assert_eq!(r.right, 60);
        assert_eq!(r.bottom, 90);
    }

    #[test]
    fn catmull_rom_and_arc_generate_valid_geometry() {
        let pts = vec![
            ScreenPoint { x: 0, y: 0 },
            ScreenPoint { x: 50, y: 40 },
            ScreenPoint { x: 100, y: 0 },
        ];
        let open = catmull_rom_to_cubics(&pts, false);
        assert_eq!(open.len(), 3);
        let closed = catmull_rom_to_cubics(&pts, true);
        assert_eq!(closed.len(), 5);

        let arc = sample_arc_points(ScreenPoint { x: 100, y: 100 }, 40, 20, 0, 180);
        assert!(arc.len() >= 8);
        assert!((arc[0].0 - 140.0).abs() < 0.01);
        assert!((arc[0].1 - 100.0).abs() < 0.01);
    }
}
