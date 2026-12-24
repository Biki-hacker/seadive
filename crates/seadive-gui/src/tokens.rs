use eframe::egui::Color32;

// Spacing scale (strict 4 pt Swiss base grid).
pub const SPACE_2: f32 = 8.0;
pub const SPACE_3: f32 = 12.0;
pub const SPACE_4: f32 = 16.0;
pub const SPACE_6: f32 = 24.0;

// Geometry radii (disciplined architectural rounding).
pub const RADIUS_XS: u8 = 4;
pub const RADIUS_SM: u8 = 6;
pub const RADIUS_MD: u8 = 8;
pub const RADIUS_LG: u8 = 10;
pub const RADIUS_XL: u8 = 12;

// Shell layout measurements.
pub const SIDEBAR_EXPANDED_W: f32 = 204.0;
pub const SIDEBAR_COLLAPSED_W: f32 = 58.0;
pub const HEADER_HEIGHT: f32 = 48.0;
pub const MAX_READING_WIDTH: f32 = 1060.0;
pub const COMPACT_BREAKPOINT_W: f32 = 1040.0;

// Typography scale.
pub const TEXT_PAGE_TITLE: f32 = 20.0;
pub const TEXT_BODY: f32 = 13.0;
pub const TEXT_SECONDARY: f32 = 12.0;
pub const TEXT_CAPTION: f32 = 11.0;
pub const TEXT_MONO: f32 = 11.5;

/// Semantic dual-theme color palette for Seadive's "Tactile Swiss" design system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorPalette {
    pub is_dark: bool,
    pub bg_window: Color32,
    pub bg_sidebar: Color32,
    pub bg_canvas: Color32,
    pub bg_surface: Color32,
    pub bg_surface_elevated: Color32,
    pub bg_recessed: Color32,
    pub bg_modal: Color32,
    pub bg_scrim: Color32,
    pub border_subtle: Color32,
    pub border_strong: Color32,
    pub highlight_top: Color32,
    pub inner_shadow_top: Color32,
    pub shadow_ambient: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub text_on_accent: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_pressed: Color32,
    pub accent_subtle: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub error: Color32,
    pub info: Color32,
    pub hover_overlay: Color32,
    pub pressed_overlay: Color32,
    pub disabled_fg: Color32,
}

impl ColorPalette {
    /// Deep Obsidian Slate dark palette with calm Mineral Sea-Teal accent.
    pub const DARK: Self = Self {
        is_dark: true,
        bg_window: Color32::from_rgb(17, 19, 23),
        bg_sidebar: Color32::from_rgb(20, 23, 28),
        bg_canvas: Color32::from_rgb(23, 26, 33),
        bg_surface: Color32::from_rgb(28, 32, 40),
        bg_surface_elevated: Color32::from_rgb(35, 40, 51),
        bg_recessed: Color32::from_rgb(16, 19, 24),
        bg_modal: Color32::from_rgb(30, 35, 44),
        bg_scrim: Color32::from_rgba_premultiplied(3, 4, 7, 148),
        border_subtle: Color32::from_rgb(41, 47, 59),
        border_strong: Color32::from_rgb(60, 69, 86),
        highlight_top: Color32::from_rgba_premultiplied(14, 15, 16, 16),
        inner_shadow_top: Color32::from_rgba_premultiplied(0, 0, 0, 96),
        shadow_ambient: Color32::from_rgba_premultiplied(0, 0, 0, 88),
        text_primary: Color32::from_rgb(236, 238, 242),
        text_secondary: Color32::from_rgb(172, 180, 194),
        text_muted: Color32::from_rgb(138, 147, 163),
        text_on_accent: Color32::from_rgb(11, 20, 22),
        accent: Color32::from_rgb(79, 179, 184),
        accent_hover: Color32::from_rgb(99, 194, 199),
        accent_pressed: Color32::from_rgb(61, 154, 159),
        accent_subtle: Color32::from_rgba_premultiplied(11, 25, 26, 36),
        success: Color32::from_rgb(78, 184, 138),
        warning: Color32::from_rgb(221, 167, 67),
        error: Color32::from_rgb(224, 109, 109),
        info: Color32::from_rgb(102, 167, 216),
        hover_overlay: Color32::from_rgba_premultiplied(12, 12, 13, 13),
        pressed_overlay: Color32::from_rgba_premultiplied(20, 21, 22, 22),
        disabled_fg: Color32::from_rgb(95, 103, 117),
    };

    /// Warm Alabaster light palette with authoritative deep Mineral Petrol-Teal accent.
    pub const LIGHT: Self = Self {
        is_dark: false,
        bg_window: Color32::from_rgb(237, 234, 227),
        bg_sidebar: Color32::from_rgb(233, 229, 221),
        bg_canvas: Color32::from_rgb(244, 242, 237),
        bg_surface: Color32::from_rgb(251, 251, 248),
        bg_surface_elevated: Color32::from_rgb(255, 255, 255),
        bg_recessed: Color32::from_rgb(232, 228, 220),
        bg_modal: Color32::from_rgb(252, 252, 250),
        bg_scrim: Color32::from_rgba_premultiplied(8, 9, 11, 92),
        border_subtle: Color32::from_rgb(218, 212, 200),
        border_strong: Color32::from_rgb(191, 184, 171),
        highlight_top: Color32::from_rgba_premultiplied(217, 217, 217, 217),
        inner_shadow_top: Color32::from_rgba_premultiplied(16, 13, 10, 24),
        shadow_ambient: Color32::from_rgba_premultiplied(10, 8, 6, 26),
        text_primary: Color32::from_rgb(28, 30, 34),
        text_secondary: Color32::from_rgb(76, 81, 91),
        text_muted: Color32::from_rgb(90, 95, 104),
        text_on_accent: Color32::from_rgb(248, 250, 250),
        accent: Color32::from_rgb(15, 110, 117),
        accent_hover: Color32::from_rgb(12, 91, 97),
        accent_pressed: Color32::from_rgb(9, 74, 79),
        accent_subtle: Color32::from_rgba_premultiplied(2, 11, 12, 26),
        success: Color32::from_rgb(28, 117, 79),
        warning: Color32::from_rgb(143, 94, 0),
        error: Color32::from_rgb(181, 53, 53),
        info: Color32::from_rgb(27, 94, 142),
        hover_overlay: Color32::from_rgba_premultiplied(3, 3, 2, 11),
        pressed_overlay: Color32::from_rgba_premultiplied(6, 5, 4, 21),
        disabled_fg: Color32::from_rgb(145, 141, 133),
    };

    /// Smoothly blends between `LIGHT` (`t = 0.0`) and `DARK` (`t = 1.0`) for theme transitions.
    #[must_use]
    pub fn blend(dark_amount: f32) -> Self {
        let t = dark_amount.clamp(0.0, 1.0);
        if t <= 0.001 {
            return Self::LIGHT;
        }
        if t >= 0.999 {
            return Self::DARK;
        }
        let l = Self::LIGHT;
        let d = Self::DARK;
        Self {
            is_dark: t >= 0.5,
            bg_window: lerp_color(l.bg_window, d.bg_window, t),
            bg_sidebar: lerp_color(l.bg_sidebar, d.bg_sidebar, t),
            bg_canvas: lerp_color(l.bg_canvas, d.bg_canvas, t),
            bg_surface: lerp_color(l.bg_surface, d.bg_surface, t),
            bg_surface_elevated: lerp_color(l.bg_surface_elevated, d.bg_surface_elevated, t),
            bg_recessed: lerp_color(l.bg_recessed, d.bg_recessed, t),
            bg_modal: lerp_color(l.bg_modal, d.bg_modal, t),
            bg_scrim: lerp_color(l.bg_scrim, d.bg_scrim, t),
            border_subtle: lerp_color(l.border_subtle, d.border_subtle, t),
            border_strong: lerp_color(l.border_strong, d.border_strong, t),
            highlight_top: lerp_color(l.highlight_top, d.highlight_top, t),
            inner_shadow_top: lerp_color(l.inner_shadow_top, d.inner_shadow_top, t),
            shadow_ambient: lerp_color(l.shadow_ambient, d.shadow_ambient, t),
            text_primary: lerp_color(l.text_primary, d.text_primary, t),
            text_secondary: lerp_color(l.text_secondary, d.text_secondary, t),
            text_muted: lerp_color(l.text_muted, d.text_muted, t),
            text_on_accent: lerp_color(l.text_on_accent, d.text_on_accent, t),
            accent: lerp_color(l.accent, d.accent, t),
            accent_hover: lerp_color(l.accent_hover, d.accent_hover, t),
            accent_pressed: lerp_color(l.accent_pressed, d.accent_pressed, t),
            accent_subtle: lerp_color(l.accent_subtle, d.accent_subtle, t),
            success: lerp_color(l.success, d.success, t),
            warning: lerp_color(l.warning, d.warning, t),
            error: lerp_color(l.error, d.error, t),
            info: lerp_color(l.info, d.info, t),
            hover_overlay: lerp_color(l.hover_overlay, d.hover_overlay, t),
            pressed_overlay: lerp_color(l.pressed_overlay, d.pressed_overlay, t),
            disabled_fg: lerp_color(l.disabled_fg, d.disabled_fg, t),
        }
    }

    #[must_use]
    pub const fn caption_rgb(self) -> (u8, u8, u8) {
        (self.bg_window.r(), self.bg_window.g(), self.bg_window.b())
    }

    #[must_use]
    pub const fn border_rgb(self) -> (u8, u8, u8) {
        (
            self.border_subtle.r(),
            self.border_subtle.g(),
            self.border_subtle.b(),
        )
    }

    #[must_use]
    pub const fn text_rgb(self) -> (u8, u8, u8) {
        (
            self.text_primary.r(),
            self.text_primary.g(),
            self.text_primary.b(),
        )
    }
}

#[must_use]
pub fn with_alpha(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

#[must_use]
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * t).round() as u8 };
    Color32::from_rgba_premultiplied(
        ch(a.r(), b.r()),
        ch(a.g(), b.g()),
        ch(a.b(), b.b()),
        ch(a.a(), b.a()),
    )
}

/// Returns tinted badge fill/border suitable for light and dark surfaces.
#[must_use]
pub fn badge_colors(color: Color32, is_dark: bool) -> (Color32, Color32) {
    let bg_alpha = if is_dark { 32 } else { 22 };
    let border_alpha = if is_dark { 96 } else { 78 };
    (with_alpha(color, bg_alpha), with_alpha(color, border_alpha))
}

#[cfg(test)]
fn srgb_to_linear(c: u8) -> f64 {
    let v = f64::from(c) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
fn relative_luminance(c: Color32) -> f64 {
    0.2126 * srgb_to_linear(c.r()) + 0.7152 * srgb_to_linear(c.g()) + 0.0722 * srgb_to_linear(c.b())
}

#[cfg(test)]
fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn assert_wcag_aa(name: &str, fg: Color32, bg: Color32, min_ratio: f64) {
        let ratio = contrast_ratio(fg, bg);
        assert!(
            ratio >= min_ratio,
            "{name}: contrast {ratio:.2}:1 is below {min_ratio:.2}:1"
        );
    }

    fn assert_palette_wcag_aa(label: &str, p: ColorPalette) {
        let surfaces = [
            ("window", p.bg_window),
            ("sidebar", p.bg_sidebar),
            ("canvas", p.bg_canvas),
            ("surface", p.bg_surface),
            ("elevated", p.bg_surface_elevated),
            ("recessed", p.bg_recessed),
            ("modal", p.bg_modal),
        ];
        for (surf_name, bg) in surfaces {
            assert_wcag_aa(
                &format!("{label} primary/{surf_name}"),
                p.text_primary,
                bg,
                4.5,
            );
            assert_wcag_aa(
                &format!("{label} secondary/{surf_name}"),
                p.text_secondary,
                bg,
                4.5,
            );
            assert_wcag_aa(&format!("{label} muted/{surf_name}"), p.text_muted, bg, 4.5);
        }
        assert_wcag_aa(
            &format!("{label} accent/canvas"),
            p.accent,
            p.bg_canvas,
            4.5,
        );
        assert_wcag_aa(
            &format!("{label} on_accent/accent"),
            p.text_on_accent,
            p.accent,
            4.5,
        );
        assert_wcag_aa(
            &format!("{label} success/surface"),
            p.success,
            p.bg_surface,
            4.5,
        );
        assert_wcag_aa(
            &format!("{label} warning/surface"),
            p.warning,
            p.bg_surface,
            4.5,
        );
        assert_wcag_aa(
            &format!("{label} error/surface"),
            p.error,
            p.bg_surface,
            4.5,
        );
        assert_wcag_aa(&format!("{label} info/surface"), p.info, p.bg_surface, 4.5);
    }

    fn collect_rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                collect_rs_files(&path, out)?;
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
        Ok(())
    }

    fn count_raw_color_literals(src: &str) -> usize {
        const NEEDLES: &[&str] = &[
            "Color32::from_rgb(",
            "Color32::from_rgba_unmultiplied(",
            "Color32::from_rgba_premultiplied(",
            "Color32::from_hex(",
            "Color32::WHITE",
            "Color32::BLACK",
            "Color32::RED",
            "Color32::GREEN",
            "Color32::BLUE",
            "Color32::YELLOW",
        ];
        src.lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .map(|line| {
                NEEDLES
                    .iter()
                    .map(|n| line.matches(n).count())
                    .sum::<usize>()
            })
            .sum()
    }

    #[test]
    fn dark_palette_passes_wcag_aa_contrast() {
        assert_palette_wcag_aa("dark", ColorPalette::DARK);
    }

    #[test]
    fn light_palette_passes_wcag_aa_contrast() {
        assert_palette_wcag_aa("light", ColorPalette::LIGHT);
    }

    #[test]
    fn typography_scale_respects_readability_floors() {
        const {
            assert!(TEXT_CAPTION >= 11.0);
            assert!(TEXT_MONO >= 11.0);
            assert!(TEXT_SECONDARY >= 12.0);
            assert!(TEXT_BODY >= 13.0);
            assert!(TEXT_PAGE_TITLE >= 18.0);
            assert!(TEXT_CAPTION <= TEXT_SECONDARY);
            assert!(TEXT_SECONDARY <= TEXT_BODY);
            assert!(TEXT_BODY < TEXT_PAGE_TITLE);
        }
    }

    #[test]
    fn gui_sources_do_not_add_raw_color_literals() {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        if let Err(err) = collect_rs_files(&src_dir, &mut files) {
            panic!("failed scanning {}: {err}", src_dir.display());
        }
        files.sort();

        for path in files {
            let Ok(rel) = path.strip_prefix(&src_dir) else {
                continue;
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if rel_str == "tokens.rs" {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&path) else {
                panic!("failed reading {}", path.display());
            };
            let count = count_raw_color_literals(&content);
            // Ratchet: existing legacy allowances may only decrease, never grow.
            let max_allowed = match rel_str.as_str() {
                "app.rs" => 1,         // texture tint multiplier on brand logo
                "components.rs" => 10, // lerp hover/press shades & solid button fg
                _ => 0,
            };
            assert!(
                count <= max_allowed,
                "{rel_str}: found {count} raw Color32 literals (ratchet max: {max_allowed}). Use ColorPalette tokens from tokens.rs."
            );
        }
    }
}
