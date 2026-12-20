//! Uniform 24×24 outline vector icon set painted natively with `egui::Painter`.
//! Modeled on Lucide's clean geometric stroke grammar (ISC reference) — zero mixed Unicode
//! emojis, zero font atlas bloat, crisp at every Windows DPI scale.

use eframe::egui::{self, Color32, Painter, Pos2, Rect, Stroke, pos2, vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Command,
    Clock,
    Workflow,
    Cpu,
    Settings,
    Search,
    Mic,
    MicOff,
    Eye,
    EyeOff,
    Shield,
    ShieldCheck,
    ShieldAlert,
    Play,
    Pause,
    Stop,
    ArrowUp,
    Refresh,
    Plus,
    Trash,
    Key,
    Check,
    Close,
    AlertTriangle,
    ChevronRight,
    ChevronUp,
    ChevronDown,
    Sun,
    Moon,
    Download,
    Gauge,
    Info,
    Globe,
    AppWindow,
    Crosshair,
    Layers,
    Terminal,
    SidebarToggle,
    Radio,
    Sparkle,
}

/// Paints `icon` inside `rect` normalized on a 24×24 optical grid.
pub fn paint_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32, stroke_width: f32) {
    let scale = rect.width().min(rect.height()) / 24.0;
    let origin = rect.center() - vec2(12.0 * scale, 12.0 * scale);
    let pt = |x: f32, y: f32| -> Pos2 { pos2(origin.x + x * scale, origin.y + y * scale) };
    let sw = (stroke_width * (rect.width().min(rect.height()) / 16.0).clamp(0.85, 1.25)).max(1.1);
    let stroke = Stroke::new(sw, color);
    let line =
        |a: (f32, f32), b: (f32, f32)| painter.line_segment([pt(a.0, a.1), pt(b.0, b.1)], stroke);
    let poly = |pts: &[(f32, f32)]| {
        let mapped: Vec<Pos2> = pts.iter().map(|&(x, y)| pt(x, y)).collect();
        painter.add(egui::Shape::line(mapped, stroke));
    };
    let poly_closed = |pts: &[(f32, f32)]| {
        let mapped: Vec<Pos2> = pts.iter().map(|&(x, y)| pt(x, y)).collect();
        painter.add(egui::Shape::closed_line(mapped, stroke));
    };
    let circle = |cx: f32, cy: f32, r: f32| painter.circle_stroke(pt(cx, cy), r * scale, stroke);
    let dot = |cx: f32, cy: f32, r: f32| painter.circle_filled(pt(cx, cy), r * scale, color);
    let rrect = |x0: f32, y0: f32, x1: f32, y1: f32, rad: f32| {
        painter.rect_stroke(
            Rect::from_min_max(pt(x0, y0), pt(x1, y1)),
            rad * scale,
            stroke,
            egui::StrokeKind::Middle,
        );
    };

    match icon {
        Icon::Command => {
            // Minimal chevron-dive emblem echo + dot (brand-coherent Command Center glyph).
            poly(&[(4.5, 9.5), (12.0, 17.5), (19.5, 9.5)]);
            dot(12.0, 7.2, 2.0);
        }
        Icon::Clock => {
            circle(12.0, 12.0, 8.8);
            poly(&[(12.0, 7.2), (12.0, 12.0), (15.6, 14.0)]);
        }
        Icon::Workflow => {
            circle(6.5, 6.5, 2.6);
            circle(17.5, 6.5, 2.6);
            circle(17.5, 17.5, 2.6);
            line((9.1, 6.5), (14.9, 6.5));
            poly(&[(6.5, 9.1), (6.5, 17.5), (14.9, 17.5)]);
        }
        Icon::Cpu => {
            rrect(6.5, 6.5, 17.5, 17.5, 2.0);
            rrect(10.0, 10.0, 14.0, 14.0, 0.8);
            for p in [9.5, 12.0, 14.5] {
                line((p, 3.8), (p, 6.5));
                line((p, 17.5), (p, 20.2));
                line((3.8, p), (6.5, p));
                line((17.5, p), (20.2, p));
            }
        }
        Icon::Settings => {
            circle(12.0, 12.0, 3.2);
            circle(12.0, 12.0, 7.0);
            for i in 0..6 {
                let a = (i as f32) * std::f32::consts::FRAC_PI_3;
                let (s, c) = a.sin_cos();
                line(
                    (12.0 + c * 7.0, 12.0 + s * 7.0),
                    (12.0 + c * 9.5, 12.0 + s * 9.5),
                );
            }
        }
        Icon::Search => {
            circle(10.8, 10.8, 6.3);
            line((15.4, 15.4), (19.6, 19.6));
        }
        Icon::Mic => {
            rrect(9.0, 3.5, 15.0, 13.0, 3.0);
            poly(&[
                (5.8, 10.5),
                (5.8, 12.4),
                (7.6, 15.5),
                (12.0, 16.8),
                (16.4, 15.5),
                (18.2, 12.4),
                (18.2, 10.5),
            ]);
            line((12.0, 16.8), (12.0, 20.5));
            line((8.8, 20.5), (15.2, 20.5));
        }
        Icon::MicOff => {
            rrect(9.0, 3.5, 15.0, 13.0, 3.0);
            line((12.0, 16.8), (12.0, 20.5));
            line((4.0, 4.0), (20.0, 20.0));
        }
        Icon::Eye => {
            poly_closed(&[
                (2.8, 12.0),
                (6.8, 7.2),
                (12.0, 5.8),
                (17.2, 7.2),
                (21.2, 12.0),
                (17.2, 16.8),
                (12.0, 18.2),
                (6.8, 16.8),
            ]);
            circle(12.0, 12.0, 2.8);
        }
        Icon::EyeOff => {
            poly(&[
                (3.2, 12.0),
                (7.5, 7.3),
                (12.0, 6.2),
                (16.5, 7.3),
                (20.8, 12.0),
            ]);
            poly(&[
                (5.5, 15.0),
                (9.0, 17.5),
                (12.0, 18.0),
                (15.0, 17.5),
                (18.5, 15.0),
            ]);
            line((4.0, 4.0), (20.0, 20.0));
        }
        Icon::Shield => {
            poly_closed(&[
                (12.0, 3.2),
                (19.0, 6.0),
                (18.6, 12.8),
                (15.6, 17.6),
                (12.0, 20.8),
                (8.4, 17.6),
                (5.4, 12.8),
                (5.0, 6.0),
            ]);
        }
        Icon::ShieldCheck => {
            poly_closed(&[
                (12.0, 3.2),
                (19.0, 6.0),
                (18.6, 12.8),
                (15.6, 17.6),
                (12.0, 20.8),
                (8.4, 17.6),
                (5.4, 12.8),
                (5.0, 6.0),
            ]);
            poly(&[(8.8, 12.0), (11.1, 14.3), (15.6, 9.6)]);
        }
        Icon::ShieldAlert => {
            poly_closed(&[
                (12.0, 3.2),
                (19.0, 6.0),
                (18.6, 12.8),
                (15.6, 17.6),
                (12.0, 20.8),
                (8.4, 17.6),
                (5.4, 12.8),
                (5.0, 6.0),
            ]);
            line((12.0, 8.2), (12.0, 12.8));
            dot(12.0, 15.6, 1.0);
        }
        Icon::Play => {
            poly_closed(&[(7.0, 5.2), (19.0, 12.0), (7.0, 18.8)]);
        }
        Icon::Pause => {
            line((8.5, 5.5), (8.5, 18.5));
            line((15.5, 5.5), (15.5, 18.5));
        }
        Icon::Stop => {
            rrect(6.2, 6.2, 17.8, 17.8, 2.0);
        }
        Icon::ArrowUp => {
            line((12.0, 18.8), (12.0, 5.6));
            poly(&[(6.5, 11.0), (12.0, 5.4), (17.5, 11.0)]);
        }
        Icon::Refresh => {
            poly(&[
                (19.0, 10.0),
                (17.2, 6.6),
                (13.4, 4.8),
                (9.0, 5.4),
                (5.8, 8.4),
            ]);
            poly(&[(19.2, 5.4), (19.0, 10.0), (14.4, 9.6)]);
            poly(&[
                (5.0, 14.0),
                (6.8, 17.4),
                (10.6, 19.2),
                (15.0, 18.6),
                (18.2, 15.6),
            ]);
            poly(&[(4.8, 18.6), (5.0, 14.0), (9.6, 14.4)]);
        }
        Icon::Plus => {
            line((12.0, 5.2), (12.0, 18.8));
            line((5.2, 12.0), (18.8, 12.0));
        }
        Icon::Trash => {
            line((4.5, 6.5), (19.5, 6.5));
            poly(&[(9.0, 6.5), (9.0, 4.2), (15.0, 4.2), (15.0, 6.5)]);
            poly(&[(6.8, 6.5), (7.6, 19.8), (16.4, 19.8), (17.2, 6.5)]);
            line((10.5, 10.2), (10.5, 16.2));
            line((13.5, 10.2), (13.5, 16.2));
        }
        Icon::Key => {
            circle(8.2, 12.0, 4.2);
            line((12.4, 12.0), (20.4, 12.0));
            line((17.0, 12.0), (17.0, 15.2));
            line((19.8, 12.0), (19.8, 14.5));
        }
        Icon::Check => {
            poly(&[(5.2, 12.6), (9.8, 17.2), (19.0, 7.6)]);
        }
        Icon::Close => {
            line((6.2, 6.2), (17.8, 17.8));
            line((17.8, 6.2), (6.2, 17.8));
        }
        Icon::AlertTriangle => {
            poly_closed(&[(12.0, 3.8), (20.8, 19.2), (3.2, 19.2)]);
            line((12.0, 9.5), (12.0, 13.8));
            dot(12.0, 16.5, 1.0);
        }
        Icon::ChevronRight => {
            poly(&[(9.2, 6.0), (15.4, 12.0), (9.2, 18.0)]);
        }
        Icon::ChevronUp => {
            poly(&[(6.0, 15.4), (12.0, 9.2), (18.0, 15.4)]);
        }
        Icon::ChevronDown => {
            poly(&[(6.0, 9.2), (12.0, 15.4), (18.0, 9.2)]);
        }
        Icon::Sun => {
            circle(12.0, 12.0, 4.0);
            for i in 0..8 {
                let a = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (s, c) = a.sin_cos();
                line(
                    (12.0 + c * 6.8, 12.0 + s * 6.8),
                    (12.0 + c * 9.3, 12.0 + s * 9.3),
                );
            }
        }
        Icon::Moon => {
            poly_closed(&[
                (15.5, 4.2),
                (11.4, 6.8),
                (10.0, 11.4),
                (11.8, 15.8),
                (16.2, 17.8),
                (19.6, 16.8),
                (16.8, 19.6),
                (11.6, 20.0),
                (7.0, 17.6),
                (4.6, 12.8),
                (5.4, 7.6),
                (9.2, 4.4),
                (13.2, 3.8),
            ]);
        }
        Icon::Download => {
            line((12.0, 4.5), (12.0, 15.2));
            poly(&[(7.6, 10.8), (12.0, 15.4), (16.4, 10.8)]);
            poly(&[(4.8, 15.8), (4.8, 19.5), (19.2, 19.5), (19.2, 15.8)]);
        }
        Icon::Gauge => {
            poly(&[
                (4.8, 17.2),
                (3.8, 12.4),
                (5.8, 7.6),
                (10.0, 5.2),
                (14.8, 5.4),
                (18.6, 8.2),
                (20.2, 12.8),
                (19.2, 17.2),
            ]);
            line((12.0, 14.5), (16.2, 9.6));
            dot(12.0, 14.5, 1.4);
        }
        Icon::Info => {
            circle(12.0, 12.0, 8.8);
            line((12.0, 11.0), (12.0, 16.2));
            dot(12.0, 7.8, 1.0);
        }
        Icon::Globe => {
            circle(12.0, 12.0, 8.8);
            line((3.5, 12.0), (20.5, 12.0));
            poly(&[
                (12.0, 3.2),
                (8.6, 7.5),
                (7.8, 12.0),
                (8.6, 16.5),
                (12.0, 20.8),
            ]);
            poly(&[
                (12.0, 3.2),
                (15.4, 7.5),
                (16.2, 12.0),
                (15.4, 16.5),
                (12.0, 20.8),
            ]);
        }
        Icon::AppWindow => {
            rrect(3.5, 5.0, 20.5, 19.0, 2.0);
            line((3.5, 9.5), (20.5, 9.5));
            dot(6.6, 7.25, 0.8);
            dot(9.4, 7.25, 0.8);
        }
        Icon::Crosshair => {
            circle(12.0, 12.0, 6.2);
            line((12.0, 3.0), (12.0, 7.2));
            line((12.0, 16.8), (12.0, 21.0));
            line((3.0, 12.0), (7.2, 12.0));
            line((16.8, 12.0), (21.0, 12.0));
        }
        Icon::Layers => {
            poly_closed(&[(12.0, 4.0), (20.5, 8.5), (12.0, 13.0), (3.5, 8.5)]);
            poly(&[(3.5, 12.6), (12.0, 17.0), (20.5, 12.6)]);
            poly(&[(3.5, 16.4), (12.0, 20.6), (20.5, 16.4)]);
        }
        Icon::Terminal => {
            rrect(3.5, 4.8, 20.5, 19.2, 2.0);
            poly(&[(7.2, 9.5), (10.5, 12.4), (7.2, 15.2)]);
            line((12.0, 15.2), (16.8, 15.2));
        }
        Icon::SidebarToggle => {
            rrect(3.5, 4.5, 20.5, 19.5, 2.0);
            line((9.0, 4.5), (9.0, 19.5));
        }
        Icon::Radio => {
            dot(12.0, 12.0, 1.8);
            poly(&[(8.2, 8.2), (6.5, 12.0), (8.2, 15.8)]);
            poly(&[(15.8, 8.2), (17.5, 12.0), (15.8, 15.8)]);
            poly(&[(5.4, 5.4), (3.2, 12.0), (5.4, 18.6)]);
            poly(&[(18.6, 5.4), (20.8, 12.0), (18.6, 18.6)]);
        }
        Icon::Sparkle => {
            poly_closed(&[
                (12.0, 3.5),
                (14.0, 10.0),
                (20.5, 12.0),
                (14.0, 14.0),
                (12.0, 20.5),
                (10.0, 14.0),
                (3.5, 12.0),
                (10.0, 10.0),
            ]);
        }
    }
}
