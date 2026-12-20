use std::f32::consts::TAU;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Margin, Painter, Rect, Response, RichText, Sense,
    Stroke, Ui, pos2, vec2,
};

use crate::icons::{Icon, paint_icon};
use crate::motion::ease_enter;
use crate::theme::{font_body, font_mono, font_semibold, text_body, text_caption, text_secondary};
use crate::tokens::{
    ColorPalette, RADIUS_LG, RADIUS_MD, RADIUS_SM, RADIUS_XS, SPACE_2, SPACE_3, SPACE_4,
    badge_colors, lerp_color, with_alpha,
};

/// Paints a delicate 1 px neumorphic top highlight lip along the inside top edge of a raised rect.
pub fn paint_top_lip(painter: &Painter, rect: Rect, radius: f32, color: Color32) {
    let inset = radius.min(rect.width() * 0.25).max(2.0);
    let y = rect.top() + 1.0;
    painter.line_segment(
        [pos2(rect.left() + inset, y), pos2(rect.right() - inset, y)],
        Stroke::new(1.0, color),
    );
}

/// Paints a soft top inner edge inside a recessed well.
pub fn paint_inner_shadow_top(painter: &Painter, rect: Rect, radius: f32, color: Color32) {
    let inset = radius.min(rect.width() * 0.25).max(2.0);
    let y = rect.top() + 1.0;
    painter.line_segment(
        [pos2(rect.left() + inset, y), pos2(rect.right() - inset, y)],
        Stroke::new(1.0, color),
    );
}

/// Centers a reading column horizontally while preserving the parent's exact `available_height()`.
pub fn centered_column<R>(
    ui: &mut Ui,
    max_width: f32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let full = ui.available_rect_before_wrap();
    let w = full.width().min(max_width).max(1.0);
    let left = full.left() + ((full.width() - w) * 0.5).max(0.0);
    let col_rect = Rect::from_min_size(pos2(left, full.top()), vec2(w, full.height().max(1.0)));
    let res = ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(col_rect)
            .layout(egui::Layout::top_down(Align::LEFT)),
        add_contents,
    );
    ui.advance_cursor_after_rect(full);
    res.inner
}

/// Elevated "Tactile Swiss" card container with hairline stroke, top highlight lip, and soft shadow.
/// Always establishes a top-down vertical layout inside so cards behave consistently even when
/// placed side-by-side inside `ui.horizontal_top`.
pub fn surface_card<R>(
    ui: &mut Ui,
    p: &ColorPalette,
    margin: Margin,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let frame = egui::Frame::new()
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(RADIUS_MD))
        .shadow(egui::epaint::Shadow {
            offset: [0, 1],
            blur: 4,
            spread: 0,
            color: p.shadow_ambient,
        })
        .inner_margin(margin);
    let resp = frame.show(ui, |ui| ui.vertical(add_contents).inner);
    paint_top_lip(
        ui.painter(),
        resp.response.rect,
        RADIUS_MD as f32,
        p.highlight_top,
    );
    resp.inner
}

/// Selected or accented elevated card.
pub fn surface_card_accent<R>(
    ui: &mut Ui,
    p: &ColorPalette,
    accent: Color32,
    margin: Margin,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let fill = lerp_color(p.bg_surface, accent, if p.is_dark { 0.08 } else { 0.045 });
    let frame = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(
            1.0,
            with_alpha(accent, if p.is_dark { 140 } else { 120 }),
        ))
        .corner_radius(CornerRadius::same(RADIUS_MD))
        .shadow(egui::epaint::Shadow {
            offset: [0, 1],
            blur: 5,
            spread: 0,
            color: p.shadow_ambient,
        })
        .inner_margin(margin);
    let resp = frame.show(ui, |ui| ui.vertical(add_contents).inner);
    paint_top_lip(
        ui.painter(),
        resp.response.rect,
        RADIUS_MD as f32,
        p.highlight_top,
    );
    resp.inner
}

/// Recessed input / well surface with subtle top inner shadow.
pub fn recessed_well<R>(
    ui: &mut Ui,
    p: &ColorPalette,
    focused: bool,
    radius: u8,
    margin: Margin,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let border = if focused { p.accent } else { p.border_subtle };
    let border_w = if focused { 1.4 } else { 1.0 };
    let frame = egui::Frame::new()
        .fill(p.bg_recessed)
        .stroke(Stroke::new(border_w, border))
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(margin);
    let resp = frame.show(ui, add_contents);
    if focused {
        let halo_rect = resp.response.rect.expand(1.5);
        ui.painter().rect_stroke(
            halo_rect,
            (radius as f32) + 1.5,
            Stroke::new(2.0, with_alpha(p.accent, if p.is_dark { 42 } else { 32 })),
            egui::StrokeKind::Outside,
        );
    } else {
        paint_inner_shadow_top(
            ui.painter(),
            resp.response.rect,
            radius as f32,
            p.inner_shadow_top,
        );
    }
    resp.inner
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BtnVariant {
    Primary,
    Secondary,
    Ghost,
    SubtleAccent,
    Danger,
    DangerSolid,
    WarningSolid,
}

/// Consistent design-system button with optional vector icon, hover/press/focus states, and
/// delicate top highlight lip on raised variants.
pub fn button(
    ui: &mut Ui,
    p: &ColorPalette,
    label: &str,
    icon: Option<Icon>,
    variant: BtnVariant,
    height: f32,
) -> Response {
    let font = font_semibold(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, Color32::WHITE);
    let icon_w = if icon.is_some() { 14.0 } else { 0.0 };
    let icon_gap = if icon.is_some() && !label.is_empty() {
        6.0
    } else {
        0.0
    };
    let pad_x = if label.is_empty() { 8.0 } else { 12.0 };
    let desired = vec2(pad_x * 2.0 + icon_w + icon_gap + galley.size().x, height);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());

    let enabled = ui.is_enabled();
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let focused = enabled && resp.has_focus();

    let (bg, border, fg, draw_lip) = match variant {
        BtnVariant::Primary => {
            let bg = if !enabled {
                p.bg_surface_elevated
            } else if pressed {
                p.accent_pressed
            } else if hovered {
                p.accent_hover
            } else {
                p.accent
            };
            let fg = if enabled {
                p.text_on_accent
            } else {
                p.disabled_fg
            };
            (bg, Color32::TRANSPARENT, fg, enabled && !pressed)
        }
        BtnVariant::Secondary => {
            let bg = if pressed {
                lerp_color(p.bg_surface_elevated, p.bg_recessed, 0.55)
            } else if hovered {
                lerp_color(
                    p.bg_surface_elevated,
                    p.text_primary,
                    if p.is_dark { 0.06 } else { 0.03 },
                )
            } else {
                p.bg_surface_elevated
            };
            let border = if hovered || focused {
                p.border_strong
            } else {
                p.border_subtle
            };
            let fg = if enabled {
                p.text_primary
            } else {
                p.disabled_fg
            };
            (bg, border, fg, enabled && !pressed)
        }
        BtnVariant::Ghost => {
            let bg = if pressed {
                p.pressed_overlay
            } else if hovered {
                p.hover_overlay
            } else {
                Color32::TRANSPARENT
            };
            let fg = if !enabled {
                p.disabled_fg
            } else if hovered {
                p.text_primary
            } else {
                p.text_secondary
            };
            (bg, Color32::TRANSPARENT, fg, false)
        }
        BtnVariant::SubtleAccent => {
            let bg = if pressed {
                with_alpha(p.accent, if p.is_dark { 58 } else { 38 })
            } else if hovered {
                with_alpha(p.accent, if p.is_dark { 44 } else { 28 })
            } else {
                p.accent_subtle
            };
            let border = with_alpha(p.accent, if p.is_dark { 120 } else { 95 });
            let fg = if enabled { p.accent } else { p.disabled_fg };
            (bg, border, fg, false)
        }
        BtnVariant::Danger => {
            let bg = if pressed {
                with_alpha(p.error, if p.is_dark { 55 } else { 36 })
            } else if hovered {
                with_alpha(p.error, if p.is_dark { 36 } else { 24 })
            } else {
                Color32::TRANSPARENT
            };
            let border = with_alpha(p.error, if hovered { 190 } else { 110 });
            let fg = if enabled { p.error } else { p.disabled_fg };
            (bg, border, fg, false)
        }
        BtnVariant::DangerSolid => {
            let bg = if pressed {
                lerp_color(p.error, Color32::BLACK, 0.14)
            } else if hovered {
                lerp_color(p.error, Color32::WHITE, 0.10)
            } else {
                p.error
            };
            let fg = if p.is_dark {
                Color32::from_rgb(20, 8, 8)
            } else {
                Color32::from_rgb(253, 250, 250)
            };
            (bg, Color32::TRANSPARENT, fg, enabled && !pressed)
        }
        BtnVariant::WarningSolid => {
            let bg = if pressed {
                lerp_color(p.warning, Color32::BLACK, 0.12)
            } else if hovered {
                lerp_color(p.warning, Color32::WHITE, 0.10)
            } else {
                p.warning
            };
            let fg = if p.is_dark {
                Color32::from_rgb(24, 16, 4)
            } else {
                Color32::from_rgb(255, 252, 245)
            };
            (bg, Color32::TRANSPARENT, fg, enabled && !pressed)
        }
    };

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let draw_rect = if pressed {
            rect.translate(vec2(0.0, 0.5))
        } else {
            rect
        };
        painter.rect_filled(draw_rect, RADIUS_SM as f32, bg);
        if border != Color32::TRANSPARENT {
            painter.rect_stroke(
                draw_rect,
                RADIUS_SM as f32,
                Stroke::new(1.0, border),
                egui::StrokeKind::Inside,
            );
        }
        if draw_lip {
            let lip = match variant {
                BtnVariant::Secondary => p.highlight_top,
                _ => with_alpha(Color32::WHITE, if p.is_dark { 42 } else { 58 }),
            };
            paint_top_lip(painter, draw_rect, RADIUS_SM as f32, lip);
        }
        if focused {
            painter.rect_stroke(
                draw_rect.expand(1.5),
                RADIUS_SM as f32 + 1.5,
                Stroke::new(1.5, p.accent),
                egui::StrokeKind::Outside,
            );
        }

        let content_w = icon_w + icon_gap + galley.size().x;
        let mut x = draw_rect.center().x - content_w * 0.5;
        if let Some(ic) = icon {
            let icon_rect = Rect::from_center_size(
                pos2(x + icon_w * 0.5, draw_rect.center().y),
                vec2(icon_w, icon_w),
            );
            paint_icon(painter, icon_rect, ic, fg, 1.6);
            x += icon_w + icon_gap;
        }
        if !label.is_empty() {
            painter.text(
                pos2(x, draw_rect.center().y),
                Align2::LEFT_CENTER,
                label,
                font_semibold(12.0),
                fg,
            );
        }
    }

    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Square compact icon button for header/toolbar actions.
pub fn icon_button(
    ui: &mut Ui,
    p: &ColorPalette,
    icon: Icon,
    active: bool,
    tooltip: &str,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    let hovered = resp.hovered();
    let pressed = resp.is_pointer_button_down_on();
    let bg = if pressed {
        p.pressed_overlay
    } else if active {
        p.accent_subtle
    } else if hovered {
        p.hover_overlay
    } else {
        Color32::TRANSPARENT
    };
    let fg = if active {
        p.accent
    } else if hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, RADIUS_SM as f32, bg);
        if active {
            ui.painter().rect_stroke(
                rect,
                RADIUS_SM as f32,
                Stroke::new(1.0, with_alpha(p.accent, 90)),
                egui::StrokeKind::Inside,
            );
        }
        paint_icon(ui.painter(), rect.shrink(7.0), icon, fg, 1.55);
    }
    resp.on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Tinted semantic pill badge with high-contrast label.
pub fn badge(ui: &mut Ui, p: &ColorPalette, text: &str, color: Color32) {
    let (bg, border) = badge_colors(color, p.is_dark);
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(RADIUS_XS))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(text_caption(text, color));
        });
}

/// Subtle monospace keyboard shortcut chip (`Ctrl+K`, `F2`, `Esc`).
pub fn keycap(ui: &mut Ui, p: &ColorPalette, text: &str) {
    egui::Frame::new()
        .fill(p.bg_recessed)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(RADIUS_XS))
        .inner_margin(Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.label(
                RichText::new(text)
                    .font(font_mono(10.0))
                    .color(p.text_muted),
            );
        });
}

/// Tactile segmented control (recessed outer track, raised active thumb).
/// Computes exact intrinsic size so it never stretches or reverses inside `right_to_left` layouts.
pub fn segmented_control<T: Copy + PartialEq>(
    ui: &mut Ui,
    p: &ColorPalette,
    options: &[(T, &str)],
    current: T,
) -> Option<T> {
    let font = font_semibold(11.5);
    let item_h = 24.0;
    let pad = 2.0;
    let gap = 2.0;
    let widths: Vec<f32> = options
        .iter()
        .map(|(_, label)| {
            ui.painter()
                .layout_no_wrap((*label).to_string(), font.clone(), p.text_primary)
                .size()
                .x
                + 20.0
        })
        .collect();
    let inner_w: f32 = widths.iter().sum::<f32>() + gap * (options.len().saturating_sub(1) as f32);
    let total = vec2(inner_w + pad * 2.0, item_h + pad * 2.0);
    let (outer_rect, _) = ui.allocate_exact_size(total, Sense::hover());

    if ui.is_rect_visible(outer_rect) {
        ui.painter()
            .rect_filled(outer_rect, RADIUS_SM as f32, p.bg_recessed);
        ui.painter().rect_stroke(
            outer_rect,
            RADIUS_SM as f32,
            Stroke::new(1.0, p.border_subtle),
            egui::StrokeKind::Inside,
        );
    }

    let mut picked = None;
    let mut x = outer_rect.left() + pad;
    for (&(val, label), w) in options.iter().zip(widths.iter()) {
        let rect = Rect::from_min_size(pos2(x, outer_rect.top() + pad), vec2(*w, item_h));
        let resp = ui.interact(
            rect,
            ui.scope_id().with(("seg", label, x as i32)),
            Sense::click(),
        );
        let selected = val == current;
        let bg = if selected {
            p.bg_surface_elevated
        } else if resp.hovered() {
            p.hover_overlay
        } else {
            Color32::TRANSPARENT
        };
        let fg = if selected || resp.hovered() {
            p.text_primary
        } else {
            p.text_muted
        };
        if ui.is_rect_visible(rect) {
            ui.painter().rect_filled(rect, (RADIUS_SM - 2) as f32, bg);
            if selected {
                ui.painter().rect_stroke(
                    rect,
                    (RADIUS_SM - 2) as f32,
                    Stroke::new(1.0, p.border_subtle),
                    egui::StrokeKind::Inside,
                );
                paint_top_lip(ui.painter(), rect, (RADIUS_SM - 2) as f32, p.highlight_top);
            }
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                font.clone(),
                fg,
            );
        }
        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            && !selected
        {
            picked = Some(val);
        }
        x += *w + gap;
    }
    picked
}

/// Visual lifecycle classification for Seadive's signature state beacon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeaconKind {
    Idle,
    Observing,
    Planning,
    Executing,
    Listening,
    Paused,
    Approval,
    Completed,
    Failed,
}

#[must_use]
pub fn classify_stage(stage: &str, recording: bool) -> BeaconKind {
    if recording {
        return BeaconKind::Listening;
    }
    let up = stage.to_ascii_uppercase();
    if up.contains("APPROVAL") {
        BeaconKind::Approval
    } else if up.contains("FAIL") || up.contains("ERROR") || up.contains("DENIED") {
        BeaconKind::Failed
    } else if up.contains("COMPLET") {
        BeaconKind::Completed
    } else if up.contains("PAUS") || up.contains("AWAITING ANSWER") {
        BeaconKind::Paused
    } else if up.contains("OBSERV") {
        BeaconKind::Observing
    } else if up.contains("PLAN") || up.contains("RETRY") || up.contains("FINISH") {
        BeaconKind::Planning
    } else if up.contains("EXECUT") || up.contains("STEER") {
        BeaconKind::Executing
    } else if up.contains("LISTEN") || up.contains("HANDS-FREE") {
        BeaconKind::Listening
    } else {
        BeaconKind::Idle
    }
}

#[must_use]
pub const fn beacon_needs_animation(kind: BeaconKind) -> bool {
    matches!(
        kind,
        BeaconKind::Observing
            | BeaconKind::Planning
            | BeaconKind::Executing
            | BeaconKind::Listening
            | BeaconKind::Approval
    )
}

#[must_use]
pub const fn beacon_color(kind: BeaconKind, p: &ColorPalette) -> Color32 {
    match kind {
        BeaconKind::Idle => p.text_muted,
        BeaconKind::Observing => p.info,
        BeaconKind::Planning | BeaconKind::Executing | BeaconKind::Listening => p.accent,
        BeaconKind::Paused | BeaconKind::Approval => p.warning,
        BeaconKind::Completed => p.success,
        BeaconKind::Failed => p.error,
    }
}

/// Paints the signature Seadive agent lifecycle beacon pill (`icon/pulse` + crisp stage text).
/// Uses exact intrinsic allocation so it never stretches inside `right_to_left` containers.
pub fn agent_state_pill(
    ui: &mut Ui,
    p: &ColorPalette,
    label: &str,
    kind: BeaconKind,
    clock_s: f32,
    reduced: bool,
) {
    let color = beacon_color(kind, p);
    let (bg, border) = badge_colors(color, p.is_dark);
    let font = font_semibold(11.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), color);
    let pad_x = 9.0;
    let icon_d = 12.0;
    let gap = 6.0;
    let desired = vec2(pad_x * 2.0 + icon_d + gap + galley.size().x, 22.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());

    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    painter.rect_filled(rect, 11.0, bg);
    painter.rect_stroke(
        rect,
        11.0,
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    let icon_rect = Rect::from_center_size(
        pos2(rect.left() + pad_x + icon_d * 0.5, rect.center().y),
        vec2(icon_d, icon_d),
    );
    let center = icon_rect.center();
    match kind {
        BeaconKind::Idle => {
            painter.circle_filled(center, 3.0, color);
        }
        BeaconKind::Completed => {
            paint_icon(painter, icon_rect.shrink(0.5), Icon::Check, color, 2.0);
        }
        BeaconKind::Failed => {
            paint_icon(painter, icon_rect.shrink(0.5), Icon::Close, color, 2.0);
        }
        BeaconKind::Paused => {
            paint_icon(painter, icon_rect.shrink(0.5), Icon::Pause, color, 2.0);
        }
        BeaconKind::Observing | BeaconKind::Listening => {
            let phase = if reduced {
                0.35
            } else {
                (clock_s * 0.75).fract()
            };
            painter.circle_stroke(
                center,
                3.0 + phase * 3.0,
                Stroke::new(1.2, with_alpha(color, ((1.0 - phase) * 180.0) as u8)),
            );
            painter.circle_filled(center, 2.6, color);
        }
        BeaconKind::Planning => {
            let angle = if reduced { 0.0 } else { clock_s * 4.2 };
            let pts: Vec<_> = (0..10)
                .map(|i| {
                    let a = angle + (i as f32 / 9.0) * TAU * 0.42;
                    pos2(center.x + a.cos() * 4.5, center.y + a.sin() * 4.5)
                })
                .collect();
            painter.add(egui::Shape::line(pts, Stroke::new(1.6, color)));
            painter.circle_filled(center, 1.6, color);
        }
        BeaconKind::Executing => {
            let pulse = if reduced {
                1.0
            } else {
                0.6 + 0.4 * (clock_s * 5.0).sin().abs()
            };
            painter.circle_stroke(
                center,
                4.5,
                Stroke::new(1.2, with_alpha(color, (110.0 * pulse) as u8)),
            );
            painter.circle_filled(center, 2.8, color);
        }
        BeaconKind::Approval => {
            let pulse = if reduced {
                1.0
            } else {
                0.55 + 0.45 * (0.5 + 0.5 * (clock_s * 3.5).sin())
            };
            painter.circle_stroke(
                center,
                5.0,
                Stroke::new(1.3, with_alpha(color, (180.0 * pulse) as u8)),
            );
            painter.circle_filled(center, 2.5, color);
        }
    }
    painter.text(
        pos2(icon_rect.right() + gap, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        color,
    );
}

/// Calm, structured empty state with uniform stroke icon, title, and concise factual subtitle.
pub fn empty_state(
    ui: &mut Ui,
    p: &ColorPalette,
    icon: Icon,
    title: &str,
    subtitle: &str,
    action_label: Option<&str>,
) -> bool {
    let mut clicked = false;
    ui.vertical_centered(|ui| {
        ui.add_space(SPACE_4);
        let (icon_box, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
        ui.painter()
            .rect_filled(icon_box, RADIUS_LG as f32, p.bg_surface);
        ui.painter().rect_stroke(
            icon_box,
            RADIUS_LG as f32,
            Stroke::new(1.0, p.border_subtle),
            egui::StrokeKind::Inside,
        );
        paint_icon(
            ui.painter(),
            icon_box.shrink(11.0),
            icon,
            p.text_muted,
            1.45,
        );
        ui.add_space(SPACE_3);
        ui.label(
            RichText::new(title)
                .font(font_semibold(14.5))
                .color(p.text_primary),
        );
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(subtitle)
                    .font(font_body(12.5))
                    .color(p.text_muted),
            )
            .wrap(),
        );
        if let Some(cta) = action_label {
            ui.add_space(SPACE_3);
            if button(ui, p, cta, None, BtnVariant::Secondary, 28.0).clicked() {
                clicked = true;
            }
        }
        ui.add_space(SPACE_4);
    });
    clicked
}

/// Flat macOS System Settings style row: title + description on left, control closure on right.
pub fn settings_row(
    ui: &mut Ui,
    p: &ColorPalette,
    title: &str,
    description: &str,
    add_control: impl FnOnce(&mut Ui),
) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width((ui.available_width() - 220.0).max(180.0));
            ui.label(text_body(title, p.text_primary));
            if !description.is_empty() {
                ui.add(egui::Label::new(text_secondary(description, p.text_muted)).wrap());
            }
        });
        ui.with_layout(egui::Layout::right_to_left(Align::Center), add_control);
    });
}

/// Subtle horizontal hairline separator using the active theme token.
pub fn hairline(ui: &mut Ui, p: &ColorPalette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(rect.left(), rect.center().y),
            pos2(rect.right(), rect.center().y),
        ],
        Stroke::new(1.0, p.border_subtle),
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

struct ToastItem {
    id: u64,
    kind: ToastKind,
    message: String,
    created: Instant,
    ttl: Duration,
}

#[derive(Default)]
pub struct ToastManager {
    next_id: u64,
    items: Vec<ToastItem>,
}

impl ToastManager {
    pub fn push(&mut self, kind: ToastKind, message: impl Into<String>) {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let ttl = match kind {
            ToastKind::Error => Duration::from_secs(6),
            ToastKind::Warning => Duration::from_secs(5),
            _ => Duration::from_secs(3),
        };
        if self.items.len() >= 4 {
            self.items.remove(0);
        }
        self.items.push(ToastItem {
            id,
            kind,
            message: message.into(),
            created: Instant::now(),
            ttl,
        });
    }

    pub fn prune(&mut self) {
        let now = Instant::now();
        self.items.retain(|item| {
            now.duration_since(item.created) < item.ttl + Duration::from_millis(140)
        });
    }

    /// Renders floating bottom-right toasts. Returns `true` if animations require another frame.
    pub fn render(&mut self, ctx: &egui::Context, p: &ColorPalette, reduced: bool) -> bool {
        self.prune();
        if self.items.is_empty() {
            return false;
        }
        let now = Instant::now();
        let mut needs_repaint = false;
        let mut dismissed_id = None;

        egui::Area::new(egui::Id::unique("seadive_toast_stack"))
            .anchor(Align2::RIGHT_BOTTOM, vec2(-18.0, -18.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = SPACE_2;
                    for item in &self.items {
                        let age = now.duration_since(item.created).as_secs_f32();
                        let total = item.ttl.as_secs_f32();
                        let alpha = if reduced {
                            1.0
                        } else if age < 0.16 {
                            needs_repaint = true;
                            ease_enter(age / 0.16)
                        } else if age > total {
                            needs_repaint = true;
                            (1.0 - (age - total) / 0.12).clamp(0.0, 1.0)
                        } else {
                            // Wake up cleanly when exit animation starts.
                            1.0
                        };
                        let accent = match item.kind {
                            ToastKind::Info => p.info,
                            ToastKind::Success => p.success,
                            ToastKind::Warning => p.warning,
                            ToastKind::Error => p.error,
                        };
                        let icon = match item.kind {
                            ToastKind::Info => Icon::Info,
                            ToastKind::Success => Icon::Check,
                            ToastKind::Warning => Icon::AlertTriangle,
                            ToastKind::Error => Icon::Close,
                        };
                        let slide_x = if reduced { 0.0 } else { (1.0 - alpha) * 18.0 };
                        let fill = with_alpha(p.bg_modal, (alpha * 252.0) as u8);
                        let border = with_alpha(p.border_strong, (alpha * 240.0) as u8);
                        let fg = with_alpha(p.text_primary, (alpha * 255.0) as u8);
                        let ic_col = with_alpha(accent, (alpha * 255.0) as u8);

                        ui.horizontal(|ui| {
                            ui.add_space(slide_x);
                            let resp = egui::Frame::new()
                                .fill(fill)
                                .stroke(Stroke::new(1.0, border))
                                .corner_radius(CornerRadius::same(RADIUS_LG))
                                .shadow(egui::epaint::Shadow {
                                    offset: [0, 6],
                                    blur: 18,
                                    spread: 0,
                                    color: with_alpha(
                                        p.shadow_ambient,
                                        (p.shadow_ambient.a() as f32 * alpha) as u8,
                                    ),
                                })
                                .inner_margin(Margin::symmetric(12, 9))
                                .show(ui, |ui| {
                                    ui.set_max_width(330.0);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        let (ir, _) = ui
                                            .allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
                                        paint_icon(ui.painter(), ir, icon, ic_col, 1.8);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&item.message)
                                                    .font(font_body(12.2))
                                                    .color(fg),
                                            )
                                            .wrap(),
                                        );
                                    });
                                })
                                .response;
                            if resp.interact(Sense::click()).clicked() {
                                dismissed_id = Some(item.id);
                            }
                        });
                    }
                });
            });

        if let Some(id) = dismissed_id {
            self.items.retain(|i| i.id != id);
        }
        // Keep a single short wakeup only while toasts exist so auto-dismiss finishes cleanly.
        if !self.items.is_empty() && !needs_repaint {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        needs_repaint
    }
}

/// Formats an elapsed duration in milliseconds cleanly for tabular display.
#[must_use]
pub fn format_duration_ms(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms} ms")
    } else if ms < 60_000 {
        format!("{:.1} s", ms as f64 / 1_000.0)
    } else {
        let secs = ms / 1_000;
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}

/// Formats a UTC epoch-millisecond timestamp concisely (relative when recent, date otherwise)
/// with zero external date-time crate dependency.
#[must_use]
pub fn format_timestamp_compact(ts_ms: u64) -> String {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    if ts_ms == 0 {
        return "-".to_string();
    }
    if now_ms >= ts_ms {
        let diff_s = (now_ms - ts_ms) / 1_000;
        if diff_s < 45 {
            return "just now".to_string();
        }
        if diff_s < 3_600 {
            return format!("{}m ago", diff_s / 60);
        }
        if diff_s < 86_400 {
            return format!("{}h ago", diff_s / 3_600);
        }
        if diff_s < 86_400 * 7 {
            return format!("{}d ago", diff_s / 86_400);
        }
    }
    let total_s = (ts_ms / 1_000) as i64;
    let days = total_s.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Tactile sliding on/off toggle switch (returns `true` when clicked).
pub fn toggle_switch(ui: &mut Ui, p: &ColorPalette, on: bool, tooltip: &str) -> Response {
    let desired = vec2(38.0, 21.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let hovered = resp.hovered();
    let track_bg = if on {
        if hovered { p.accent_hover } else { p.accent }
    } else if hovered {
        lerp_color(p.bg_recessed, p.text_primary, 0.08)
    } else {
        p.bg_recessed
    };
    let border = if on { p.accent } else { p.border_strong };
    let r = desired.y * 0.5;
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, r, track_bg);
        painter.rect_stroke(rect, r, Stroke::new(1.0, border), egui::StrokeKind::Inside);
        let knob_x = if on {
            rect.right() - r
        } else {
            rect.left() + r
        };
        let knob_col = if on {
            p.text_on_accent
        } else {
            p.text_secondary
        };
        painter.circle_filled(pos2(knob_x, rect.center().y), r - 3.0, knob_col);
    }
    resp.on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01 -> YYYY-MM-DD UTC).
const fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (y + if m <= 2 { 1 } else { 0 }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_and_epoch_formatting_are_clean() {
        assert_eq!(format_duration_ms(420), "420 ms");
        assert_eq!(format_duration_ms(2_350), "2.4 s");
        assert_eq!(format_duration_ms(125_000), "2m 05s");
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
    }
}
