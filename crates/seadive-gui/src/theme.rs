use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText,
    Stroke, Visuals,
};

use crate::tokens::{
    ColorPalette, RADIUS_LG, RADIUS_MD, RADIUS_SM, TEXT_BODY, TEXT_CAPTION, TEXT_MONO,
    TEXT_PAGE_TITLE, TEXT_SECONDARY, with_alpha,
};

pub const FONT_SEMIBOLD: &str = "semibold";

fn windows_font_path(filename: &str) -> Option<PathBuf> {
    let windir = std::env::var_os("WINDIR")?;
    let path = PathBuf::from(windir).join("Fonts").join(filename);
    path.is_file().then_some(path)
}

/// Loads native Windows 11 system fonts (`Segoe UI` Regular/SemiBold/Bold + `Cascadia Mono`)
/// at runtime with zero binary bloat and zero font redistribution. Gracefully falls back to
/// `egui`'s bundled default fonts if any file is absent.
pub fn configure_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();

    if let Some(bytes) = windows_font_path("segoeui.ttf").and_then(|p| std::fs::read(p).ok()) {
        defs.font_data
            .insert("segoe_ui".to_owned(), Arc::new(FontData::from_owned(bytes)));
        defs.families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe_ui".to_owned());
    }

    if let Some(bytes) = windows_font_path("seguisb.ttf").and_then(|p| std::fs::read(p).ok()) {
        defs.font_data.insert(
            "segoe_ui_sb".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        let mut chain = vec!["segoe_ui_sb".to_owned()];
        if let Some(existing) = defs.families.get(&FontFamily::Proportional) {
            chain.extend(existing.iter().cloned());
        }
        defs.families
            .insert(FontFamily::Name(FONT_SEMIBOLD.into()), chain);
    } else if let Some(existing) = defs.families.get(&FontFamily::Proportional).cloned() {
        defs.families
            .insert(FontFamily::Name(FONT_SEMIBOLD.into()), existing);
    }

    if let Some(bytes) = windows_font_path("CascadiaMono.ttf").and_then(|p| std::fs::read(p).ok()) {
        defs.font_data.insert(
            "cascadia_mono".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        defs.families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "cascadia_mono".to_owned());
    }

    if let Some(bytes) = windows_font_path("seguisym.ttf").and_then(|p| std::fs::read(p).ok()) {
        defs.font_data.insert(
            "segoe_sym".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        for family in [
            FontFamily::Proportional,
            FontFamily::Name(FONT_SEMIBOLD.into()),
            FontFamily::Monospace,
        ] {
            defs.families
                .entry(family)
                .or_default()
                .push("segoe_sym".to_owned());
        }
    }

    ctx.set_fonts(defs);
}

#[must_use]
pub fn font_semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_SEMIBOLD.into()))
}

#[must_use]
pub fn font_body(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

#[must_use]
pub fn font_mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

#[must_use]
pub fn text_page_title(text: impl Into<String>, p: &ColorPalette) -> RichText {
    RichText::new(text)
        .font(font_semibold(TEXT_PAGE_TITLE))
        .color(p.text_primary)
}

#[must_use]
pub fn text_body(text: impl Into<String>, color: Color32) -> RichText {
    RichText::new(text).font(font_body(TEXT_BODY)).color(color)
}

#[must_use]
pub fn text_secondary(text: impl Into<String>, color: Color32) -> RichText {
    RichText::new(text)
        .font(font_body(TEXT_SECONDARY))
        .color(color)
}

#[must_use]
pub fn text_caption(text: impl Into<String>, color: Color32) -> RichText {
    RichText::new(text)
        .font(font_semibold(TEXT_CAPTION))
        .color(color)
}

#[must_use]
pub fn text_mono(text: impl Into<String>, color: Color32) -> RichText {
    RichText::new(text).font(font_mono(TEXT_MONO)).color(color)
}

/// Applies the current (possibly mid-transition blended) [`ColorPalette`] to `egui`.
pub fn apply_palette(ctx: &egui::Context, p: &ColorPalette) {
    let mut visuals = if p.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    visuals.panel_fill = p.bg_canvas;
    visuals.window_fill = p.bg_modal;
    visuals.extreme_bg_color = p.bg_recessed;
    visuals.faint_bg_color = p.bg_surface;
    visuals.override_text_color = Some(p.text_primary);
    visuals.hyperlink_color = p.accent;
    visuals.warn_fg_color = p.warning;
    visuals.error_fg_color = p.error;
    visuals.selection.bg_fill = with_alpha(p.accent, if p.is_dark { 64 } else { 44 });
    visuals.selection.stroke = Stroke::new(1.5, p.accent);
    visuals.window_corner_radius = CornerRadius::same(RADIUS_LG);
    visuals.menu_corner_radius = CornerRadius::same(RADIUS_MD);
    visuals.window_stroke = Stroke::new(1.0, p.border_strong);
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: p.shadow_ambient,
    };
    visuals.window_shadow = egui::epaint::Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: p.shadow_ambient,
    };
    visuals.handle_shape = egui::style::HandleShape::Circle;

    let w = &mut visuals.widgets;
    w.noninteractive.bg_fill = p.bg_surface;
    w.noninteractive.weak_bg_fill = p.bg_surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border_subtle);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text_secondary);
    w.noninteractive.corner_radius = CornerRadius::same(RADIUS_SM);

    w.inactive.bg_fill = p.bg_surface_elevated;
    w.inactive.weak_bg_fill = p.bg_surface_elevated;
    w.inactive.bg_stroke = Stroke::new(1.0, p.border_subtle);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
    w.inactive.corner_radius = CornerRadius::same(RADIUS_SM);

    w.hovered.bg_fill = p.bg_surface_elevated;
    w.hovered.weak_bg_fill = p.bg_surface_elevated;
    w.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
    w.hovered.fg_stroke = Stroke::new(1.0, p.text_primary);
    w.hovered.corner_radius = CornerRadius::same(RADIUS_SM);
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.accent_subtle;
    w.active.weak_bg_fill = p.accent_subtle;
    w.active.bg_stroke = Stroke::new(1.0, p.accent);
    w.active.fg_stroke = Stroke::new(1.0, p.text_primary);
    w.active.corner_radius = CornerRadius::same(RADIUS_SM);
    w.active.expansion = 0.0;

    w.open.bg_fill = p.bg_surface_elevated;
    w.open.weak_bg_fill = p.bg_surface_elevated;
    w.open.bg_stroke = Stroke::new(1.0, p.accent);
    w.open.fg_stroke = Stroke::new(1.0, p.text_primary);
    w.open.corner_radius = CornerRadius::same(RADIUS_SM);

    let theme_slot = if p.is_dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(theme_slot);
    ctx.set_visuals_of(theme_slot, visuals);
    ctx.style_mut_of(theme_slot, |style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.window_margin = Margin::same(12);
        style.spacing.scroll = egui::style::ScrollStyle {
            floating: true,
            bar_width: 6.0,
            bar_inner_margin: 2.0,
            bar_outer_margin: 2.0,
            ..style.spacing.scroll
        };
        style.text_styles.insert(
            egui::TextStyle::Body,
            FontId::new(TEXT_BODY, FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Button,
            FontId::new(TEXT_SECONDARY, FontFamily::Name(FONT_SEMIBOLD.into())),
        );
        style.text_styles.insert(
            egui::TextStyle::Small,
            FontId::new(TEXT_CAPTION, FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Monospace,
            FontId::new(TEXT_MONO, FontFamily::Monospace),
        );
        style.text_styles.insert(
            egui::TextStyle::Heading,
            FontId::new(TEXT_PAGE_TITLE, FontFamily::Name(FONT_SEMIBOLD.into())),
        );
    });
}
